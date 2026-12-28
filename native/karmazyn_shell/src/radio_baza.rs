//! Stacje domyślne z Karmin_DB — wspólna lista dla wielu płyt (decyzja
//! użytkownika 2026-12-28, plan Radiozaura §6 pkt 3).
//!
//! W Karmin_DB stacja to bąbel `radio_<nazwa>` z polami `typ = "radio_stacja"`,
//! `nazwa`, `adres`, `kraj`, w świecie `karmin_radio` (ustawienie `baza`
//! w korzeniu `radio:ustawienia`, `radio baza <świat>`). Płyta czyta je
//! tunelem Cynober-Secure-1.3 (`db connect` albo `KARMAZYN_DB`), więc
//! źródło jest uwierzytelnionym węzłem — a dane i tak przechodzą przez
//! parser stacji i `bezpieczny` jak z katalogu.
//!
//! `radio domyslne` wkłada listę do `radio:wyniki` (`w1…`), jak „Stacje
//! domyślne” w Radiozaurze: `radio graj w1`, `radio dodaj <nazwa> w1`.
//! `radio udostepnij <nr|nazwa>` publikuje własną stację (wymaga prawa
//! zapisu w świecie). Sesja `db` zostaje potem w tym świecie, jak po `agent`.

use crate::agent::{esc, unesc};
use crate::radio_katalog::{zapisz_wyniki, Wynik};
use karmazyn_substrate::Store;
use std::cell::RefCell;

const SWIAT: &str = "karmin_radio";
const TYP: &str = "radio_stacja";
const MAX_STACJI: usize = 100;

type Db = RefCell<Option<karmazyn_cynober::Client>>;

pub fn swiat(store: &Store) -> String {
    crate::radio::ustawienie(store, "baza").unwrap_or_else(|| SWIAT.into())
}

/// `radio baza <świat>` / `-` (z powrotem `karmin_radio`).
pub fn ustaw_swiat(store: &Store, s: Option<&str>) -> Result<String, String> {
    match s {
        None => {
            crate::radio::ustaw(store, "baza", None)?;
            Ok(SWIAT.into())
        }
        Some(s) => {
            let ok = !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-');
            if !ok {
                return Err(format!("{s:?}: nazwa świata to litery, cyfry, _ i -"));
            }
            crate::radio::ustaw(store, "baza", Some(s))?;
            Ok(s.into())
        }
    }
}

fn zapytaj(db: &Db, swiat: &str, kql: &str) -> Result<Vec<serde_json::Value>, String> {
    let mut g = db.borrow_mut();
    let c = g.as_mut().ok_or("brak połączenia z Karmin_DB (db connect <host> [port] albo KARMAZYN_DB)")?;
    let mut jedno = |q: &str| -> Result<Vec<serde_json::Value>, String> {
        let v = c.query(q).map_err(|e| format!("db: {e}"))?;
        if let Some(e) = v.get("error") {
            return Err(format!("Karmin_DB: {e}"));
        }
        let wyniki = v.get("results").and_then(|r| r.as_array()).cloned().unwrap_or_default();
        if let Some(e) = wyniki.iter().find(|r| r.get("status").and_then(|s| s.as_str()) == Some("error")) {
            let m = e.get("message").and_then(|m| m.as_str()).unwrap_or("błąd");
            return Err(format!("Karmin_DB: {m}"));
        }
        Ok(wyniki)
    };
    // serwer przyjmuje WYBIERZ ŚWIAT tylko jako osobne zapytanie
    jedno(&format!("WYBIERZ ŚWIAT \"{}\"", esc(swiat)))?;
    jedno(kql)
}

fn tekst(r: &serde_json::Value, k: &str) -> String {
    r.get(k).and_then(|v| v.as_str()).map(unesc).unwrap_or_default()
}

/// Wiersze `WYPISZ "BĄBEL", "nazwa", "adres", "kraj" GDZIE "typ" = …` →
/// grywalne stacje (posortowane po nazwie) i liczba pominiętych.
pub fn parsuj(wyniki: &[serde_json::Value]) -> (Vec<Wynik>, usize) {
    let mut out = Vec::new();
    let mut pominiete = 0;
    let wiersze = wyniki
        .iter()
        .filter_map(|r| r.get("rows").and_then(|w| w.as_array()))
        .flatten()
        .take(MAX_STACJI * 2);
    for w in wiersze {
        let bezpieczny = |s: String| karmazyn_radio::icy::bezpieczny(s.as_bytes());
        let adres = match karmazyn_radio::Adres::parsuj(&tekst(w, "adres")) {
            Ok(a) => a.to_string(),
            Err(_) => {
                pominiete += 1;
                continue;
            }
        };
        let mut nazwa: String = bezpieczny(tekst(w, "nazwa")).chars().take(80).collect();
        if nazwa.is_empty() {
            nazwa = bezpieczny(tekst(w, "BĄBEL").trim_start_matches("radio_").to_string());
        }
        let kraj: String = bezpieczny(tekst(w, "kraj")).chars().take(4).collect();
        out.push(Wynik { nazwa, adres, kraj, kodek: String::new(), bitrate: 0 });
    }
    out.sort_by(|a, b| a.nazwa.to_lowercase().cmp(&b.nazwa.to_lowercase()));
    out.truncate(MAX_STACJI);
    (out, pominiete)
}

/// `radio domyslne`: lista z Karmin_DB do `radio:wyniki`.
pub fn domyslne(store: &Store, db: &Db) -> Result<(Vec<Wynik>, usize, String), String> {
    let s = swiat(store);
    let kql = format!("WYPISZ \"BĄBEL\", \"nazwa\", \"adres\", \"kraj\" GDZIE \"typ\" = \"{TYP}\"");
    let (v, pominiete) = parsuj(&zapytaj(db, &s, &kql)?);
    zapisz_wyniki(store, &v);
    Ok((v, pominiete, s))
}

/// Nazwa bąbla w Karmin_DB dla stacji: `radio_` + litery/cyfry/_.
pub fn babel(nazwa: &str) -> String {
    let slug: String = nazwa
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    format!("radio_{}", slug.trim_matches('_'))
}

/// `radio udostepnij <nr|nazwa>`: stacja z płyty do wspólnej listy.
pub fn udostepnij(store: &Store, db: &Db, kto: &str) -> Result<String, String> {
    let (nazwa, adres) = crate::radio::znajdz(store, kto).ok_or_else(|| format!("{kto}: nie ma takiej stacji"))?;
    let kraj = crate::radio_katalog::wyniki(store)
        .into_iter()
        .find(|w| w.adres == adres)
        .map(|w| w.kraj)
        .unwrap_or_default();
    let b = babel(&nazwa);
    let kql = format!(
        "UTRWAL \"{b}\"\n\
         WSTRZYKNIJ \"typ\" = \"{TYP}\" DO \"{b}\"\n\
         WSTRZYKNIJ \"nazwa\" = \"{n}\" DO \"{b}\"\n\
         WSTRZYKNIJ \"adres\" = \"{a}\" DO \"{b}\"\n\
         WSTRZYKNIJ \"kraj\" = \"{k}\" DO \"{b}\"",
        b = esc(&b),
        n = esc(&nazwa),
        a = esc(&adres),
        k = esc(&kraj)
    );
    let s = swiat(store);
    zapytaj(db, &s, &kql)?;
    Ok(format!("{nazwa} → Karmin_DB {s}/{b}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kształt odpowiedzi serwera DBase (sprawdzony na żywym `cynober_server.py`).
    const ODP: &str = r#"[{"status":"ok","action":"PROJECT_WHERE","columns":["BĄBEL","nazwa","adres","kraj"],
      "rows":[{"BĄBEL":"radio_ns","nazwa":"Nowy \\\"Świat\\\"","adres":"http://stream.rcs.revma.com/ypqt40u0x1zuv","kraj":"PL"},
              {"BĄBEL":"radio_rmf","nazwa":"RMF FM","adres":"http://195.150.20.242:8000/rmf_fm","kraj":null},
              {"BĄBEL":"radio_tls","nazwa":"TLS","adres":"https://x/","kraj":"DE"},
              {"BĄBEL":"radio_zle","nazwa":"Zła\u001b[2J","adres":null},
              {"BĄBEL":"radio_pr24","nazwa":"","adres":"http://stream3.polskieradio.pl:8902/","kraj":"PL"}],
      "count":5}]"#;

    #[test]
    fn stacje_z_karmin_db() {
        let w: Vec<serde_json::Value> = serde_json::from_str(ODP).unwrap();
        let (v, pominiete) = parsuj(&w);
        assert_eq!(pominiete, 2, "https i brak adresu");
        let nazwy: Vec<&str> = v.iter().map(|w| w.nazwa.as_str()).collect();
        assert_eq!(nazwy, vec!["Nowy \"Świat\"", "pr24", "RMF FM"]);
        assert_eq!(v[2].adres, "http://195.150.20.242:8000/rmf_fm");
        assert_eq!(v[0].linia(1), "w1. Nowy \"Świat\" [PL]  http://stream.rcs.revma.com/ypqt40u0x1zuv");
        assert_eq!(v[2].linia(3), "w3. RMF FM  http://195.150.20.242:8000/rmf_fm");
        assert!(parsuj(&[]).0.is_empty());
    }

    #[test]
    fn nazwy_babli_i_swiat() {
        assert_eq!(babel("Nowy Świat"), "radio_nowy_świat");
        assert_eq!(babel("RMF FM!"), "radio_rmf_fm");
        let s = Store::new(true);
        assert_eq!(swiat(&s), "karmin_radio");
        assert_eq!(ustaw_swiat(&s, Some("moje_radio")).unwrap(), "moje_radio");
        assert_eq!(swiat(&s), "moje_radio");
        assert!(ustaw_swiat(&s, Some("zły świat")).is_err());
        ustaw_swiat(&s, None).unwrap();
        assert_eq!(swiat(&s), "karmin_radio");
        assert!(crate::radio::stacje(&s).is_empty());
    }

    #[test]
    fn bez_polaczenia_czytelny_blad() {
        let s = Store::new(true);
        let db: Db = RefCell::new(None);
        assert!(domyslne(&s, &db).unwrap_err().contains("db connect"));
    }
}
