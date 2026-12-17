//! Klucz główny płyty pod hasłem.
//!
//! `master.key` leży na tym samym dysku co światy, więc na płycie jest
//! kopertą KWK1 (Argon2id + AES-GCM, `karmazyn_kafd::cipher`). Klucz żyje
//! tylko w pamięci procesu 1 po odblokowaniu. Przy starcie z dyskiem:
//!
//! - koperta KWK1 → pytanie o hasło (3 próby);
//! - brak klucza (nowy dysk) → nowe hasło dwa razy, nowy klucz pod hasłem;
//! - goły klucz (starsza płyta) → nowe hasło, ten sam klucz pod hasłem.
//!   Stary plik zwalnia bloki ext4 bez zerowania: goły klucz może zostać na
//!   surowym dysku, dopóki go coś nie nadpisze.
//!
//! Bez odblokowania świat zostaje zamknięty, a zapis wstrzymany; `odblokuj`
//! próbuje jeszcze raz. `KARMAZYN_PASSPHRASE` (linia jądra) to tryb testów
//! QEMU: hasło jest wtedy w obrazie płyty i nie chroni niczego.

use karmazyn_kafd::cipher::{self, KdfCost, KeyFile};

const TRIES: usize = 3;
/// Minimum dla hasła wpisanego z klawiatury.
const MIN_LEN: usize = 8;

/// Hasło z linii jądra, zdjęte ze środowiska przez `capture_env_passphrase`.
static ENV_PASSPHRASE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// PID 1 na samym starcie (po `security::apply`, przed wątkami konsoli):
/// czyta `KARMAZYN_PASSPHRASE` (tylko testy) i zdejmuje je ze środowiska,
/// żeby hasło nie leżało tam do końca sesji. `remove_var` przy żywych
/// wątkach byłby wyścigiem w libc, dlatego tu, a nie przy odblokowaniu.
pub fn capture_env_passphrase() {
    let v = std::env::var("KARMAZYN_PASSPHRASE").ok().filter(|v| !v.is_empty());
    std::env::remove_var("KARMAZYN_PASSPHRASE");
    *ENV_PASSPHRASE.lock().unwrap_or_else(|e| e.into_inner()) = v;
}

/// Hasło z linii jądra, raz (pierwsze odblokowanie je zabiera).
fn env_passphrase() -> Option<String> {
    ENV_PASSPHRASE.lock().unwrap_or_else(|e| e.into_inner()).take()
}

fn wipe(s: String) {
    let mut b = s.into_bytes();
    b.fill(0);
    std::hint::black_box(&b);
}

fn ask_new() -> Result<String, String> {
    for _ in 0..TRIES {
        let Some(a) = crate::console::read_secret("nowe hasło klucza: ") else {
            return Err("brak terminala do wpisania hasła".into());
        };
        if a.chars().count() < MIN_LEN {
            println!("za krótkie (min. {MIN_LEN} znaków)");
            wipe(a);
            continue;
        }
        let Some(b) = crate::console::read_secret("powtórz hasło: ") else {
            wipe(a);
            return Err("brak terminala do wpisania hasła".into());
        };
        if a == b {
            wipe(b);
            return Ok(a);
        }
        println!("hasła różne");
        wipe(a);
        wipe(b);
    }
    Err("nie ustawiono hasła".into())
}

/// Po odblokowaniu: jawny `client.json` (PSK, profil HSS) → `client.kafx`
/// kluczem głównym. Opis do linii startowej albo `None`, gdy nie było czego.
pub fn seal_client_config() -> Option<String> {
    let home = cipher::data_home();
    match karmazyn_cynober::seal_client_config(&home) {
        Ok(true) => Some(format!(
            "client.json zapieczętowany ({}); stara jawna treść mogła zostać w wolnych blokach dysku",
            karmazyn_cynober::CLIENT_SEALED
        )),
        Ok(false) => None,
        Err(e) => Some(format!("client.json: {e}")),
    }
}

/// Odblokowanie (albo założenie) klucza pod hasłem. `allow_env`: przy starcie
/// także `KARMAZYN_PASSPHRASE`. Zwraca opis do linii startowej.
pub fn unlock(allow_env: bool) -> Result<String, String> {
    cipher::require_passphrase(true);
    if std::env::var("CYNOBER_MASTER_KEY").is_ok_and(|v| !v.trim().is_empty())
        || std::env::var("KARMAZYN_MASTER_KEY").is_ok_and(|v| !v.trim().is_empty())
    {
        return Ok("klucz ze zmiennej środowiska (bez hasła)".into());
    }
    let from_env = if allow_env { env_passphrase() } else { None };
    let test_note = if from_env.is_some() { ", hasło z KARMAZYN_PASSPHRASE (tylko testy)" } else { "" };
    let state = cipher::key_file_state().map_err(|e| format!("master.key: {e}"))?;
    match state {
        KeyFile::Wrapped(blob) => {
            if let Some(p) = from_env {
                let k = cipher::unwrap_master(&blob, p.as_bytes()).map_err(|e| e.0);
                wipe(p);
                cipher::set_unlocked_master(k?);
                return Ok(format!("klucz odblokowany{test_note}"));
            }
            for left in (0..TRIES).rev() {
                let Some(p) = crate::console::read_secret("hasło klucza: ") else {
                    return Err("klucz pod hasłem, brak terminala — świat zamknięty".into());
                };
                let k = cipher::unwrap_master(&blob, p.as_bytes());
                wipe(p);
                match k {
                    Ok(k) => {
                        cipher::set_unlocked_master(k);
                        return Ok("klucz odblokowany".into());
                    }
                    Err(_) if left > 0 => println!("złe hasło (zostało prób: {left})"),
                    Err(_) => {}
                }
            }
            Err("złe hasło — świat zamknięty, zapis wstrzymany (`odblokuj`)".into())
        }
        KeyFile::Missing => {
            let p = match from_env {
                Some(p) => p,
                None => ask_new()?,
            };
            let master = cipher::new_master().map_err(|e| e.0)?;
            let r = cipher::store_wrapped_master(master, p.as_bytes(), KdfCost::DEFAULT);
            wipe(p);
            let path = r.map_err(|e| e.0)?;
            Ok(format!("nowy klucz pod hasłem {}{test_note}", path.display()))
        }
        KeyFile::Raw => {
            let master = cipher::read_raw_master().map_err(|e| e.0)?;
            println!("master.key leży jawnie obok świata — ustaw hasło (klucz zostaje ten sam)");
            let p = match from_env {
                Some(p) => p,
                None => ask_new()?,
            };
            let r = cipher::store_wrapped_master(master, p.as_bytes(), KdfCost::DEFAULT);
            wipe(p);
            r.map_err(|e| e.0)?;
            Ok(format!(
                "klucz zapakowany hasłem{test_note}; stary goły klucz mógł zostać w wolnych blokach dysku"
            ))
        }
    }
}
