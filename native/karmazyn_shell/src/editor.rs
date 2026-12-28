//! `edit <etykieta>`: pełnoekranowy edytor z kursorem dla źródła bąbla.
//!
//! Logika (bufor, kursor, klawisze, siatka widoku) jest w crate
//! `karmazyn_astra` (AstraEdit, krok A1) i nie dotyka terminala. Tu zostaje
//! skóra konsoli: tryb surowy terminala i pętla odczytu — tylko na Linuksie
//! (płyta, serial albo konsola).
//!
//! Klawisze: strzałki, Home/End, PgUp/PgDn, Backspace, Delete, Enter, Tab
//! (4 spacje), ^S zapis, ^Q wyjście (przy zmianach drugi raz), ^K usuń linię,
//! ^L odśwież cały ekran (np. po komunikatach jądra na serialu).

// Na hoście bez Linuksa pętla terminala jest wyłączona.
#![cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports))]

use karmazyn_astra::{parse_keys, Action, Editor, Jezyk};

/// Wynik zapisu podany przez wywołującego: komunikat do paska albo błąd.
pub type SaveFn<'a> = dyn FnMut(&str) -> Result<String, String> + 'a;

#[cfg(target_os = "linux")]
mod term {
    use std::io::{self, Read, Write};

    /// Terminale do przełączenia: konsola PID 1 (ekran i serial) albo fd 0.
    fn fds() -> Vec<i32> {
        let t = crate::console::ttys();
        if t.is_empty() {
            vec![0]
        } else {
            t.to_vec()
        }
    }

    pub struct Raw {
        saved: Vec<(i32, libc::termios)>,
    }

    impl Raw {
        pub fn enter() -> io::Result<Self> {
            let mut saved = Vec::new();
            for fd in fds() {
                // SAFETY: termios wypełnia tcgetattr; fd to terminal konsoli.
                unsafe {
                    let mut t: libc::termios = std::mem::zeroed();
                    if libc::tcgetattr(fd, &mut t) != 0 {
                        continue;
                    }
                    let old = t;
                    libc::cfmakeraw(&mut t);
                    // cfmakeraw zdejmuje OPOST; bez niego nowa linia nie wraca do kolumny 1
                    t.c_oflag |= libc::OPOST | libc::ONLCR;
                    t.c_cc[libc::VMIN] = 1;
                    t.c_cc[libc::VTIME] = 0;
                    if libc::tcsetattr(fd, libc::TCSANOW, &t) == 0 {
                        saved.push((fd, old));
                    }
                }
            }
            if saved.is_empty() {
                return Err(io::Error::other("brak terminala do trybu surowego"));
            }
            print!("\x1b[?1049h");
            let _ = io::stdout().flush();
            Ok(Raw { saved })
        }
    }

    impl Drop for Raw {
        fn drop(&mut self) {
            print!("\x1b[?1049l");
            let _ = io::stdout().flush();
            for (fd, t) in &self.saved {
                // SAFETY: przywraca ustawienia odczytane w enter().
                unsafe {
                    libc::tcsetattr(*fd, libc::TCSANOW, t);
                }
            }
        }
    }

    /// (wiersze, kolumny): najmniejszy z terminali konsoli, żeby ekran mieścił
    /// się wszędzie. Serial zwykle zwraca 0×0 → LINES/COLUMNS albo 24×80.
    pub fn size() -> (usize, usize) {
        let env = |k: &str, d: usize| {
            std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
        };
        let mut best = (env("LINES", 24), env("COLUMNS", 80));
        let mut fds = crate::console::ttys().to_vec();
        if fds.is_empty() {
            fds.push(1);
        }
        for fd in fds {
            // SAFETY: winsize wypełnia ioctl.
            let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
            let ok = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) } == 0;
            if ok && ws.ws_row > 0 && ws.ws_col > 0 {
                best.0 = best.0.min(ws.ws_row as usize);
                best.1 = best.1.min(ws.ws_col as usize);
            }
        }
        best
    }

    /// Kolejna porcja bajtów. Czyta przez std::io::stdin, więc najpierw
    /// dostaje to, co shell już zbuforował.
    pub fn read_chunk(buf: &mut [u8]) -> io::Result<usize> {
        io::stdin().lock().read(buf)
    }
}

/// Pętla edytora na terminalu. `save` dostaje cały tekst.
#[cfg(target_os = "linux")]
/// `rodzaj`: `lua`, `lisp`, `ksh` albo inny (zwykły tekst) — kolory i komentarze.
pub fn run(title: &str, text: &str, rodzaj: &str, save: &mut SaveFn) -> Result<(), String> {
    use std::io::Write;
    let _raw = term::Raw::enter().map_err(|e| format!("edit: terminal: {e}"))?;
    let (rows, cols) = term::size();
    // rodzaj z Store (`lua`), a gdy nic nie mówi (`txt`) — rozszerzenie z tytułu (`.ksh`)
    let jezyk = match Jezyk::z_rodzaju(rodzaj) {
        Jezyk::Tekst => Jezyk::z_rodzaju(title),
        j => j,
    };
    let mut ed = Editor::z_jezykiem(title, text, rows, cols, jezyk);
    let mut out = std::io::stdout();
    let mut pending = Vec::new();
    let mut buf = [0u8; 256];
    let _ = write!(out, "\x1b[2J{}", ed.render());
    let _ = out.flush();
    loop {
        let n = term::read_chunk(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        for key in parse_keys(&buf[..n], &mut pending) {
            match ed.handle(key) {
                Action::None => {}
                Action::Save => match save(&ed.text()) {
                    Ok(msg) => ed.saved(&msg),
                    Err(e) => ed.set_message(&e),
                },
                Action::Quit => return Ok(()),
            }
        }
        let _ = write!(out, "{}", ed.render());
        let _ = out.flush();
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_title: &str, _text: &str, _rodzaj: &str, _save: &mut SaveFn) -> Result<(), String> {
    Err("edit: edytor z kursorem działa na Linuksie (płyta); tu użyj tool nano".into())
}
