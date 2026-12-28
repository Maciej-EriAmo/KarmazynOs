//! KarmazynOS native shell (Stage 2) — pure Rust over substrate rlib.
//!
//!   cd native/karmazyn_shell
//!   cargo run --release
//!   cargo run --release -- -e "atom var x 50" -e stats -e quit
//!   cargo run --release -- examples/smoke.ksh
//!
//! Commands: help | version | stats | atom | … | save | load | dziennik | czas | servitor | quit
//! Lisp guest: line starting with `(` → karmazyn_lisp::Evaluator::eval_line.

mod agent;
mod console;
mod czas;
mod disk;
mod dziennik;
mod editor;
mod ext2;
mod klucz;
mod kompilator;
mod dhcp;
mod dns;
mod net;
mod radio;
mod radio_baza;
mod radio_katalog;
mod security;
mod servitor;

use disk::Storage;
use std::cell::RefCell;
use karmazyn_lisp::Evaluator;
use karmazyn_lua::Evaluator as LuaEvaluator;

use karmazyn_substrate::{state_for_t, Store, StoreSnapshot, T_INIT};
use std::env;
use std::io::{self, BufRead, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::process;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// PID 1 kończy jądro razem ze sobą. Na Linuksie zostaje w pętli.
fn is_pid1() -> bool {
    #[cfg(unix)]
    {
        process::id() == 1
    }
    #[cfg(not(unix))]
    {
        false
    }
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Rytm epok PID 1, gdy linia jądra nie podaje `KARMAZYN_TICK_MS`.
const TICK_MS_PID1: u64 = 2000;

/// Zegar epok: `KARMAZYN_TICK_MS` (0 = tylko `tick`/`settle`). Bez zmiennej
/// PID 1 bierze `TICK_MS_PID1`, a shell na hoście czeka na `tick` — testy i
/// bramki liczą epoki same.
fn epoch_period() -> Option<Duration> {
    let ms = match env::var("KARMAZYN_TICK_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        Some(ms) => ms,
        None if is_pid1() => TICK_MS_PID1,
        None => 0,
    };
    (ms > 0).then(|| Duration::from_millis(ms))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Ok,
    Quit,
    Err,
}

struct App {
    store: Store,
    lisp: Evaluator,
    lua: LuaEvaluator,
    /// Świat KAFD na dysku (albo `KARMAZYN_WORLD` na hoście).
    storage: RefCell<Option<Storage>>,
    /// Urządzenie, którego nie dało się podłączyć (do `disk format`).
    pending_device: RefCell<Option<String>>,
    /// Tunel do Karmin_DB (`db connect`).
    db: RefCell<Option<karmazyn_cynober::Client>>,
    /// Po każdym poleceniu zapis na dysk, jeśli Store się zmienił.
    autosync: bool,
    /// Skrót ostatniego snapshotu na dysku (albo wczytanego z dysku).
    synced: std::cell::Cell<u64>,
    /// Dziennik pisze do świata. Wyłączony w batchu na hoście: bramka
    /// stage2 liczy bąble i id atomów od zera.
    journal: std::cell::Cell<bool>,
    /// Dźwięk grany w tle (`dzwiek sinus`); wątek tylko przenosi próbki.
    /// `Rc`: prymityw `karmazyn.radio.wznow()` servitora `radio` podmienia uchwyt.
    dzwiek: std::rc::Rc<RefCell<Option<karmazyn_dzwiek::odtwarzacz::Gra>>>,
}

fn main() {
    // Pierwsze czytanie środowiska: tryb ścisły zdejmuje osłabienia, zanim
    // cokolwiek je przeczyta (`klucz`, limity gościa) i zanim powstanie
    // jakikolwiek wątek (`unsetenv` przy żywych wątkach to wyścig w libc).
    let protection = security::apply();
    // hasło testowe z linii jądra: zdjęte ze środowiska, zanim powstaną wątki
    klucz::capture_env_passphrase();
    // PID 1: ekran i serial, zanim cokolwiek się wypisze
    let console_line = is_pid1().then(console::setup);
    if matches!(console_line, Some(Ok(_))) {
        // gość Lua (clear_screen) widzi terminal mimo rury konsoli; flaga,
        // nie `setenv` — wątki konsoli już działają
        karmazyn_lua::set_console_tty(true);
    }
    let thermal = true;
    let store = Store::new(thermal);
    let lisp = Evaluator::new(&store);
    let lua = LuaEvaluator::new(&store);
    // KARMAZYN_LUA_BUDGET=<instrukcje na chunk>, 0 = bez limitu
    if let Some(n) = env::var("KARMAZYN_LUA_BUDGET")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        lua.set_budget((n > 0).then_some(n));
    }
    // KARMAZYN_LUA_MEM_MB=<MiB sterty gościa>, 0 = bez limitu (domyślnie 64)
    if let Some(mb) = env::var("KARMAZYN_LUA_MEM_MB")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
    {
        lua.set_memory_limit((mb > 0).then(|| mb.saturating_mul(1024 * 1024)));
    }
    let autosync_on = env::var("KARMAZYN_AUTOSYNC").map_or(true, |v| v.trim() != "0");
    let mut app = App {
        store,
        lisp,
        lua,
        storage: RefCell::new(None),
        pending_device: RefCell::new(None),
        db: RefCell::new(None),
        autosync: autosync_on,
        synced: std::cell::Cell::new(0),
        journal: std::cell::Cell::new(false),
        dzwiek: std::rc::Rc::new(RefCell::new(None)),
    };
    let disk_line = open_disk(&mut app);
    // Ziarno wchodzi do świata tylko na płycie (PID 1). Na hoście shell
    // zostaje operatorem: batch stage2 liczy bąble i id atomów od zera.
    let tools = if is_pid1() { absorb_seeds(&app) } else { None };
    if is_pid1() {
        install_net_host(&app);
    }
    install_radio_host(&app);
    let net_line = if is_pid1() { open_net(&app) } else { None };
    let args: Vec<String> = env::args().skip(1).collect();

    // batch: -e "cmd" ...  and/or trailing script file of commands
    let mut batch: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "-e" || args[i] == "--eval" {
            i += 1;
            if i >= args.len() {
                eprintln!("-e requires a command");
                process::exit(2);
            }
            batch.push(args[i].clone());
            i += 1;
        } else if args[i] == "-V" || args[i] == "--version" {
            println!("karmazyn_shell {VERSION}");
            process::exit(0);
        } else if args[i] == "-h" || args[i] == "--help" {
            println!("karmazyn_shell {VERSION} — native Stage 2 shell (no Python)");
            println!("  interactive:  karmazyn_shell");
            println!("  batch:        karmazyn_shell -e \"atom var x 50\" -e stats");
            println!("  script file:  karmazyn_shell commands.ksh");
            println!("  version:      karmazyn_shell --version");
            process::exit(0);
        } else {
            // treat as script path
            match std::fs::read_to_string(&args[i]) {
                Ok(text) => {
                    for line in text.lines() {
                        let t = line.trim();
                        if !t.is_empty() && !t.starts_with('#') {
                            batch.push(t.to_string());
                        }
                    }
                }
                Err(e) => {
                    eprintln!("cannot read {}: {e}", args[i]);
                    process::exit(1);
                }
            }
            i += 1;
        }
    }

    if !batch.is_empty() {
        println!("karmazyn_shell {VERSION} — batch ({} cmds)", batch.len());
        if let Some((false, msg)) = &disk_line {
            println!("[WARN] disk — {msg}");
        }
        let mut failed = false;
        for cmd in batch {
            println!("k$ {cmd}");
            let outcome = dispatch(&app, &cmd);
            autosync(&app);
            match outcome {
                Outcome::Ok => {}
                Outcome::Quit => break,
                Outcome::Err => {
                    failed = true;
                    break;
                }
            }
        }
        if failed {
            process::exit(1);
        }
        return;
    }

    app.lua.enable_stdin(true);
    app.journal.set(true);
    let czas_report = czas::check(&app.store);
    let period = epoch_period();
    print_boot(&app, tools, &disk_line, &console_line, &net_line, &czas_report, period, &protection);
    // stempel czasu jest treścią świata: zapis od razu, nie po pierwszym poleceniu
    autosync(&app);
    println!("karmazyn_shell {VERSION} — Stage 2 (native, no Python)");
    println!("thermal={thermal}  lisp: (   lua: `lua <chunk>`   tool: `tool <etykieta> [args]`   type `help`");

    // Wejście czyta osobny wątek, ale tylko na żądanie: jedna linia na jedno
    // `ask`. Gdy polecenie samo czyta klawiaturę (edit, nano), wątek stoi.
    // Gość Lua i Store zostają w tym wątku; epoki biegną między liniami.
    let (want_tx, want_rx) = mpsc::channel::<()>();
    let (line_tx, line_rx) = mpsc::channel::<Option<String>>();
    thread::spawn(move || {
        let stdin = io::stdin();
        while want_rx.recv().is_ok() {
            let mut line = String::new();
            let got = match stdin.lock().read_line(&mut line) {
                Ok(0) | Err(_) => None,
                Ok(_) => Some(line),
            };
            if line_tx.send(got).is_err() {
                break;
            }
        }
    });
    let ask = |prompt: bool| {
        if prompt {
            print!("k$ ");
            let _ = io::stdout().flush();
        }
        let _ = want_tx.send(());
    };
    ask(true);
    let mut next_epoch = period.map(|p| Instant::now() + p);
    loop {
        let msg = match (next_epoch, period) {
            (Some(at), Some(p)) => {
                match line_rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(m) => m,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        guarded("epoka", (), || {
                            run_epochs(&app, 1, false);
                            autosync(&app);
                        });
                        let now = Instant::now();
                        // po długim poleceniu nie nadrabiamy epok seriami
                        next_epoch = Some(if at + p > now { at + p } else { now + p });
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => None,
                }
            }
            _ => line_rx.recv().unwrap_or(None),
        };
        let Some(line) = msg else {
            if is_pid1() {
                thread::sleep(Duration::from_millis(200));
                ask(false);
                continue;
            }
            break;
        };
        let line = line.trim();
        if line.is_empty() {
            ask(true);
            continue;
        }
        let outcome = guarded(line, Outcome::Err, || {
            let outcome = dispatch(&app, line);
            autosync(&app);
            outcome
        });
        match outcome {
            Outcome::Ok => {}
            Outcome::Quit => {
                if !is_pid1() {
                    break;
                }
                println!("pid 1 stays");
            }
            Outcome::Err => {
                // interactive: print already done; stay in REPL
            }
        }
        ask(true);
    }
    println!("bye");
}

/// Panika w procesie 1 kończy się paniką jądra („Attempted to kill init”).
/// Polecenie albo epoka, które spanikują, zostają przerwane, a shell działa
/// dalej. Szczegóły (miejsce, komunikat) wypisuje domyślny hook paniki.
fn guarded<T>(what: &str, fallback: T, f: impl FnOnce() -> T) -> T {
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(_) => {
            println!("[{}] przerwane przez panikę — shell działa dalej", clip(what, 60));
            fallback
        }
    }
}

fn dispatch(app: &App, line: &str) -> Outcome {
    let t = line.trim();
    if app.journal.get() {
        dziennik::record(&app.store, app.lua.epoch(), "shell", &clip(t, 200));
    }
    if t.starts_with('(') {
        return eval_lisp(app, t);
    }
    if let Some(rest) = t.strip_prefix("lisp ").or_else(|| t.strip_prefix("lisp\t")) {
        return eval_lisp(app, rest.trim());
    }
    if t == "lua" {
        println!("usage: lua <chunk>");
        return Outcome::Err;
    }
    if let Some(rest) = t.strip_prefix("lua ").or_else(|| t.strip_prefix("lua\t")) {
        return eval_lua(app, rest.trim());
    }
    // zapytanie do bazy idzie dosłownie (spacje, cudzysłowy, @ bez zmian)
    if t == "db" {
        return db_cmd(app, "");
    }
    if let Some(rest) = t.strip_prefix("db ").or_else(|| t.strip_prefix("db\t")) {
        return db_cmd(app, rest);
    }
    // interfejs agenta Karmin_Ae przez Karmin_DB
    if t == "agent" || t.starts_with("agent ") || t.starts_with("agent\t") {
        let parts: Vec<&str> = t.split_whitespace().collect();
        return agent::agent_cmd(&app.store, &app.db, &parts);
    }
    if t == "tool" || t == ":tool" || t == ":tools" {
        return run_tool(app, "");
    }
    if let Some(rest) = t
        .strip_prefix(":tool ")
        .or_else(|| t.strip_prefix(":tool\t"))
        .or_else(|| t.strip_prefix("tool "))
        .or_else(|| t.strip_prefix("tool\t"))
    {
        return run_tool(app, rest.trim());
    }
    let resolved = match resolve_labels(&app.store, t) {
        Ok(r) => r,
        Err(e) => {
            println!("{e}");
            return Outcome::Err;
        }
    };
    let t = resolved.as_str();
    let parts: Vec<&str> = t.split_whitespace().collect();
    let head = parts.first().copied().unwrap_or("");
    if head.eq_ignore_ascii_case("load") {
        if parts.len() < 2 {
            println!("usage: load <path>");
            return Outcome::Err;
        }
        match app.store.load_snapshot_file(parts[1]) {
            Ok(()) => {
                app.lisp.remount_repl(&app.store);
                app.lua.remount_session(&app.store);
                let st = app.store.stats();
                println!(
                    "loaded {}  atoms={} bubbles={} reaped={}",
                    parts[1], st.total, st.bubbles, st.reaped
                );
                Outcome::Ok
            }
            Err(e) => {
                println!("load err: {e}");
                Outcome::Err
            }
        }
    } else if head.eq_ignore_ascii_case("edit") {
        edit_file(app, &parts)
    } else if head.eq_ignore_ascii_case("run") {
        run_program(app, &parts)
    } else if head.eq_ignore_ascii_case("sync") {
        disk_sync(app)
    } else if head.eq_ignore_ascii_case("disk") {
        disk_status(app, &parts)
    } else if head.eq_ignore_ascii_case("odblokuj") {
        odblokuj(app)
    } else if head.eq_ignore_ascii_case("ochrona") {
        for l in security::status_lines() {
            println!("{l}");
        }
        Outcome::Ok
    } else if head.eq_ignore_ascii_case("net") {
        net_cmd(app, &parts)
    } else if head.eq_ignore_ascii_case("kcc") {
        kcc_cmd(app, &parts)
    } else if head.eq_ignore_ascii_case("dziennik") {
        dziennik_cmd(app, &parts)
    } else if head.eq_ignore_ascii_case("czas") {
        czas_cmd(app)
    } else if head.eq_ignore_ascii_case("servitor") {
        servitor_cmd(app, &parts)
    } else if head.eq_ignore_ascii_case("dzwiek") {
        dzwiek_cmd(app, &parts)
    } else if head.eq_ignore_ascii_case("radio") {
        radio::cmd(app, &parts)
    } else if head.eq_ignore_ascii_case("tick") {
        shell_tick(app, &parts)
    } else if head.eq_ignore_ascii_case("settle") {
        shell_settle(app, &parts)
    } else {
        dispatch_cmd(&app.store, t)
    }
}

/// Store ticks and the Lua session epoch stay on the same count.
fn shell_tick(app: &App, parts: &[&str]) -> Outcome {
    let n = parts.get(1).and_then(|x| x.parse::<u32>().ok()).unwrap_or(1);
    let steps = if n <= 1 { 1 } else { n };
    run_epochs(app, steps, true);
    println!("tick x{n}");
    Outcome::Ok
}

fn shell_settle(app: &App, parts: &[&str]) -> Outcome {
    let Some(n) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
        println!("usage: settle <n>");
        return Outcome::Err;
    };
    run_epochs(app, n, true);
    println!("settle {n}");
    Outcome::Ok
}

/// Epoka po epoce: tick Store (chłodzenie, vacuum), epoka sesji Lua i krok
/// servitorów. Servitor ma swoją epokę dopiero po ticku, więc T z tej epoki
/// decyduje, czy wstaje. `echo`: notatki także na ekran (`tick`, `settle`);
/// epoki zegara piszą tylko do dziennika, żeby nie wchodzić w linię operatora.
fn run_epochs(app: &App, n: u32, echo: bool) {
    for _ in 0..n {
        app.store.tick();
        app.lua.add_epoch(1);
        // zdarzenie nośnika (T1 dzierżawy) działa przez T: budzi, nie woła
        if dhcp::due() {
            servitor::wake_if_asleep(&app.store, DHCP_SERVITOR);
        }
        // zerwany strumień radia z tej sesji, zamiar każe grać: też przez T
        if radio::do_wznowienia(&app.store, &app.dzwiek, dhcp::now_secs()) {
            servitor::wake_if_asleep(&app.store, radio::SERVITOR);
        }
        for (name, note) in servitor::step(&app.store, &app.lua) {
            if echo {
                println!("servitor {name}: {note}");
            }
            if app.journal.get() {
                dziennik::record(&app.store, app.lua.epoch(), &format!("servitor:{name}"), &note);
            }
        }
    }
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let head: String = s.chars().take(n).collect();
    format!("{head}…")
}

/// `kcc <etykieta> [--safe] [--c]`: K0 z bąbla kodu → C99 w atomie `c`.
fn kcc_cmd(app: &App, parts: &[&str]) -> Outcome {
    let label = parts.iter().skip(1).find(|p| !p.starts_with("--")).copied();
    let flag = |f: &str| parts.contains(&f);
    let Some(label) = label else {
        println!("kcc {} — K0 → C99. usage: kcc <etykieta> [--safe] [--c]", kcc::VERSION);
        println!("  źródło: bąbel kodu (np. edit hello.k0), #include \"lib.k0\" = bąbel lib.k0");
        return Outcome::Err;
    };
    match kompilator::compile(&app.store, &app.lua, label, flag("--safe")) {
        Ok(w) => {
            println!(
                "kcc: {label} → C99 {} B (atom {} `{}` w bąblu {label}){}",
                w.c.len(),
                w.atom,
                kompilator::C_BIND,
                if flag("--safe") { ", --safe" } else { "" }
            );
            if flag("--c") {
                print!("{}", w.c);
            }
            Outcome::Ok
        }
        Err(e) => {
            println!("kcc: {e}");
            Outcome::Err
        }
    }
}

fn dziennik_cmd(app: &App, parts: &[&str]) -> Outcome {
    let n = match parts.get(1).map(|p| p.parse::<usize>()) {
        None => 30,
        Some(Ok(n)) if n > 0 => n,
        _ => {
            println!("usage: dziennik [n]");
            return Outcome::Err;
        }
    };
    let lines = dziennik::tail(&app.store, n);
    if lines.is_empty() {
        println!("dziennik: pusto");
    }
    for line in lines {
        println!("{line}");
    }
    Outcome::Ok
}

fn czas_cmd(app: &App) -> Outcome {
    let r = czas::check(&app.store);
    println!("czas: {}", r.detail);
    if r.ok {
        Outcome::Ok
    } else {
        Outcome::Err
    }
}

fn servitor_cmd(app: &App, parts: &[&str]) -> Outcome {
    let verb = parts.get(1).copied().unwrap_or("");
    let label = parts.get(2).copied().unwrap_or("");
    let result = match (verb, label) {
        ("", _) => {
            let lines = servitor::list(&app.store);
            if lines.is_empty() {
                println!("servitory: żaden nie jest w zasięgu");
            }
            for line in lines {
                println!("{line}");
            }
            return Outcome::Ok;
        }
        ("up", l) if !l.is_empty() => servitor::up(&app.store, &app.lua, l),
        ("down", l) if !l.is_empty() => servitor::down(&app.store, l),
        _ => Err("usage: servitor | servitor up <etykieta> | servitor down <etykieta>".into()),
    };
    match result {
        Ok(msg) => {
            println!("{msg}");
            Outcome::Ok
        }
        Err(e) => {
            println!("{e}");
            Outcome::Err
        }
    }
}

fn eval_lisp(app: &App, src: &str) -> Outcome {
    // eval_line always returns a string (blad:… is language output, not a shell fail).
    let s = app.lisp.eval_line(&app.store, src);
    if !s.is_empty() {
        println!("{s}");
    }
    Outcome::Ok
}

/// Ziarno `lua_bin/*.lua` wchodzi do świata jako bąble, gdy etykiety jeszcze
/// nie ma. Potem katalog nie jest przestrzenią nazw: `tool` woła bąbel.
/// `Some(n)` = liczba bąbli kodu po wchłonięciu. `None` = brak katalogu ziarna.
fn absorb_seeds(app: &App) -> Option<usize> {
    let dir = if let Ok(dir) = env::var("KARMAZYN_LUA_BIN") {
        std::path::PathBuf::from(dir)
    } else {
        let exe = env::current_exe().ok()?;
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        let mut found = None;
        for _ in 0..8 {
            let Some(d) = dir else {
                break;
            };
            let candidate = d.join("lua_bin");
            if candidate.is_dir() {
                found = Some(candidate);
                break;
            }
            dir = d.parent().map(|p| p.to_path_buf());
        }
        found?
    };
    if !dir.is_dir() {
        return None;
    }
    if let Err(e) = app.lua.absorb_dir(&app.store, &dir) {
        eprintln!("narzędzia: {e}");
        return None;
    }
    Some(app.lua.all_tool_names(&app.store).len())
}

/// Linie startowe na ekran i do dziennika.
fn print_boot(
    app: &App,
    tools: Option<usize>,
    disk: &Option<(bool, String)>,
    console: &Option<Result<Vec<String>, String>>,
    net: &Option<Result<String, String>>,
    czas: &czas::Report,
    period: Option<Duration>,
    protection: &security::Applied,
) {
    let color = console::is_terminal();
    let earlier = dziennik::count(&app.store);
    let line = |ok: bool, name: &str, detail: &str| {
        let code = if ok { "ok" } else { "warn" };
        boot_line(color, code, name, detail);
        let text = if detail.is_empty() {
            format!("{code} {name}")
        } else {
            format!("{code} {name} — {detail}")
        };
        dziennik::record(&app.store, app.lua.epoch(), "start", &text);
    };
    match console {
        Some(Ok(names)) => line(true, "console", &names.join(" + ")),
        Some(Err(e)) => line(false, "console", &format!("/dev/console ({e})")),
        None => {}
    }
    line(true, "store", "");
    line(true, "lisp", "");
    line(true, "lua", "");
    match tools {
        Some(n) if n > 0 => line(true, "narzędzia", &format!("{n} bąbli")),
        Some(_) => line(false, "narzędzia", "brak bąbli kodu"),
        None => {}
    }
    if let Some((ok, detail)) = disk {
        line(*ok, "disk", detail);
        if *ok {
            if let Some(note) = disk::fs_mirror_note(Path::new(disk::DATA_MOUNT), disk::fs_mirror_enabled()) {
                line(false, "fs", &note);
            }
        }
    }
    match net {
        Some(Ok(l)) => line(true, "net", l),
        Some(Err(e)) => line(false, "net", e),
        None => {}
    }
    if let Some((ok, detail)) = protection.boot_line() {
        line(ok, "ochrona", &detail);
    }
    line(czas.ok, "czas", &czas.detail);
    line(true, "dziennik", &format!("{earlier} wpisów z poprzednich sesji"));
    line(true, "servitory", &format!("{} w zasięgu", servitor::count(&app.store)));
    match period {
        Some(p) => line(true, "epoki", &format!("co {} ms", p.as_millis())),
        None => line(true, "epoki", "tylko tick / settle"),
    }
}

/// PID 1: sterownik sieci (moduły) i adres z `KARMAZYN_IP` albo z DHCP
/// (`KARMAZYN_NET=dhcp`). `None` = bez sieci.
fn open_net(app: &App) -> Option<Result<String, String>> {
    let mode = match net::mode_from_env() {
        Ok(net::Mode::Off) => return None,
        Ok(m) => m,
        Err(e) => return Some(Err(e)),
    };
    let _ = disk::load_modules();
    Some(match mode {
        net::Mode::Static(cfg) => net::bring_up(&cfg),
        net::Mode::Dhcp(iface) => take_lease(app, &iface),
        net::Mode::Off => unreachable!(),
    })
}

/// DHCP na `iface`; dzierżawa idzie do świata (atom `dhcp` w korzeniu `net`).
/// Servitor `dhcp` (bąbel kodu z ziarna) wchodzi w zasięg: odnowi dzierżawę po T1.
fn take_lease(app: &App, iface: &str) -> Result<String, String> {
    let lease = net::dhcp(iface)?;
    dhcp::record(&app.store, &lease);
    let mut line = lease.line();
    if lease.renew_secs > 0 && app.lua.code_src(&app.store, DHCP_SERVITOR).is_some() {
        match servitor::up(&app.store, &app.lua, DHCP_SERVITOR) {
            Ok(_) => line.push_str(&format!(", odnowienie po {} s", lease.renew_secs)),
            Err(e) => line.push_str(&format!(", bez odnowienia: {e}")),
        }
    }
    Ok(line)
}

const DHCP_SERVITOR: &str = "dhcp";

/// `karmazyn.net.odnow()` dla servitora `dhcp`: `nil` przed T1, napis po
/// odnowieniu (dzierżawa zapisana w świecie), błąd Lua, gdy serwer milczy.
fn install_net_host(app: &App) {
    let store = app.store.clone();
    let res = app.lua.host_fn("net", "odnow", move || {
        let Some((lease, way)) = net::renew()? else {
            return Ok(None);
        };
        dhcp::record(&store, &lease);
        Ok(Some(format!("odnowiona ({way}) {}", lease.line())))
    });
    if let Err(e) = res {
        eprintln!("karmazyn.net.odnow: {e}");
    }
}

/// `karmazyn.radio.wznow()` dla servitora `radio`: `nil` = nic do zrobienia,
/// napis = radio gra znowu, błąd Lua = próba nieudana (termin w zamiarze).
fn install_radio_host(app: &App) {
    let store = app.store.clone();
    let dzwiek = app.dzwiek.clone();
    if let Err(e) = app.lua.host_fn("radio", "wznow", move || radio::wznow(&store, &dzwiek)) {
        eprintln!("karmazyn.radio.wznow: {e}");
    }
}

/// Najdłuższy ton z konsoli (10 min). Gra w tle, konsola nie czeka.
const DZWIEK_MAX_MS: u64 = 600_000;

/// `dzwiek` (urządzenie i stan) · `dzwiek sinus <Hz> <ms>` (ton w tle) ·
/// `dzwiek stop`. Atomy dźwięku (1 s) są w bąblu `dzwiek:sinus` Store PID 1;
/// stygną w epokach PID 1, odtwarzacz sam nie tyka. Zagrany atom jest
/// nieosiągalny, więc nie idzie do świata na dysku.
fn dzwiek_cmd(app: &App, parts: &[&str]) -> Outcome {
    use karmazyn_dzwiek::odtwarzacz::{Odtwarzacz, Ustawienia};
    use karmazyn_dzwiek::{wyjscie, zrodlo::Sinus, Format};

    #[cfg(target_os = "linux")]
    if is_pid1() {
        let _ = disk::mount_dev();
        let _ = disk::load_modules();
    }
    let opis_stanu = |g: &karmazyn_dzwiek::odtwarzacz::Gra| {
        let s = g.stan();
        let ile = format!("{} ms, atomów {}, w kolejce {}, ciepłych {}", s.zagrane_ms, s.zagrane_atomy, s.w_kolejce, s.cieple);
        match g.wynik() {
            None => format!("gra: {ile}"),
            Some(Ok(())) => format!("koniec: {ile}"),
            Some(Err(e)) => format!("błąd: {}", e.trim_start_matches("dzwiek: ")),
        }
    };
    let res = match parts.get(1).copied() {
        None => {
            #[cfg(target_os = "linux")]
            let r = karmazyn_dzwiek::alsa::znajdz_urzadzenie(std::path::Path::new("/dev/snd"))
                .map(|p| format!("urządzenie {}", p.display()))
                .ok_or_else(|| "brak urządzenia odtwarzania w /dev/snd".to_string());
            #[cfg(not(target_os = "linux"))]
            let r: Result<String, String> = Ok("wyjście hosta".into());
            r.map(|u| match app.dzwiek.borrow().as_ref() {
                Some(g) => format!("{u}; {}", opis_stanu(g)),
                None => format!("{u}; cisza"),
            })
        }
        Some("stop") => {
            // zatrzymuje też radio (ten sam odtwarzacz) i jego zamiar
            radio::porzuc(&app.store);
            let gra = app.dzwiek.borrow_mut().take();
            match gra {
                Some(g) => g.zatrzymaj().map(|s| format!("zatrzymano po {} ms", s.zagrane_ms)),
                None => Ok("cisza".into()),
            }
        }
        Some("sinus") => {
            let hz = parts.get(2).and_then(|s| s.parse::<f64>().ok());
            let ms = parts.get(3).and_then(|s| s.parse::<u64>().ok());
            match (hz, ms) {
                (Some(hz), Some(ms)) if ms > 0 && ms <= DZWIEK_MAX_MS => (|| {
                    // poprzedni dźwięk (także radio) oddaje urządzenie, zanim otworzy je nowy
                    radio::porzuc(&app.store);
                    if let Some(g) = app.dzwiek.borrow_mut().take() {
                        let _ = g.zatrzymaj();
                    }
                    let f = Format::CD;
                    let src = Sinus::new(f, hz, ms)?;
                    let out = wyjscie::systemowe(f)?;
                    let ust = Ustawienia { atomow_na_epoke: 0, ..Ustawienia::default() };
                    let o = Odtwarzacz::new(&app.store, "sinus", Box::new(src), out, ust)?;
                    *app.dzwiek.borrow_mut() = Some(o.graj_w_tle());
                    Ok(format!("gra sinus {hz} Hz, {ms} ms ({})", f.opis()))
                })(),
                _ => Err(format!("usage: dzwiek sinus <Hz> <ms>  (1..{DZWIEK_MAX_MS} ms)")),
            }
        }
        _ => Err("usage: dzwiek | dzwiek sinus <Hz> <ms> | dzwiek stop".into()),
    };
    match res {
        Ok(l) => {
            println!("dzwiek: {l}");
            Outcome::Ok
        }
        Err(e) => {
            println!("dzwiek: {}", e.trim_start_matches("dzwiek: "));
            Outcome::Err
        }
    }
}

/// `net` / `net status` · `net down [iface]` · `net up [iface]` · `net dhcp [iface]` · `net dns …`.
/// Zmiana stanu tylko na płycie (PID 1) — shell na hoście nie rusza sieci hosta.
fn net_cmd(app: &App, parts: &[&str]) -> Outcome {
    let sub = parts.get(1).copied().unwrap_or("status");
    let iface = parts.get(2).copied();
    let change = |what: &str| -> Option<Outcome> {
        if is_pid1() {
            return None;
        }
        println!("net {what}: tylko na płycie (PID 1)");
        Some(Outcome::Err)
    };
    let res = match sub {
        "status" => match net::status() {
            Ok(lines) => {
                if lines.is_empty() {
                    println!("net: brak interfejsów");
                }
                for l in lines {
                    println!("{l}");
                }
                return Outcome::Ok;
            }
            Err(e) => Err(e),
        },
        "down" => {
            if let Some(o) = change("down") {
                return o;
            }
            net::down(&iface.map(str::to_string).unwrap_or_else(net::default_iface))
        }
        "up" => {
            if let Some(o) = change("up") {
                return o;
            }
            let _ = disk::load_modules();
            match net::up(iface) {
                Ok(Some(l)) => Ok(l),
                // KARMAZYN_NET=dhcp: `net up` bierze dzierżawę
                Ok(None) => take_lease(app, &iface.map(str::to_string).unwrap_or_else(net::default_iface)),
                Err(e) => Err(e),
            }
        }
        "dhcp" => {
            if iface == Some("pokaż") || iface == Some("pokaz") {
                match dhcp::recorded(&app.store) {
                    Some(t) => print!("{t}"),
                    None => println!("net dhcp: brak dzierżawy w świecie"),
                }
                return Outcome::Ok;
            }
            if let Some(o) = change("dhcp") {
                return o;
            }
            let _ = disk::load_modules();
            take_lease(app, &iface.map(str::to_string).unwrap_or_else(net::default_iface))
        }
        "dns" => return net_dns(app, &parts[2..]),
        _ => {
            println!("usage: net [status] | net down [iface] | net up [iface] | net dhcp [iface|pokaż] | net dns [nazwa | serwer <adres[:port]>,… | serwer -]");
            return Outcome::Err;
        }
    };
    match res {
        Ok(l) => {
            println!("net {sub}: {l}");
            Outcome::Ok
        }
        Err(e) => {
            println!("net {sub}: {e}");
            Outcome::Err
        }
    }
}

/// `net dns` (serwery i pamięć) · `net dns <nazwa>` · `net dns serwer <adres[:port]>,…`
/// · `net dns serwer -` (z powrotem KARMAZYN_DNS / dzierżawa).
fn net_dns(app: &App, args: &[&str]) -> Outcome {
    match args {
        [] => {
            let (v, from) = dns::servers(&app.store);
            if v.is_empty() {
                println!("net dns: brak serwera (net dns serwer <adres> · KARMAZYN_DNS · dzierżawa DHCP)");
            } else {
                let l: Vec<String> = v.iter().map(|a| a.to_string()).collect();
                println!("net dns: {} ({from})", l.join(","));
            }
            for e in dns::cached(&app.store) {
                println!("  {e}");
            }
            Outcome::Ok
        }
        ["serwer", "-"] => {
            dns::set_servers(&app.store, None);
            let (v, from) = dns::servers(&app.store);
            let l: Vec<String> = v.iter().map(|a| a.to_string()).collect();
            println!("net dns serwer: usunięty; teraz {} ({from})", if l.is_empty() { "-".into() } else { l.join(",") });
            Outcome::Ok
        }
        ["serwer", rest @ ..] if !rest.is_empty() => match dns::parse_servers(&rest.join(" ")) {
            Ok(v) if !v.is_empty() => {
                dns::set_servers(&app.store, Some(&v));
                let l: Vec<String> = v.iter().map(|a| a.to_string()).collect();
                println!("net dns serwer: {}", l.join(","));
                Outcome::Ok
            }
            Ok(_) => {
                println!("usage: net dns serwer <adres[:port]>,… | net dns serwer -");
                Outcome::Err
            }
            Err(e) => {
                println!("net dns serwer: {e}");
                Outcome::Err
            }
        },
        [name] => match dns::resolve(&app.store, name) {
            Ok(r) => {
                let l: Vec<String> = r.addrs.iter().map(|a| a.to_string()).collect();
                let ttl = if r.ttl > 0 { format!("ttl {} s, ", r.ttl) } else { String::new() };
                println!("net dns: {name} → {} ({ttl}z {})", l.join(","), r.from);
                Outcome::Ok
            }
            Err(e) => {
                println!("net dns: {e}");
                Outcome::Err
            }
        },
        _ => {
            println!("usage: net dns [nazwa | serwer <adres[:port]>,… | serwer -]");
            Outcome::Err
        }
    }
}

/// `db connect [host[:port]] [port]` · `db info` · `db close` · `db <zapytanie>`
/// · `db kim` · `db znane` · `db zapomnij <host:port|node_id>`.
/// Zapytanie idzie tunelem Cynober-Secure-1.3 (HSS/ECDH + podpis węzła + HSL)
/// do Karmin_DB. Serwer podpisuje się kluczem węzła; jego klucz przypina bąbel
/// `znane_węzły` (`/data/cynober/znane_wezly.json`). Nieznany serwer: pytanie
/// na terminalu, bez terminala odmowa. PSK, profil HSS i `server_pk` bierze
/// klient z aktywnego profilu w `client.json` (obok `master.key`), gdy
/// środowisko ich nie podało. Bez `db connect` pierwsze zapytanie łączy z
/// `KARMAZYN_DB=host:port`.
fn db_cmd(app: &App, rest: &str) -> Outcome {
    let rest = rest.trim();
    let (head, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    match head.to_ascii_lowercase().as_str() {
        "" | "info" => {
            match app.db.borrow().as_ref() {
                Some(c) => {
                    let i = &c.info;
                    println!(
                        "db {} {}{} hsl={} psk={} qkd={} epoch={} {} → {} kafs={} {}",
                        i.remote_version,
                        i.crypto_mode,
                        i.hss_profile.as_deref().map(|p| format!("/{p}")).unwrap_or_default(),
                        i.hsl,
                        i.psk,
                        i.qkd_hybrid,
                        i.epoch.map(|e| e.to_string()).unwrap_or_else(|| "-".into()),
                        i.node_local,
                        i.node_remote,
                        c.kafs_enabled(),
                        server_note(i)
                    );
                }
                None => println!("db: brak połączenia (`db connect <host> [port]` albo KARMAZYN_DB)"),
            }
            Outcome::Ok
        }
        "close" => {
            *app.db.borrow_mut() = None;
            println!("db: zamknięto");
            Outcome::Ok
        }
        "kim" => db_kim(app),
        "znane" => db_znane(),
        "zapomnij" => db_zapomnij(tail.trim()),
        "connect" => {
            let mut it = tail.split_whitespace();
            let target = it.next().map(str::to_string).or_else(|| env::var("KARMAZYN_DB").ok());
            let Some(target) = target else {
                println!("usage: db connect <host> [port]   (albo KARMAZYN_DB=host:port)");
                return Outcome::Err;
            };
            db_connect(app, &target, it.next())
        }
        _ => {
            if app.db.borrow().is_none() {
                let Ok(target) = env::var("KARMAZYN_DB") else {
                    println!("db: brak połączenia (`db connect <host> [port]` albo KARMAZYN_DB)");
                    return Outcome::Err;
                };
                if db_connect(app, &target, None) == Outcome::Err {
                    return Outcome::Err;
                }
            }
            let res = app.db.borrow_mut().as_mut().expect("połączono").query(rest);
            match res {
                Ok(v) => {
                    if let Some(e) = v.get("error") {
                        println!("db error: {e}");
                        return Outcome::Err;
                    }
                    let results = v.get("results").and_then(|r| r.as_array()).cloned().unwrap_or_default();
                    for r in &results {
                        println!("{r}");
                    }
                    let failed = results
                        .iter()
                        .any(|r| r.get("status").and_then(|s| s.as_str()) == Some("error"));
                    if failed { Outcome::Err } else { Outcome::Ok }
                }
                Err(e) => {
                    // po błędzie tunel jest niewiarygodny (jak w cynober_client)
                    *app.db.borrow_mut() = None;
                    println!("db: {e} — tunel zamknięty");
                    Outcome::Err
                }
            }
        }
    }
}

fn db_connect(app: &App, target: &str, port: Option<&str>) -> Outcome {
    let (host, port) = match (target.rsplit_once(':'), port) {
        (_, Some(p)) => (target.to_string(), p.parse().ok()),
        (Some((h, p)), None) if !h.contains(':') => (h.to_string(), p.parse().ok()),
        _ => (target.to_string(), Some(karmazyn_cynober::DEFAULT_PORT)),
    };
    let Some(port) = port else {
        println!("db: zły port");
        return Outcome::Err;
    };
    // Nieznany serwer: pytanie tylko na terminalu; bez niego (rura, skrypt) odmowa.
    let ask = |address: &str, fp: &str, nid: &str| ask_trust(address, fp, nid);
    let trust = karmazyn_cynober::identity::Trust {
        expected: None,
        prompt: console::is_terminal().then_some(&ask as &dyn Fn(&str, &str, &str) -> bool),
    };
    // nazwę rozwiązuje PID 1 (dns.rs), nie libc: płyta nie ma /etc/resolv.conf
    let addr = match dns::resolve_addr(&app.store, &host, port) {
        Ok(a) => a,
        Err(e) => {
            println!("db: {host}:{port}: {e}");
            return Outcome::Err;
        }
    };
    match karmazyn_cynober::Client::connect_resolved(&host, port, addr, Duration::from_secs(30), &trust) {
        Ok(c) => {
            let i = &c.info;
            println!(
                "db: {host}:{port} {}{}{} hsl={} {} {}",
                i.crypto_mode,
                i.hss_profile.as_deref().map(|p| format!("/{p}")).unwrap_or_default(),
                if i.psk { "+psk" } else { "" },
                i.hsl,
                i.node_remote,
                server_note(i)
            );
            *app.db.borrow_mut() = Some(c);
            Outcome::Ok
        }
        Err(e) => {
            println!("db: {host}:{port}: {e}");
            Outcome::Err
        }
    }
}

/// Jak serwer jest uwierzytelniony: odcisk i źródło zaufania, albo ostrzeżenie.
fn server_note(i: &karmazyn_cynober::SessionInfo) -> String {
    match &i.server {
        Some(p) => format!("{} ({})", p.fingerprint, p.source),
        None => "BEZ TOŻSAMOŚCI (1.2, CYNOBER_ALLOW_UNAUTH)".into(),
    }
}

/// Jedna linia z klawiatury. Wątek wejścia REPL czeka wtedy na `ask`.
fn read_answer() -> String {
    let mut a = String::new();
    let _ = io::stdin().lock().read_line(&mut a);
    a.trim().to_lowercase()
}

/// TOFU: pierwszy kontakt z serwerem.
fn ask_trust(address: &str, fp: &str, nid: &str) -> bool {
    println!("  [Φ-ID] Nieznany serwer {address}");
    println!("  odcisk:  {fp}");
    println!("  node_id: {nid}");
    print!("  Zaufać i przypiąć? [t/N]: ");
    let _ = io::stdout().flush();
    matches!(read_answer().as_str(), "t" | "tak" | "y" | "yes")
}

/// `db kim` — tożsamość tego węzła i serwera bieżącej sesji.
fn db_kim(app: &App) -> Outcome {
    match karmazyn_cynober::identity::load_or_create_identity() {
        Ok(me) => println!("db kim: ten węzeł {} node_id {}", me.fingerprint(), me.node_id()),
        Err(e) => {
            println!("db kim: {e}");
            return Outcome::Err;
        }
    }
    if let Some(c) = app.db.borrow().as_ref() {
        println!("db kim: serwer   {} → {}", c.info.node_remote, server_note(&c.info));
    }
    Outcome::Ok
}

/// `db znane` — przypięte węzły (bąbel `znane_węzły`).
fn db_znane() -> Outcome {
    let known = match karmazyn_cynober::identity::KnownNodes::load() {
        Ok(k) => k,
        Err(e) => {
            println!("db znane: {e}");
            return Outcome::Err;
        }
    };
    let all = known.all();
    if all.is_empty() {
        println!("db znane: brak przypiętych węzłów");
    }
    for n in all {
        let fp = karmazyn_cynober::identity::fingerprint_hex(&n.pk).unwrap_or_else(|| "?".into());
        println!(
            "db znane: {fp} node_id {} {} od {} [{}]",
            n.node_id,
            n.source,
            n.first_seen,
            n.addresses.join(", ")
        );
    }
    Outcome::Ok
}

/// `db zapomnij <host:port|node_id>` — usuwa pin; następne połączenie to znów TOFU.
fn db_zapomnij(target: &str) -> Outcome {
    if target.is_empty() {
        println!("usage: db zapomnij <host:port|node_id>");
        return Outcome::Err;
    }
    let mut known = match karmazyn_cynober::identity::KnownNodes::load() {
        Ok(k) => k,
        Err(e) => {
            println!("db zapomnij: {e}");
            return Outcome::Err;
        }
    };
    let Some(n) = known.by_node_id(target).or_else(|| known.by_address(target)) else {
        println!("db zapomnij: {target}: nie ma takiego węzła");
        return Outcome::Err;
    };
    if console::is_terminal() {
        print!("  Zapomnieć {} ({})? [t/N]: ", n.node_id, n.addresses.join(", "));
        let _ = io::stdout().flush();
        if !matches!(read_answer().as_str(), "t" | "tak" | "y" | "yes") {
            println!("db zapomnij: bez zmian");
            return Outcome::Ok;
        }
    }
    match known.forget(&n.node_id) {
        Ok(_) => {
            println!("db zapomnij: {} zapomniany", n.node_id);
            Outcome::Ok
        }
        Err(e) => {
            println!("db zapomnij: {e}");
            Outcome::Err
        }
    }
}

/// Trwałość: `KARMAZYN_WORLD=<plik.kafd>` wprost (host), inaczej PID 1
/// podłącza `KARMAZYN_DISK` (domyślnie /dev/vda) jako ext4 pod /data.
/// Świat z dysku wraca do Store. `None` = trwałość wyłączona.
fn open_disk(app: &mut App) -> Option<(bool, String)> {
    let world = env::var("KARMAZYN_WORLD").ok().map(|w| w.trim().to_string());
    let (storage, line) = match world {
        Some(w) if w == "none" => return None,
        Some(w) if !w.is_empty() => (Some(Storage::new(w.clone().into(), None)), Ok(String::new())),
        _ => {
            let dev = match env::var("KARMAZYN_DISK") {
                Ok(p) if p.trim().is_empty() || p.trim() == "none" => return None,
                Ok(p) => p.trim().to_string(),
                Err(_) if is_pid1() => disk::DEFAULT_DEVICE.to_string(),
                Err(_) => return None,
            };
            if !is_pid1() {
                return Some((false, format!("{dev}: dysk tylko jako PID 1; na hoście KARMAZYN_WORLD=<plik.kafd>")));
            }
            *app.pending_device.borrow_mut() = Some(dev.clone());
            disk::attach_device(&dev, false)
        }
    };
    let mut detail = match line {
        Ok(d) => d,
        Err(e) => return Some((false, e)),
    };
    let st = storage?;
    *app.pending_device.borrow_mut() = None;
    let ok = attach_world(app, st, &mut detail);
    Some((ok, detail))
}

/// Wczytuje świat do Store i podpina magazyn. Opis dopisuje do `detail`.
/// Dysk płyty (`device`): najpierw klucz główny pod hasłem (`klucz`); bez
/// odblokowania świat zostaje zamknięty, a zapis wstrzymany.
fn attach_world(app: &App, st: Storage, detail: &mut String) -> bool {
    if st.device.is_some() {
        let sep = if detail.is_empty() { "" } else { ", " };
        match klucz::unlock(true) {
            Ok(note) => {
                detail.push_str(&format!("{sep}{note}"));
                if let Some(c) = klucz::seal_client_config() {
                    detail.push_str(&format!(", {c}"));
                }
            }
            Err(e) => {
                detail.push_str(&format!("{sep}{e}"));
                st.hold();
                *app.storage.borrow_mut() = Some(st);
                return false;
            }
        }
    }
    let sep = if detail.is_empty() { "" } else { ", " };
    let world = st.world.display().to_string();
    let ok = match st.load(&app.store) {
        Ok(Some(_)) => {
            app.lisp.remount_repl(&app.store);
            app.lua.remount_session(&app.store);
            let s = app.store.stats();
            detail.push_str(&format!("{sep}świat {world} atoms={} bubbles={}", s.total, s.bubbles));
            true
        }
        Ok(None) => {
            let how = if app.autosync { "autosync" } else { "`sync` zapisze stan" };
            detail.push_str(&format!("{sep}nowy świat {world}, {how}"));
            true
        }
        Err(e) => {
            detail.push_str(&format!("{sep}{e}"));
            false
        }
    };
    *app.storage.borrow_mut() = Some(st);
    // stan po starcie (wczytany albo pusty) liczy się jako zapisany
    app.synced.set(content_hash(&app.store.export_snapshot()));
    ok
}

/// Skrót treści Store dla autosync: atomy (S, E, token, payload), bąble,
/// powiązania, korzenie. Bez T i liczników META, więc odczyt, który tylko
/// grzeje atom, nie pisze na dysk. Temperaturę zapisuje `sync` albo
/// następna zmiana treści.
/// Wpisy dziennika (atomy `E = dziennik` i ich powiązania) nie liczą się:
/// jadą na dysk z najbliższą prawdziwą zmianą albo `sync`.
fn content_hash(snap: &StoreSnapshot) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for a in snap.atoms.iter().filter(|a| a.e != dziennik::E) {
        (a.id, &a.s, &a.e, a.value_token, &a.payload).hash(&mut h);
    }
    for b in &snap.bubbles {
        (b.id, &b.label, b.parent).hash(&mut h);
    }
    let journal: std::collections::HashSet<_> = snap
        .bubbles
        .iter()
        .filter(|b| b.label == dziennik::LABEL)
        .map(|b| b.id)
        .collect();
    let mut binds: Vec<_> = snap
        .binds
        .iter()
        .filter(|b| !journal.contains(&b.bid))
        .map(|b| (b.bid, &b.name, b.aid))
        .collect();
    binds.sort();
    binds.hash(&mut h);
    let mut roots = snap.roots.clone();
    roots.sort();
    roots.hash(&mut h);
    h.finish()
}

/// Zapis na dysk, gdy treść różni się od ostatnio zapisanej (`content_hash`).
/// `None` = nic do zrobienia (brak dysku, autosync wyłączony, bez zmian).
fn write_if_changed(app: &App) -> Option<Result<usize, String>> {
    let guard = app.storage.borrow();
    // świat nieczytelny: cicho (linia startowa, `disk` i `sync` mówią o tym)
    let st = guard.as_ref().filter(|s| s.writable())?;
    let h = content_hash(&app.store.export_snapshot());
    if h == app.synced.get() {
        return None;
    }
    let r = st.save(&app.store).map(|r| r.docs);
    if r.is_ok() {
        app.synced.set(h);
        if disk::fs_mirror_enabled() {
            project_programs(app);
        }
    }
    Some(r)
}

/// Jawna kopia wirtualnego systemu plików na zamontowanym dysku: `/data/fs/...`.
/// Tylko z `KARMAZYN_FS_MIRROR` (zob. [`disk::fs_mirror_enabled`]).
fn project_programs(app: &App) {
    let root = Path::new(disk::DATA_MOUNT);
    for d in app.lua.fs_dirs(&app.store) {
        for f in app.lua.fs_files(&app.store, &d) {
            if let Some(bytes) = app.lua.fs_read(&app.store, &d, &f) {
                let _ = disk::project_program(root, &d, &f, &bytes);
            }
        }
    }
}

/// Po każdym poleceniu. Cicho, gdy się udało; błąd idzie na ekran.
fn autosync(app: &App) {
    if !app.autosync {
        return;
    }
    if let Some(Err(e)) = write_if_changed(app) {
        println!("autosync err: {e}");
    }
}

/// `edit <etykieta>`: edytor z kursorem na źródle bąbla. Składnię Lua
/// sprawdza przy zapisie (ostrzega, zapisuje mimo to).
fn edit_file(app: &App, parts: &[&str]) -> Outcome {
    let target = parts.get(1).copied().unwrap_or("");
    if let Some((dir, file)) = LuaEvaluator::fs_split(target) {
        return edit_program(app, dir, file);
    }
    if !LuaEvaluator::code_label(target) {
        println!("usage: edit <etykieta> | edit <katalog>/<plik>");
        return Outcome::Err;
    }
    let text = app
        .lua
        .code_read(&app.store, target)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let mut save = |text: &str| -> Result<String, String> {
        let warn = app.lua.check_syntax(target, text).err();
        app.lua.code_write(&app.store, target, text.as_bytes())?;
        let disk = match (app.autosync, write_if_changed(app)) {
            (true, Some(Ok(_))) => ", świat zapisany".to_string(),
            (true, Some(Err(e))) => format!(", dysk: {e}"),
            _ => String::new(),
        };
        Ok(match warn {
            Some(e) => format!("Zapisano{disk}, ale błąd składni: {e}"),
            None => format!("Zapisano {target}{disk}"),
        })
    };
    // bąbel kodu to źródło Lua (`check_syntax` przy zapisie)
    match editor::run(target, &text, "lua", &mut save) {
        Ok(()) => {
            println!("edit: zamknięto {target}");
            Outcome::Ok
        }
        Err(e) => {
            println!("{e}");
            Outcome::Err
        }
    }
}

/// `edit katalog/plik`: plik w wirtualnym systemie plików. `.lua` jest programem.
fn edit_program(app: &App, dir: &str, file: &str) -> Outcome {
    let text = app
        .lua
        .fs_read(&app.store, dir, file)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let kind = if file.ends_with(".lua") || app.lua.fs_kind(&app.store, dir, file).as_deref() == Some("lua")
    {
        "lua".to_string()
    } else {
        app.lua
            .fs_kind(&app.store, dir, file)
            .unwrap_or_else(|| "txt".into())
    };
    let title = format!("{dir}/{file}");
    let mut save = |text: &str| -> Result<String, String> {
        let warn = (kind == "lua").then(|| app.lua.check_syntax(&title, text).err()).flatten();
        app.lua.fs_write(&app.store, dir, file, &kind, text.as_bytes())?;
        let mirrored = if !disk::fs_mirror_enabled() {
            String::new()
        } else {
            match disk::project_program(Path::new(disk::DATA_MOUNT), dir, file, text.as_bytes()) {
                Ok(()) if Path::new(disk::DATA_MOUNT).is_dir() => {
                    format!(", jawna kopia {}/fs/{dir}/{file}", disk::DATA_MOUNT)
                }
                Ok(()) => String::new(),
                Err(e) => format!(", plik: {e}"),
            }
        };
        let disk = match (app.autosync, write_if_changed(app)) {
            (true, Some(Ok(_))) => ", świat zapisany".to_string(),
            (true, Some(Err(e))) => format!(", dysk: {e}"),
            _ => String::new(),
        };
        Ok(match warn {
            Some(e) => format!("Zapisano{disk}{mirrored}, ale błąd składni: {e}"),
            None => format!("Zapisano {title}{disk}{mirrored}"),
        })
    };
    match editor::run(&title, &text, &kind, &mut save) {
        Ok(()) => {
            println!("edit: zamknięto {title}");
            Outcome::Ok
        }
        Err(e) => {
            println!("{e}");
            Outcome::Err
        }
    }
}

/// `run katalog/plik [arg...]`. Z `KARMAZYN_FS_MIRROR`: brak w Store, a jest kopia
/// na `/data/fs`, wciąga ją do Store. Bez niej plik spoza świata (bez KAFX, bez
/// uwierzytelnienia) nie wchodzi.
fn run_program(app: &App, parts: &[&str]) -> Outcome {
    let spec = parts[1..].join(" ");
    if spec.is_empty() {
        println!("usage: run <katalog>/<plik> [arg...]");
        return Outcome::Err;
    }
    if let Some((dir, file)) = parts.get(1).and_then(|p| LuaEvaluator::fs_split(p)) {
        if app.lua.fs_read(&app.store, dir, file).is_none() && disk::fs_mirror_enabled() {
            if let Some(bytes) = disk::read_program(Path::new(disk::DATA_MOUNT), dir, file) {
                let kind = if file.ends_with(".lua") { "lua" } else { "txt" };
                if let Err(e) = app.lua.fs_write(&app.store, dir, file, kind, &bytes) {
                    println!("{e}");
                    return Outcome::Err;
                }
            }
        }
    }
    match app.lua.run_file(&app.store, &spec) {
        Ok(s) if s.starts_with("blad:") => {
            println!("{s}");
            Outcome::Err
        }
        Ok(s) => {
            if !s.is_empty() {
                println!("{s}");
            }
            Outcome::Ok
        }
        Err(e) => {
            println!("{e}");
            Outcome::Err
        }
    }
}

fn disk_sync(app: &App) -> Outcome {
    let guard = app.storage.borrow();
    let Some(st) = guard.as_ref() else {
        println!("sync: brak świata (dysk albo KARMAZYN_WORLD)");
        return Outcome::Err;
    };
    let snap = app.store.export_snapshot();
    match st.compact(&app.store) {
        Ok(r) => {
            app.synced.set(content_hash(&snap));
            let bytes = std::fs::metadata(&st.world).map(|m| m.len()).unwrap_or(0);
            println!("sync {} dokumenty={} bytes={bytes}", st.world.display(), r.docs);
            Outcome::Ok
        }
        Err(e) => {
            println!("sync err: {e}");
            Outcome::Err
        }
    }
}

fn disk_status(app: &App, parts: &[&str]) -> Outcome {
    if parts.get(1).is_some_and(|p| p.eq_ignore_ascii_case("format")) {
        return disk_format(app);
    }
    if parts.get(1).is_some_and(|p| p.eq_ignore_ascii_case("fs-clean")) {
        return disk_fs_clean(app);
    }
    let guard = app.storage.borrow();
    let Some(st) = guard.as_ref() else {
        match app.pending_device.borrow().as_deref() {
            Some(d) => println!("disk: {d} niepodłączony (`disk format` założy ext3 z dziennikiem)"),
            None => println!("disk: brak (KARMAZYN_DISK albo KARMAZYN_WORLD)"),
        }
        return Outcome::Err;
    };
    let head = std::fs::read(&st.world).ok();
    let (bytes, kind) = match &head {
        Some(b) if b.starts_with(b"KAFX") => (b.len(), "KAFX (AES-GCM)"),
        Some(b) if b.starts_with(b"KAFD") => (b.len(), "KAFD jawny"),
        Some(b) => (b.len(), "nieznany"),
        None => (0, "brak pliku"),
    };
    println!(
        "disk {} świat={} {kind} bytes={bytes} dziennik={} zapisy={} autosync={}{}",
        st.device.as_deref().unwrap_or("-"),
        st.world.display(),
        st.journal_bytes(),
        st.saves(),
        if app.autosync { "on" } else { "off" },
        if st.writable() { "" } else { " ZAPIS WSTRZYMANY" }
    );
    Outcome::Ok
}

/// `disk fs-clean`: usuwa jawną kopię `/data/fs` ze starszych wersji. Pliki
/// `karmazyn.fs` zostają w Store i w świecie KAFX.
fn disk_fs_clean(app: &App) -> Outcome {
    if app.storage.borrow().is_none() {
        println!("disk fs-clean: brak podłączonego dysku");
        return Outcome::Err;
    }
    if disk::fs_mirror_enabled() {
        println!("disk fs-clean: KARMAZYN_FS_MIRROR włączony — kopia wróciłaby przy następnym zapisie");
        return Outcome::Err;
    }
    match disk::fs_mirror_clean(Path::new(disk::DATA_MOUNT)) {
        Ok(n) => {
            println!(
                "disk fs-clean: usunięto {n} plików z {}/fs; ext4 nie zeruje zwolnionych bloków,                  dawna treść może zostać na surowym dysku do nadpisania",
                disk::DATA_MOUNT
            );
            Outcome::Ok
        }
        Err(e) => {
            println!("disk fs-clean: {e}");
            Outcome::Err
        }
    }
}

/// `odblokuj`: hasło klucza głównego, potem świat z dysku (zastępuje bieżący
/// Store). Dla dysku, którego przy starcie nie udało się odblokować.
fn odblokuj(app: &App) -> Outcome {
    let guard = app.storage.borrow();
    let Some(st) = guard.as_ref() else {
        println!("odblokuj: brak podłączonego dysku");
        return Outcome::Err;
    };
    if st.writable() {
        println!("odblokuj: świat już otwarty");
        return Outcome::Ok;
    }
    match klucz::unlock(false) {
        Ok(note) => {
            println!("odblokuj: {note}");
            if let Some(c) = klucz::seal_client_config() {
                println!("odblokuj: {c}");
            }
        }
        Err(e) => {
            println!("odblokuj: {e}");
            return Outcome::Err;
        }
    }
    let world = st.world.display().to_string();
    match st.load(&app.store) {
        Ok(r) => {
            app.lisp.remount_repl(&app.store);
            app.lua.remount_session(&app.store);
            app.synced.set(content_hash(&app.store.export_snapshot()));
            match r {
                Some(_) => {
                    let s = app.store.stats();
                    println!("odblokuj: świat {world} atoms={} bubbles={}", s.total, s.bubbles);
                }
                None => println!("odblokuj: nowy świat {world}"),
            }
            Outcome::Ok
        }
        Err(e) => {
            println!("odblokuj: {e}");
            Outcome::Err
        }
    }
}

/// `disk format`: tylko dysk, którego nie podłączono (nieznane dane).
/// Czyści go, zakłada ext3 z dziennikiem, montuje i zaczyna nowy świat.
fn disk_format(app: &App) -> Outcome {
    if app.storage.borrow().is_some() {
        println!("disk format: dysk już podłączony — format usunąłby świat");
        return Outcome::Err;
    }
    let Some(dev) = app.pending_device.borrow().clone() else {
        println!("disk format: brak urządzenia do sformatowania");
        return Outcome::Err;
    };
    match disk::attach_device(&dev, true) {
        (Some(st), Ok(mut detail)) => {
            *app.pending_device.borrow_mut() = None;
            attach_world(app, st, &mut detail);
            println!("disk format: {detail}");
            Outcome::Ok
        }
        (_, Err(e)) | (None, Ok(e)) => {
            println!("disk format: {e}");
            Outcome::Err
        }
    }
}

fn boot_line(color: bool, code: &str, name: &str, detail: &str) {
    let tag = match (color, code) {
        (true, "ok") => "[\x1b[1;32m OK \x1b[0m]",
        (false, "ok") => "[ OK ]",
        (true, _) => "[\x1b[1;33mWARN\x1b[0m]",
        (false, _) => "[WARN]",
    };
    if detail.is_empty() {
        println!("  {tag} {name}");
    } else {
        println!("  {tag} {name} — {detail}");
    }
}

fn run_tool(app: &App, name: &str) -> Outcome {
    if name.is_empty() {
        let names = app.lua.all_tool_names(&app.store);
        if names.is_empty() {
            println!("usage: tool <etykieta>  (brak bąbli kodu)");
            return Outcome::Err;
        }
        println!("narzędzia:");
        for n in names {
            println!("  {n}");
        }
        println!("uzycie: tool ls");
        return Outcome::Ok;
    }
    match app.lua.run_tool(&app.store, name) {
        Ok(s) if s.starts_with("blad:") => {
            println!("{s}");
            Outcome::Err
        }
        Ok(s) => {
            if !s.is_empty() {
                println!("{s}");
            }
            Outcome::Ok
        }
        Err(e) => {
            println!("{e}");
            Outcome::Err
        }
    }
}

fn eval_lua(app: &App, src: &str) -> Outcome {
    let s = app.lua.eval_line(&app.store, src);
    if !s.is_empty() {
        println!("{s}");
    }
    Outcome::Ok
}

/// `@etykieta` w poleceniu powłoki → id najnowszego bąbla z tą etykietą.
/// Skrypty nie zależą od tego, ile bąbli założyły sesje (repl, lua, fs).
fn resolve_labels(s: &Store, line: &str) -> Result<String, String> {
    if !line.contains('@') {
        return Ok(line.to_string());
    }
    let mut out = Vec::new();
    for word in line.split_whitespace() {
        match word.strip_prefix('@').filter(|l| !l.is_empty()) {
            Some(label) => {
                let bid = s
                    .bubble_ids()
                    .into_iter()
                    .filter(|b| s.bubble_label(*b).as_deref() == Some(label))
                    .max()
                    .ok_or_else(|| format!("brak bąbla @{label}"))?;
                out.push(bid.to_string());
            }
            None => out.push(word.to_string()),
        }
    }
    Ok(out.join(" "))
}

fn dispatch_cmd(s: &Store, line: &str) -> Outcome {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.is_empty() {
        return Outcome::Ok;
    }
    let cmd = parts[0].to_ascii_lowercase();
    match cmd.as_str() {
        "q" | "quit" | "exit" => return Outcome::Quit,
        "help" | "?" => print_help(),
        "version" | "ver" => {
            println!("karmazyn_shell {VERSION}");
        }
        "stats" => {
            let st = s.stats();
            println!(
                "total={} hot={} warm={} cold={} tomb={} alive={} dead={} reaped={} retained_tomb={} bubbles={}",
                st.total,
                st.hot,
                st.warm,
                st.cold,
                st.tomb,
                st.alive,
                st.dead,
                st.reaped,
                st.retained_tomb,
                st.bubbles
            );
        }
        "save" => {
            let Some(path) = parts.get(1) else {
                println!("usage: save <path>");
                return Outcome::Err;
            };
            match s.save_snapshot_file(path) {
                Ok(()) => println!("saved {path}"),
                Err(e) => {
                    println!("save err: {e}");
                    return Outcome::Err;
                }
            }
        }
        "atom" => {
            if parts.len() < 3 {
                println!("usage: atom <s> <e> [t]");
                return Outcome::Err;
            }
            let t = parts
                .get(3)
                .and_then(|x| x.parse::<f64>().ok())
                .unwrap_or(T_INIT);
            let id = s.atom_new(parts[1], parts[2], t);
            let st = s.get_atom_t(id).map(state_for_t).unwrap_or("?");
            println!(
                "aid={id} state={st} t={:.3}",
                s.get_atom_t(id).unwrap_or(-1.0)
            );
        }
        "upsert" => {
            // upsert <aid> <s> <e> [t] [token]
            if parts.len() < 4 {
                println!("usage: upsert <aid> <s> <e> [t] [token]");
                return Outcome::Err;
            }
            let Ok(aid) = parts[1].parse::<u32>() else {
                println!("bad aid");
                return Outcome::Err;
            };
            let t = parts
                .get(4)
                .and_then(|x| x.parse::<f64>().ok())
                .unwrap_or(T_INIT);
            let tok = parts
                .get(5)
                .and_then(|x| x.parse::<u64>().ok())
                .unwrap_or(0);
            if s.atom_upsert(aid, parts[2], parts[3], t, tok) {
                println!(
                    "upsert aid={aid} t={t:.3} token={tok} state={}",
                    s.get_atom_t(aid).map(state_for_t).unwrap_or("?")
                );
            } else {
                println!("upsert failed");
                return Outcome::Err;
            }
        }
        "info" => {
            let Some(id) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("usage: info <aid>");
                return Outcome::Err;
            };
            match s.atom_se(id) {
                Some((ss, ee)) => {
                    let t = s.get_atom_t(id).unwrap_or(-1.0);
                    let st = s.get_atom_t(id).map(state_for_t).unwrap_or("?");
                    let dead = s.atom_is_dead(id).unwrap_or(false);
                    let tok = s.atom_value_token(id).unwrap_or(0);
                    println!(
                        "aid={id} s={ss} e={ee} t={t:.3} state={st} dead={dead} token={tok}"
                    );
                }
                None => {
                    println!("no atom {id}");
                    return Outcome::Err;
                }
            }
        }
        "heat" => {
            let Some(id) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("usage: heat <aid>");
                return Outcome::Err;
            };
            if s.heat(id) {
                println!(
                    "aid={id} t={:.3} state={}",
                    s.get_atom_t(id).unwrap_or(-1.0),
                    s.get_atom_t(id).map(state_for_t).unwrap_or("?")
                );
            } else {
                println!("no atom {id}");
                return Outcome::Err;
            }
        }
        "bubble" => {
            // bubble [label] [parent_bid]
            let label = parts.get(1).copied().unwrap_or("b");
            let parent = parts.get(2).and_then(|x| x.parse::<u32>().ok());
            if parts.get(2).is_some() && parent.is_none() {
                println!("usage: bubble [label] [parent_bid]");
                return Outcome::Err;
            }
            let bid = s.bubble_new(label, parent);
            match parent {
                Some(p) => println!("bid={bid} parent={p}"),
                None => println!("bid={bid}"),
            }
        }
        "bubbles" | "listb" => {
            let mut ids = s.bubble_ids();
            ids.sort_unstable();
            if ids.is_empty() {
                println!("(no bubbles)");
            } else {
                for bid in ids {
                    let label = s.bubble_label(bid).unwrap_or_else(|| "?".into());
                    let parent = match s.bubble_parent(bid) {
                        Some(Some(p)) => format!("{p}"),
                        Some(None) => "-".into(),
                        None => "?".into(),
                    };
                    let root = if s.is_root(bid) { "root" } else { "" };
                    let nbind = s
                        .bubble_bindings(bid)
                        .map(|b| b.len())
                        .unwrap_or(0);
                    println!(
                        "bid={bid} label={label} parent={parent} binds={nbind} {root}"
                    );
                }
            }
        }
        "roots" => {
            let roots = s.root_ids();
            if roots.is_empty() {
                println!("(no roots)");
            } else {
                for bid in roots {
                    let label = s.bubble_label(bid).unwrap_or_else(|| "?".into());
                    println!("root bid={bid} label={label}");
                }
            }
        }
        "binds" => {
            let Some(bid) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("usage: binds <bid>");
                return Outcome::Err;
            };
            match s.bubble_bindings(bid) {
                None => {
                    println!("no bubble {bid}");
                    return Outcome::Err;
                }
                Some(v) if v.is_empty() => println!("(no bindings)"),
                Some(v) => {
                    for (name, aid) in v {
                        println!("{name} → {aid}");
                    }
                }
            }
        }
        "root" => {
            let Some(bid) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("usage: root <bid>");
                return Outcome::Err;
            };
            s.set_root(bid);
            println!("root={bid}");
        }
        "unroot" => {
            let Some(bid) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("usage: unroot <bid>");
                return Outcome::Err;
            };
            s.unset_root(bid);
            println!("unset_root={bid}");
        }
        "bind" => {
            if parts.len() < 4 {
                println!("usage: bind <bid> <name> <aid>");
                return Outcome::Err;
            }
            let Ok(bid) = parts[1].parse::<u32>() else {
                println!("bad bid");
                return Outcome::Err;
            };
            let Ok(aid) = parts[3].parse::<u32>() else {
                println!("bad aid");
                return Outcome::Err;
            };
            match s.bind(bid, parts[2], aid) {
                Ok(()) => println!("bound {} → {aid} in bubble {bid}", parts[2]),
                Err(e) => {
                    println!("bind err: {e}");
                    return Outcome::Err;
                }
            }
        }
        "lookup" => {
            if parts.len() < 3 {
                println!("usage: lookup <bid> <name>");
                return Outcome::Err;
            }
            let Ok(bid) = parts[1].parse::<u32>() else {
                println!("bad bid");
                return Outcome::Err;
            };
            match s.lookup(bid, parts[2]) {
                Some(aid) => println!("aid={aid}"),
                None => println!("(none)"),
            }
        }
        "unbind" => {
            if parts.len() < 3 {
                println!("usage: unbind <bid> <name>");
                return Outcome::Err;
            }
            let Ok(bid) = parts[1].parse::<u32>() else {
                println!("bad bid");
                return Outcome::Err;
            };
            match s.unbind(bid, parts[2]) {
                Some(aid) => println!("unbound {} → was aid={aid}", parts[2]),
                None => {
                    println!("(none)");
                    return Outcome::Err;
                }
            }
        }
        "has" => {
            let Some(id) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("usage: has <aid>");
                return Outcome::Err;
            };
            println!("{}", s.has_atom(id));
        }
        "t" => {
            let Some(id) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("usage: t <aid>");
                return Outcome::Err;
            };
            match s.get_atom_t(id) {
                Some(t) => println!("t={t:.6} state={}", state_for_t(t)),
                None => {
                    println!("no atom {id}");
                    return Outcome::Err;
                }
            }
        }
        "set_t" | "sett" => {
            if parts.len() < 3 {
                println!("usage: set_t <aid> <t>");
                return Outcome::Err;
            }
            let Some(id) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("bad aid");
                return Outcome::Err;
            };
            let Some(t) = parts.get(2).and_then(|x| x.parse::<f64>().ok()) else {
                println!("bad t");
                return Outcome::Err;
            };
            if s.atom_set_t(id, t) {
                println!(
                    "aid={id} t={t:.3} state={}",
                    state_for_t(t)
                );
            } else {
                println!("no atom {id}");
                return Outcome::Err;
            }
        }
        "dead" | "is_dead" => {
            let Some(id) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("usage: dead <aid>");
                return Outcome::Err;
            };
            match s.atom_is_dead(id) {
                Some(d) => println!("{}", d),
                None => {
                    println!("no atom {id}");
                    return Outcome::Err;
                }
            }
        }
        "del" | "delete" | "rm" => {
            let Some(id) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("usage: del <aid>");
                return Outcome::Err;
            };
            if s.delete_atom(id) {
                println!("deleted {id}");
            } else {
                println!("no atom {id}");
                return Outcome::Err;
            }
        }
        "val" | "value" | "getval" => {
            let Some(id) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("usage: val <aid>");
                return Outcome::Err;
            };
            match s.atom_value_token(id) {
                Some(v) => println!("token={v}"),
                None => {
                    println!("no atom {id}");
                    return Outcome::Err;
                }
            }
        }
        "setval" | "set_value" => {
            if parts.len() < 3 {
                println!("usage: setval <aid> <u64>");
                return Outcome::Err;
            }
            let Some(id) = parts.get(1).and_then(|x| x.parse::<u32>().ok()) else {
                println!("bad aid");
                return Outcome::Err;
            };
            let Some(tok) = parts.get(2).and_then(|x| x.parse::<u64>().ok()) else {
                println!("bad token");
                return Outcome::Err;
            };
            if s.atom_set_value_token(id, tok) {
                println!("aid={id} token={tok}");
            } else {
                println!("no atom {id}");
                return Outcome::Err;
            }
        }
        "list" | "atoms" | "ls" => {
            let mut ids = s.atom_ids();
            ids.sort_unstable();
            if ids.is_empty() {
                println!("(no atoms)");
            } else {
                for id in ids {
                    let t = s.get_atom_t(id).unwrap_or(-1.0);
                    let st = s.get_atom_t(id).map(state_for_t).unwrap_or("?");
                    let dead = s.atom_is_dead(id).unwrap_or(false);
                    let se = s
                        .atom_se(id)
                        .map(|(a, b)| format!("{a}/{b}"))
                        .unwrap_or_else(|| "?".into());
                    println!("aid={id} {se} t={t:.3} state={st} dead={dead}");
                }
            }
        }
        "echo" => {
            if parts.len() > 1 {
                println!("{}", parts[1..].join(" "));
            }
        }
        "assert" => {
            // batch-friendly checks (exit Err if false)
            //   assert has <aid>
            //   assert nohas <aid>
            //   assert lookup <bid> <name> <aid>
            //   assert dead <aid>
            //   assert nodead <aid>
            //   assert t <aid> <op> <f64>   op: eq|gt|lt|ge|le
            //   assert val <aid> <u64>
            //   assert stats <field> <op> <n>  field: total|alive|dead|bubbles|reaped|…
            //   assert root <bid>
            //   assert noroot <bid>
            if parts.len() < 2 {
                println!(
                    "usage: assert has|nohas|dead|nodead|lookup|t|val|stats|root|noroot …"
                );
                return Outcome::Err;
            }
            let sub = parts[1].to_ascii_lowercase();
            let ok = match sub.as_str() {
                "has" => {
                    let Some(id) = parts.get(2).and_then(|x| x.parse::<u32>().ok()) else {
                        println!("usage: assert has <aid>");
                        return Outcome::Err;
                    };
                    s.has_atom(id)
                }
                "nohas" | "nothas" | "!has" => {
                    let Some(id) = parts.get(2).and_then(|x| x.parse::<u32>().ok()) else {
                        println!("usage: assert nohas <aid>");
                        return Outcome::Err;
                    };
                    !s.has_atom(id)
                }
                "dead" => {
                    let Some(id) = parts.get(2).and_then(|x| x.parse::<u32>().ok()) else {
                        println!("usage: assert dead <aid>");
                        return Outcome::Err;
                    };
                    s.atom_is_dead(id) == Some(true)
                }
                "nodead" | "alive" => {
                    let Some(id) = parts.get(2).and_then(|x| x.parse::<u32>().ok()) else {
                        println!("usage: assert nodead <aid>");
                        return Outcome::Err;
                    };
                    s.atom_is_dead(id) == Some(false)
                }
                "lookup" => {
                    if parts.len() < 5 {
                        println!("usage: assert lookup <bid> <name> <aid>");
                        return Outcome::Err;
                    }
                    let Ok(bid) = parts[2].parse::<u32>() else {
                        println!("bad bid");
                        return Outcome::Err;
                    };
                    let Ok(want) = parts[4].parse::<u32>() else {
                        println!("bad aid");
                        return Outcome::Err;
                    };
                    s.lookup(bid, parts[3]) == Some(want)
                }
                "t" => {
                    if parts.len() < 5 {
                        println!("usage: assert t <aid> eq|gt|lt|ge|le <f64>");
                        return Outcome::Err;
                    }
                    let Some(id) = parts.get(2).and_then(|x| x.parse::<u32>().ok()) else {
                        println!("bad aid");
                        return Outcome::Err;
                    };
                    let op = parts[3].to_ascii_lowercase();
                    let Some(rhs) = parts.get(4).and_then(|x| x.parse::<f64>().ok()) else {
                        println!("bad f64");
                        return Outcome::Err;
                    };
                    match s.get_atom_t(id) {
                        None => false,
                        Some(t) => match op.as_str() {
                            "eq" | "==" => (t - rhs).abs() < 1e-9,
                            "gt" | ">" => t > rhs,
                            "lt" | "<" => t < rhs,
                            "ge" | ">=" => t >= rhs,
                            "le" | "<=" => t <= rhs,
                            _ => {
                                println!("assert t: bad op (eq|gt|lt|ge|le)");
                                return Outcome::Err;
                            }
                        },
                    }
                }
                "val" | "token" => {
                    if parts.len() < 4 {
                        println!("usage: assert val <aid> <u64>");
                        return Outcome::Err;
                    }
                    let Some(id) = parts.get(2).and_then(|x| x.parse::<u32>().ok()) else {
                        println!("bad aid");
                        return Outcome::Err;
                    };
                    let Some(want) = parts.get(3).and_then(|x| x.parse::<u64>().ok()) else {
                        println!("bad token");
                        return Outcome::Err;
                    };
                    s.atom_value_token(id) == Some(want)
                }
                "stats" => {
                    if parts.len() < 5 {
                        println!(
                            "usage: assert stats <field> eq|gt|lt|ge|le <n>"
                        );
                        return Outcome::Err;
                    }
                    let field = parts[2].to_ascii_lowercase();
                    let op = parts[3].to_ascii_lowercase();
                    let Some(rhs) = parts.get(4).and_then(|x| x.parse::<u64>().ok()) else {
                        println!("bad n");
                        return Outcome::Err;
                    };
                    let st = s.stats();
                    let lhs: u64 = match field.as_str() {
                        "total" => st.total as u64,
                        "hot" => st.hot as u64,
                        "warm" => st.warm as u64,
                        "cold" => st.cold as u64,
                        "tomb" => st.tomb as u64,
                        "alive" => st.alive as u64,
                        "dead" => st.dead as u64,
                        "reaped" => st.reaped,
                        "retained_tomb" | "retained" => st.retained_tomb as u64,
                        "bubbles" => st.bubbles as u64,
                        _ => {
                            println!(
                                "assert stats: field total|hot|warm|cold|tomb|alive|dead|reaped|retained|bubbles"
                            );
                            return Outcome::Err;
                        }
                    };
                    match op.as_str() {
                        "eq" | "==" => lhs == rhs,
                        "gt" | ">" => lhs > rhs,
                        "lt" | "<" => lhs < rhs,
                        "ge" | ">=" => lhs >= rhs,
                        "le" | "<=" => lhs <= rhs,
                        _ => {
                            println!("assert stats: bad op");
                            return Outcome::Err;
                        }
                    }
                }
                "root" => {
                    let Some(bid) = parts.get(2).and_then(|x| x.parse::<u32>().ok()) else {
                        println!("usage: assert root <bid>");
                        return Outcome::Err;
                    };
                    s.is_root(bid)
                }
                "noroot" => {
                    let Some(bid) = parts.get(2).and_then(|x| x.parse::<u32>().ok()) else {
                        println!("usage: assert noroot <bid>");
                        return Outcome::Err;
                    };
                    !s.is_root(bid)
                }
                other => {
                    println!("assert: unknown check `{other}`");
                    return Outcome::Err;
                }
            };
            if ok {
                println!("assert ok");
            } else {
                println!("assert FAILED: {}", parts[1..].join(" "));
                return Outcome::Err;
            }
        }
        other => {
            println!("unknown command: {other} (help)");
            return Outcome::Err;
        }
    }
    Outcome::Ok
}

fn print_help() {
    println!(
        "commands:
  version                       shell version
  stats                         store counters
  list | atoms                  list atoms (s/e, T, state)
  bubbles | listb               list bubbles
  roots                         list root bubble ids
  binds <bid>                   list bindings in bubble
  info <aid>                    atom s/e/t/token
  atom <s> <e> [t]              create atom (default t=T_INIT)
  upsert <aid> <s> <e> [t] [tok]  create/update fixed id
  heat <aid>                    +HEAT_READ (same as touch / read)
  set_t <aid> <t>               absolute T (no heat counters)
  tick [n]                      n store ticks and the same lua epoch
  settle <n>                    n ticks and the same lua epoch
  bubble [label] [parent]       new bubble (optional parent)
  @label                        w każdym poleceniu: id najnowszego bąbla z etykietą
  root <bid> / unroot <bid>     root set
  bind <bid> <name> <aid>       bind name → atom
  unbind <bid> <name>           remove binding
  lookup <bid> <name>           resolve (also +HEAT_READ if thermal)
  has <aid> / t <aid> / dead <aid>
  del <aid>                     delete atom
  val <aid>                     read value token
  setval <aid> <u64>            write token (+HEAT_WRITE if thermal)
  assert has|nohas|dead|nodead|lookup|t|val|stats|root|noroot …
  echo <text>
  save <path> / load <path>     KSUB_SNAP v1. load remounts lisp and lua
  sync                          pełna migawka świata KAFD (KAFX, z T): /data/cynober/worlds/*.kafd
                                i pusty dziennik *.kafs; autosync dopisuje do dziennika tylko zmiany
                                po każdym poleceniu sam, gdy zmieniła się treść
                                (KARMAZYN_AUTOSYNC=0 wyłącza)
  edit <etykieta>               edytor źródła bąbla (^S zapis, ^Q wyjście, ^K linia, ^L odśwież)
  edit <katalog>/<plik>         plik w wirtualnym fs (Store). .lua jest programem.
                                wraca ze światem (KAFX); jawna kopia w /data/fs tylko
                                z KARMAZYN_FS_MIRROR=1
  run <katalog>/<plik> [arg...] uruchamia program lua z tego pliku w tym samym Store
  disk / disk format            stan świata / ext3 z dziennikiem na dysku z nieznanymi danymi
  disk fs-clean                 usuwa jawne kopie /data/fs ze starszych wersji
  odblokuj                      hasło klucza głównego płyty (master.key pod Argon2id),
                                gdy przy starcie świat został zamknięty
  ochrona                       tryb ochrony (KARMAZYN_SECURITY) i osłabienia z linii jądra
  net / net status              interfejsy: stan, łącze, adres, brama, mac, mtu
  net down [iface]              wyłącza interfejs (domyślnie KARMAZYN_NET_IF / eth0)
  net up [iface]                znowu adres z KARMAZYN_IP/KARMAZYN_GW (lo: 127.0.0.1/8);
                                z KARMAZYN_NET=dhcp — dzierżawa DHCP
  net dhcp [iface]              adres, maska, brama z DHCP; dzierżawa = atom dhcp w bąblu net;
                                servitor dhcp odnawia ją po T1 (karmazyn.net.odnow)
  net dhcp pokaż                dzierżawa zapisana w świecie
  radio [lista]                 stacje (atomy w korzeniu radio)
  radio dodaj <nazwa> <url>     stacja http://… (https: jeszcze nie)
  radio usun <nr|nazwa>         odpina stację
  radio graj <nr|nazwa|url>     strumień MP3 (HTTP/ICY) gra w tle; radio stop · radio stan (tytuł ICY)
  radio szukaj <tekst>          katalog Radio-Browser (MP3 po http): wyniki w1… — radio graj w1,
                                radio dodaj <nazwa> w1; radio wyniki; radio katalog [host[:port]|-]
  radio domyslne                stacje domyślne z Karmin_DB (wspólne dla płyt) jako w1…
  radio udostepnij <nr|nazwa>   stacja do listy domyślnej w Karmin_DB; radio baza [świat|-]
  radio wznow                   gra ostatni zamiar (atom graj); po zerwaniu wznawia servitor radio
  radio glosnosc [0-100|+N|-N]  głośność (atom w radio:ustawienia; grające radio czyta go co 20 ms); m3u/pls
                                rozwija radio graj samo
  net dns [nazwa]               serwery DNS i pamięć / adres IPv4 nazwy (własny resolver PID 1)
  net dns serwer <adres[:port]> serwer w świecie (atom resolver w net); `-` usuwa;
                                bez niego KARMAZYN_DNS, potem dns= z dzierżawy DHCP
  db connect <host> [port]      tunel Cynober-Secure-1.3 (HSS/ECDH + podpis węzła + HSL)
                                PSK, profil HSS, server_pk: /data/cynober/client.json
                                (po odblokowaniu klucza pieczętowany do client.kafx)
                                nieznany serwer: pytanie o odcisk (bez terminala odmowa)
  db <zapytanie>                KarminQL przez tunel (np. db ZDROWIE); db info / db close
  db kim / db znane             odcisk tego węzła i serwera / przypięte węzły
  db zapomnij <host:port|id>    usuwa pin (np. po reinstalacji serwera)
  (define x 10) / lisp <expr>   mini-Lisp guest (atoms = vars)
  lua <chunk>                   Lua guest (mlua). return karmazyn._VERSION
                                limit instrukcji na chunk: KARMAZYN_LUA_BUDGET (0 = brak)
                                limit sterty gościa: KARMAZYN_LUA_MEM_MB (domyślnie 64, 0 = brak)
  tool <etykieta> [args] | :tool  bąbel kodu po etykiecie. samo tool wypisuje etykiety
  servitor                      servitory w zasięgu: stan i T atomu src ich bąbla kodu
  servitor up|down <etykieta>   wiąże / odpina bąbel kodu z bąblem servitory; krok w każdej
                                epoce, gdy src jest HOT/WARM. chunk zwraca true = pracował
                                (grzeje), nic = bezczynny (stygnie, zasypia), false = koniec;
                                błąd nie grzeje. karmazyn.code.wake(etykieta) budzi
  dzwiek                        urządzenie odtwarzania (/dev/snd/pcmC*D*p) i stan dźwięku
  dzwiek sinus <Hz> <ms>        ton w tle na wyjściu nośnika (do 600000 ms); atom = 1 s PCM
                                w bąblu dzwiek:sinus; zagrany stygnie w epokach, nie idzie
                                do świata na dysku
  dzwiek stop                   przerywa dźwięk
  epoki                         same co KARMAZYN_TICK_MS (PID 1 domyślnie 2000 ms, 0 = tylko
                                tick); tick / settle dokładają epoki ręcznie
  kcc <etykieta> [--safe] [--c] własny kompilator K0 → C99 (minister kcc): źródło z bąbla
                                kodu, #include \"lib.k0\" = bąbel lib.k0, wynik w atomie c bąbla;
                                --c wypisuje C. Wynik C nie jest programem płyty; program lua
                                zapisuje się jako plik i wstaje przez run
  dziennik [n]                  wpisy startu, poleceń i servitorów (atomy w bąblu dziennik)
  czas                          stempel w świecie (bąbel czas) + SNTP z KARMAZYN_NTP
  help | quit

batch: non-zero exit if a command fails (assert/save/bind/…)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guarded_keeps_shell_alive_after_panic() {
        assert!(guarded("ok", Outcome::Err, || Outcome::Ok) == Outcome::Ok);
        let out = guarded("boom", Outcome::Err, || -> Outcome { panic!("test") });
        assert!(out == Outcome::Err);
    }

    #[test]
    fn label_refs_resolve_to_newest_bubble() {
        let s = Store::new(true);
        let first = s.bubble_new("r", None);
        let other = s.bubble_new("x", None);
        assert_eq!(resolve_labels(&s, "bind @r v 0").unwrap(), format!("bind {first} v 0"));
        let newer = s.bubble_new("r", Some(other));
        assert_eq!(
            resolve_labels(&s, "bubble c @x  @r").unwrap(),
            format!("bubble c {other} {newer}")
        );
        assert_eq!(resolve_labels(&s, "echo a@b @").unwrap(), "echo a@b @");
        assert!(resolve_labels(&s, "root @brak").unwrap_err().contains("@brak"));
    }

    #[test]
    fn content_hash_ignores_heat_not_content() {
        let s = Store::new(true);
        let a = s.atom_new("x", "y", 50.0);
        let b = s.bubble_new("dir", None);
        s.set_root(b);
        s.bind(b, "x", a).unwrap();
        let h0 = content_hash(&s.export_snapshot());

        s.heat(a);
        s.settle(3);
        assert!(s.has_atom(a));
        assert_eq!(content_hash(&s.export_snapshot()), h0);

        s.atom_set_value_token(a, 7);
        let h1 = content_hash(&s.export_snapshot());
        assert_ne!(h1, h0);
        s.atom_set_guest(a, 7, Some(b"kod".to_vec()));
        assert_ne!(content_hash(&s.export_snapshot()), h1);
        s.unbind(b, "x");
        assert_ne!(content_hash(&s.export_snapshot()), h1);
    }
}
