//! Polityka ochrony płyty (`Documents/SECURITY_POLICY.md`).
//!
//! Linię jądra edytuje każdy, kto ma GRUB-a (dostęp fizyczny, obraz płyty),
//! więc zmienne, które osłabiają ochronę, są jedną listą tutaj:
//!
//! - tryb **zwykły** (domyślny): osłabienie działa, ale linia startowa
//!   `[WARN] ochrona` je wymienia;
//! - tryb **ścisły** (`KARMAZYN_SECURITY=strict`): PID 1 zdejmuje je ze
//!   środowiska, zanim cokolwiek je przeczyta — cały kod dalej widzi
//!   ustawienia bezpieczne. Nieznana wartość `KARMAZYN_SECURITY` = ścisły
//!   (odmowa domyślna).
//!
//! Każda nowa zmienna, która osłabia ochronę, trafia do `WEAKENERS` i do
//! tabeli w polityce. Zmienne są czytane dopiero w chwili użycia, więc
//! zdjęcie na starcie wystarcza.

use std::env;
use std::sync::OnceLock;

static APPLIED: OnceLock<(Mode, Vec<&'static str>)> = OnceLock::new();

/// Tryb ochrony z `KARMAZYN_SECURITY`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Strict,
}

/// Jak zmienna osłabia ochronę, gdy jest ustawiona.
#[derive(Clone, Copy)]
enum When {
    /// `1` / `true` / `yes` / `on`
    On,
    /// niepusta
    Set,
    /// dokładnie ta wartość (bez wielkości liter)
    Is(&'static str),
}

/// (zmienna, kiedy osłabia, co osłabia)
const WEAKENERS: &[(&str, When, &str)] = &[
    ("CYNOBER_ALLOW_UNAUTH", When::On, "tunel bez uwierzytelnienia węzła (1.2)"),
    ("CYNOBER_TOFU", When::Is("accept"), "nieznany serwer przyjęty bez pytania"),
    ("CYNOBER_FORCE_CRYPTO", When::Set, "wymuszony tryb krypto tunelu"),
    ("CYNOBER_SERVER_PK", When::Set, "kotwica zaufania serwera z linii jądra"),
    ("KARM_PSK", When::Set, "PSK tunelu w obrazie płyty"),
    ("KARM_QKD_SEED", When::Set, "ziarno QKD w obrazie płyty"),
    ("KARMAZYN_KAFD_PLAIN", When::On, "świat zapisywany jawnie"),
    ("KARMAZYN_KAFD_LEGACY_XOR", When::On, "odczyt starego świata XOR"),
    ("CYNOBER_MASTER_KEY", When::Set, "klucz główny z linii jądra (bez hasła)"),
    ("KARMAZYN_MASTER_KEY", When::Set, "klucz główny z linii jądra (bez hasła)"),
    ("KARMAZYN_PASSPHRASE", When::Set, "hasło klucza w obrazie płyty"),
    ("KARMAZYN_FS_MIRROR", When::On, "jawna kopia plików w /data/fs"),
    ("KARMAZYN_AGENT_NODE", When::Set, "węzeł, którego podpis agenta płyta przyjmuje"),
    ("KARMAZYN_LUA_BUDGET", When::Is("0"), "gość Lua bez limitu instrukcji"),
    ("KARMAZYN_LUA_MEM_MB", When::Is("0"), "gość Lua bez limitu sterty"),
];

pub fn mode_from(value: Option<&str>) -> Mode {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        None => Mode::Normal,
        Some(v) if v.is_empty() || v == "normal" || v == "zwykły" || v == "zwykly" => Mode::Normal,
        // strict, ścisły — i każda nieznana wartość: odmowa domyślna
        Some(_) => Mode::Strict,
    }
}

fn weak(when: When, value: &str) -> bool {
    let v = value.trim().to_lowercase();
    match when {
        When::On => matches!(v.as_str(), "1" | "true" | "yes" | "on"),
        When::Set => !v.is_empty(),
        When::Is(x) => v == x,
    }
}

/// Nazwy osłabiających zmiennych przy danym odczycie środowiska.
pub fn weakening(get: impl Fn(&str) -> Option<String>) -> Vec<&'static str> {
    WEAKENERS
        .iter()
        .filter(|(k, when, _)| get(k).is_some_and(|v| weak(*when, &v)))
        .map(|(k, _, _)| *k)
        .collect()
}

/// Opis osłabienia do dokumentacji i pomocy.
pub fn describe(name: &str) -> Option<&'static str> {
    WEAKENERS.iter().find(|(k, _, _)| *k == name).map(|(_, _, d)| *d)
}

/// Wynik zastosowania polityki na starcie.
pub struct Applied {
    pub mode: Mode,
    /// Zwykły: osłabienia, które działają. Ścisły: zdjęte ze środowiska.
    pub weakened: Vec<&'static str>,
}

impl Applied {
    /// Linia startowa: (ok, opis). `None` = tryb zwykły bez osłabień.
    pub fn boot_line(&self) -> Option<(bool, String)> {
        match (self.mode, self.weakened.is_empty()) {
            (Mode::Normal, true) => None,
            (Mode::Normal, false) => Some((
                false,
                format!("osłabiona przez środowisko (linia jądra): {}", self.weakened.join(", ")),
            )),
            (Mode::Strict, true) => Some((true, "tryb ścisły".into())),
            (Mode::Strict, false) => Some((true, format!("tryb ścisły, odrzucone: {}", self.weakened.join(", ")))),
        }
    }
}

/// PID 1, zanim cokolwiek przeczyta środowisko i zanim powstanie pierwszy
/// wątek: tryb z `KARMAZYN_SECURITY`; w trybie ścisłym zdejmuje osłabienia.
pub fn apply() -> Applied {
    let mode = mode_from(env::var("KARMAZYN_SECURITY").ok().as_deref());
    let weakened = weakening(|k| env::var(k).ok());
    if mode == Mode::Strict {
        for k in &weakened {
            env::remove_var(k);
        }
    }
    let _ = APPLIED.set((mode, weakened.clone()));
    Applied { mode, weakened }
}

/// Polecenie `ochrona`: tryb i osłabienia tej sesji.
pub fn status_lines() -> Vec<String> {
    let Some((mode, weakened)) = APPLIED.get() else {
        return vec!["ochrona: polityka nie została zastosowana".into()];
    };
    status_for(*mode, weakened)
}

fn status_for(mode: Mode, weakened: &[&str]) -> Vec<String> {
    let mut out = vec![match mode {
        Mode::Normal => "ochrona: tryb zwykły (KARMAZYN_SECURITY=strict — ścisły)".to_string(),
        Mode::Strict => "ochrona: tryb ścisły".to_string(),
    }];
    let verb = if mode == Mode::Strict { "odrzucone" } else { "działa" };
    for k in weakened {
        out.push(format!("  {verb}: {k} — {}", describe(k).unwrap_or("?")));
    }
    if weakened.is_empty() {
        out.push("  brak osłabień z linii jądra".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn modes() {
        assert_eq!(mode_from(None), Mode::Normal);
        assert_eq!(mode_from(Some("")), Mode::Normal);
        assert_eq!(mode_from(Some("normal")), Mode::Normal);
        assert_eq!(mode_from(Some("strict")), Mode::Strict);
        assert_eq!(mode_from(Some("ścisły")), Mode::Strict);
        assert_eq!(mode_from(Some("cokolwiek")), Mode::Strict, "nieznane = ścisły");
    }

    #[test]
    fn which_values_weaken() {
        let got = weakening(env_of(&[
            ("CYNOBER_TOFU", "Accept"),
            ("KARMAZYN_FS_MIRROR", "1"),
            ("KARMAZYN_KAFD_PLAIN", "0"),
            ("KARMAZYN_LUA_BUDGET", "0"),
            ("KARMAZYN_LUA_MEM_MB", "64"),
            ("KARM_PSK", "  "),
            ("CYNOBER_SERVER_PK", "ab"),
        ]));
        assert_eq!(got, vec!["CYNOBER_TOFU", "CYNOBER_SERVER_PK", "KARMAZYN_FS_MIRROR", "KARMAZYN_LUA_BUDGET"]);
        assert!(weakening(env_of(&[("CYNOBER_TOFU", "ask"), ("KARMAZYN_LUA_BUDGET", "50000000")])).is_empty());
    }

    #[test]
    fn boot_lines() {
        let a = |mode, w: Vec<&'static str>| Applied { mode, weakened: w }.boot_line();
        assert_eq!(a(Mode::Normal, vec![]), None);
        assert_eq!(
            a(Mode::Normal, vec!["KARMAZYN_FS_MIRROR"]),
            Some((false, "osłabiona przez środowisko (linia jądra): KARMAZYN_FS_MIRROR".into()))
        );
        assert_eq!(a(Mode::Strict, vec![]), Some((true, "tryb ścisły".into())));
        assert_eq!(
            a(Mode::Strict, vec!["KARM_PSK", "KARMAZYN_LUA_BUDGET"]),
            Some((true, "tryb ścisły, odrzucone: KARM_PSK, KARMAZYN_LUA_BUDGET".into()))
        );
    }

    #[test]
    fn status() {
        assert_eq!(
            status_for(Mode::Strict, &["KARMAZYN_FS_MIRROR"]),
            vec!["ochrona: tryb ścisły", "  odrzucone: KARMAZYN_FS_MIRROR — jawna kopia plików w /data/fs"]
        );
        assert_eq!(status_for(Mode::Normal, &[])[1], "  brak osłabień z linii jądra");
    }

    #[test]
    fn every_weakener_is_described() {
        for (k, _, d) in WEAKENERS {
            assert!(!d.is_empty() && describe(k) == Some(*d), "{k}");
        }
    }
}
