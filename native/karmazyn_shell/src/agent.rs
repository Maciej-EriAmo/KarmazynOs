//! Interfejs do agenta Karmin_Ae przez Karmin_DB (Cynober).
//!
//! agent pytaj <tekst>   — wyślij zapytanie do Karmin_Ae; zapisuje id w Store
//! agent czytaj          — odczytaj odpowiedź z Karmin_DB (jeśli gotowa)
//! agent status          — pokaż stan ze Store (bez połączenia z DB)
//! agent czyść           — usuń swoją wiadomość z Karmin_DB po przeczytaniu
//!
//! Szyna wiadomości: bąbel "km_<id>" w Karmin_DB z polami:
//!   typ       = "karmazyn_zapytanie"
//!   tekst     = <treść pytania>
//!   status    = "oczekuje" → "przetwarza" → "gotowe" / "błąd"
//!   odpowiedź = <tekst odpowiedzi>  (pojawia się, gdy gotowe)
//!   czas      = <unix timestamp>
//!
//! Lokalny Store: bąbel `agent`, powiązania:
//!   id        → ostatnie wysłane id (E=`agent_id`)
//!   pytanie   → treść pytania (E=`agent_q`)
//!   odpowiedź → odebrana odpowiedź (E=`agent_a`)
//!   stan      → "oczekuje"/"gotowe"/"błąd" (E=`agent_stan`)

use crate::Outcome;
use karmazyn_substrate::{BubbleId, Store, T_INIT};
use std::cell::RefCell;
use std::time::{SystemTime, UNIX_EPOCH};

pub const LABEL: &str = "agent";
const E_ID: &str = "agent_id";
const E_Q: &str = "agent_q";
const E_A: &str = "agent_a";
const E_STAN: &str = "agent_stan";

// ── Store ────────────────────────────────────────────────────────────────────

fn bubble(store: &Store) -> Option<BubbleId> {
    store
        .bubble_ids()
        .into_iter()
        .filter(|b| store.bubble_label(*b).as_deref() == Some(LABEL))
        .max()
}

fn ensure_bubble(store: &Store) -> BubbleId {
    bubble(store).unwrap_or_else(|| {
        let b = store.bubble_new(LABEL, None);
        store.set_root(b);
        b
    })
}

fn read_binding(store: &Store, bid: BubbleId, name: &str) -> Option<String> {
    let bindings = store.bubble_bindings(bid)?;
    let aid = bindings.into_iter().find(|(n, _)| n == name)?.1;
    let payload = store.atom_payload(aid)?;
    String::from_utf8(payload).ok()
}

fn write_binding(store: &Store, bid: BubbleId, name: &str, e: &str, text: &str) {
    store.unbind(bid, name);
    let aid = store.atom_new(LABEL, e, T_INIT);
    store.atom_set_guest(aid, 0, Some(text.as_bytes().to_vec()));
    let _ = store.bind(bid, name, aid);
}

// ── KarminQL ─────────────────────────────────────────────────────────────────

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\n', '\r'], " ")
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Prosty unikalny identyfikator wiadomości (hex timestamp w ns + rand bajt).
fn new_msg_id() -> String {
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut r = [0u8; 2];
    let _ = getrandom::getrandom(&mut r);
    format!("{ns:016x}{:04x}", u16::from_ne_bytes(r))
}

fn db_query(
    db: &RefCell<Option<karmazyn_cynober::Client>>,
    kql: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let res = db
        .borrow_mut()
        .as_mut()
        .ok_or("agent: brak połączenia z Karmin_DB (`db connect`)")?
        .query(kql)
        .map_err(|e| format!("agent: db: {e}"))?;
    if let Some(err) = res.get("error") {
        return Err(format!("agent: KQL error: {err}"));
    }
    Ok(res
        .get("results")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default())
}

fn db_exec(db: &RefCell<Option<karmazyn_cynober::Client>>, kql: &str) -> Result<(), String> {
    db_query(db, kql)?;
    Ok(())
}

// ── polecenia ─────────────────────────────────────────────────────────────────

pub fn agent_cmd(
    store: &Store,
    db: &RefCell<Option<karmazyn_cynober::Client>>,
    parts: &[&str],
) -> Outcome {
    let sub = parts.get(1).copied().unwrap_or("");
    match sub {
        "pytaj" => cmd_pytaj(store, db, parts),
        "czytaj" => cmd_czytaj(store, db),
        "status" => cmd_status(store),
        "czyść" | "czysć" | "czysc" => cmd_czysć(store, db),
        "" | "pomoc" | "help" => {
            println!("agent pytaj <tekst>   — wyślij zapytanie do Karmin_Ae");
            println!("agent czytaj          — odczytaj odpowiedź");
            println!("agent status          — pokaż stan ze Store");
            println!("agent czyść           — usuń wiadomość z Karmin_DB");
            Outcome::Ok
        }
        _ => {
            println!("agent: nieznana komenda `{sub}` (pomoc: agent)");
            Outcome::Err
        }
    }
}

fn cmd_pytaj(
    store: &Store,
    db: &RefCell<Option<karmazyn_cynober::Client>>,
    parts: &[&str],
) -> Outcome {
    let tekst = parts[2..].join(" ");
    if tekst.is_empty() {
        println!("usage: agent pytaj <tekst pytania>");
        return Outcome::Err;
    }
    let msg_id = new_msg_id();
    let bname = format!("km_{msg_id}");
    let czas = now_unix();
    let kql = format!(
        "UTRWAL \"{bn}\"\n\
         WSTRZYKNIJ \"typ\" = \"karmazyn_zapytanie\" DO \"{bn}\"\n\
         WSTRZYKNIJ \"tekst\" = \"{t}\" DO \"{bn}\"\n\
         WSTRZYKNIJ \"status\" = \"oczekuje\" DO \"{bn}\"\n\
         WSTRZYKNIJ \"czas\" = \"{czas}\" DO \"{bn}\"",
        bn = esc(&bname),
        t = esc(&tekst),
        czas = czas
    );
    if let Err(e) = db_exec(db, &kql) {
        println!("{e}");
        return Outcome::Err;
    }
    let bid = ensure_bubble(store);
    write_binding(store, bid, "id", E_ID, &msg_id);
    write_binding(store, bid, "pytanie", E_Q, &tekst);
    write_binding(store, bid, "stan", E_STAN, "oczekuje");
    store.unbind(bid, "odpowiedź");
    println!("agent: wysłano [{msg_id}] — czekaj na odpowiedź (`agent czytaj`)");
    Outcome::Ok
}

fn cmd_czytaj(
    store: &Store,
    db: &RefCell<Option<karmazyn_cynober::Client>>,
) -> Outcome {
    let Some(bid) = bubble(store) else {
        println!("agent: brak oczekującego zapytania");
        return Outcome::Ok;
    };
    let Some(msg_id) = read_binding(store, bid, "id") else {
        println!("agent: brak oczekującego zapytania");
        return Outcome::Ok;
    };
    let stan = read_binding(store, bid, "stan").unwrap_or_default();
    if stan == "gotowe" {
        if let Some(odp) = read_binding(store, bid, "odpowiedź") {
            println!("{odp}");
            return Outcome::Ok;
        }
    }
    let bname = format!("km_{msg_id}");
    let kql = format!(
        "WYPISZ \"status\", \"odpowiedź\" Z \"{}\"",
        esc(&bname)
    );
    let rows = match db_query(db, &kql) {
        Ok(r) => r,
        Err(e) => {
            println!("{e}");
            return Outcome::Err;
        }
    };
    let status = rows
        .iter()
        .find_map(|r| r.get("status").and_then(|v| v.as_str()).map(str::to_owned));
    let odpowiedź = rows
        .iter()
        .find_map(|r| r.get("odpowiedź").and_then(|v| v.as_str()).map(str::to_owned));

    match status.as_deref() {
        Some("gotowe") => {
            let odp = odpowiedź.unwrap_or_else(|| "(brak treści odpowiedzi)".into());
            write_binding(store, bid, "odpowiedź", E_A, &odp);
            write_binding(store, bid, "stan", E_STAN, "gotowe");
            println!("{odp}");
            Outcome::Ok
        }
        Some("błąd") | Some("blad") => {
            write_binding(store, bid, "stan", E_STAN, "błąd");
            println!("agent: odpowiedź zwróciła błąd");
            Outcome::Err
        }
        Some(s) => {
            println!("agent: status = {s} — odpowiedź jeszcze nie gotowa");
            Outcome::Ok
        }
        None => {
            println!("agent: bąbel `{bname}` nieznany lub pusty — sprawdź połączenie");
            Outcome::Err
        }
    }
}

fn cmd_status(store: &Store) -> Outcome {
    let Some(bid) = bubble(store) else {
        println!("agent: brak danych w Store");
        return Outcome::Ok;
    };
    let id = read_binding(store, bid, "id").unwrap_or_else(|| "(brak)".into());
    let stan = read_binding(store, bid, "stan").unwrap_or_else(|| "(brak)".into());
    let pytanie = read_binding(store, bid, "pytanie").unwrap_or_else(|| "(brak)".into());
    println!("id    = {id}");
    println!("stan  = {stan}");
    println!("pytanie = {pytanie}");
    if let Some(odp) = read_binding(store, bid, "odpowiedź") {
        println!("odpowiedź = {odp}");
    }
    Outcome::Ok
}

fn cmd_czysć(
    store: &Store,
    db: &RefCell<Option<karmazyn_cynober::Client>>,
) -> Outcome {
    let Some(bid) = bubble(store) else {
        println!("agent: nic do czyszczenia");
        return Outcome::Ok;
    };
    let Some(msg_id) = read_binding(store, bid, "id") else {
        println!("agent: nic do czyszczenia");
        return Outcome::Ok;
    };
    let bname = format!("km_{msg_id}");
    let kql = format!("USUŃ BĄBEL \"{}\"", esc(&bname));
    if let Err(e) = db_exec(db, &kql) {
        println!("{e}");
        return Outcome::Err;
    }
    store.unbind(bid, "id");
    store.unbind(bid, "pytanie");
    store.unbind(bid, "odpowiedź");
    store.unbind(bid, "stan");
    println!("agent: usunięto [{msg_id}]");
    Outcome::Ok
}
