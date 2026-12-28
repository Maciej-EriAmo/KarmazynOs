//! `radio szukaj` — lista stacji z katalogu Radio-Browser, jak w Radiozaurze.
//!
//! Lustra: `/json/servers` z `all.api.radio-browser.info` (tylko nazwy
//! `*.api.radio-browser.info`, najwyżej 4, pamięć sesji 12 h), w razie
//! awarii lista awaryjna. Własne lustro (np. atrapa bramki albo prywatna
//! kopia katalogu) ustawia `radio katalog <host[:port]>` — atom `:katalog`
//! w korzeniu `radio`, trwały ze światem.
//!
//! Wyniki to atomy `s="wynik"` w bąblu-korzeniu `radio:wyniki`, związane
//! jako `w1`, `w2`, …: osiągalne, dopóki są bieżącą odpowiedzią. Nowe
//! wyszukiwanie odpina poprzednie — stygną i znikają same.
//!
//! Katalog jest społecznościowy: nazwy przechodzą przez `bezpieczny`
//! (bez znaków sterujących), adres musi się dać zagrać (`http://`, MP3).

use karmazyn_radio::katalog;
use karmazyn_substrate::{BubbleId, Store, T_INIT};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const WYNIKI: &str = "radio:wyniki";
const ATOM_WYNIK: &str = "wynik";
pub const KATALOG: &str = ":katalog";
const CZEKANIE: Duration = Duration::from_secs(10);
const LUSTRA_TTL: Duration = Duration::from_secs(12 * 3600);
const MAX_NAZWA: usize = 80;
const DOMYSLNY_LIMIT: usize = 20;

static LUSTRA: Mutex<Option<(Vec<String>, Instant)>> = Mutex::new(None);

#[derive(Debug, Clone, PartialEq)]
pub struct Wynik {
    pub nazwa: String,
    pub adres: String,
    pub kraj: String,
    pub kodek: String,
    pub bitrate: u32,
}

impl Wynik {
    fn payload(&self) -> String {
        format!(
            "nazwa={}\nadres={}\nkraj={}\nkodek={}\nbitrate={}\n",
            self.nazwa, self.adres, self.kraj, self.kodek, self.bitrate
        )
    }

    fn z_payload(p: &str) -> Option<Wynik> {
        let pole = |k: &str| p.lines().find_map(|l| l.strip_prefix(k)).map(str::to_string);
        Some(Wynik {
            nazwa: pole("nazwa=")?,
            adres: pole("adres=")?,
            kraj: pole("kraj=").unwrap_or_default(),
            kodek: pole("kodek=").unwrap_or_default(),
            bitrate: pole("bitrate=").and_then(|b| b.parse().ok()).unwrap_or(0),
        })
    }

    pub fn linia(&self, nr: usize) -> String {
        let br = if self.bitrate > 0 { format!(" {} kb/s", self.bitrate) } else { String::new() };
        format!("w{nr}. {} [{} {}{br}]  {}", self.nazwa, self.kraj, self.kodek, self.adres)
    }
}

fn tekst(v: &serde_json::Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

/// Odpowiedź `/json/stations/search` → grywalne wyniki i liczba pominiętych.
pub fn parsuj_wyniki(json: &[u8]) -> Result<(Vec<Wynik>, usize), String> {
    let v: serde_json::Value = serde_json::from_slice(json).map_err(|e| format!("katalog: zły JSON: {e}"))?;
    let lista = v.as_array().ok_or("katalog: oczekiwano listy stacji")?;
    let mut out = Vec::new();
    let mut pominiete = 0;
    for s in lista.iter().take(katalog::MAX_WYNIKOW) {
        // url_resolved bywa pusty — wtedy url (jak w Radiozaurze)
        let mut adres = tekst(s, "url_resolved");
        if adres.trim().is_empty() {
            adres = tekst(s, "url");
        }
        let kodek = karmazyn_radio::icy::bezpieczny(tekst(s, "codec").as_bytes());
        // pusty kodek przepuszczamy (dekoder sam sprawdzi), inny niż MP3 nie
        let zly_kodek = !kodek.is_empty() && !kodek.eq_ignore_ascii_case("MP3");
        let adres = match karmazyn_radio::Adres::parsuj(&adres) {
            Ok(a) if !zly_kodek => a.to_string(),
            _ => {
                pominiete += 1;
                continue;
            }
        };
        let nazwa: String = karmazyn_radio::icy::bezpieczny(tekst(s, "name").as_bytes()).chars().take(MAX_NAZWA).collect();
        let kraj: String = karmazyn_radio::icy::bezpieczny(tekst(s, "countrycode").as_bytes()).chars().take(4).collect();
        out.push(Wynik {
            nazwa: if nazwa.is_empty() { "?".into() } else { nazwa },
            adres,
            kraj: if kraj.is_empty() { "??".into() } else { kraj },
            kodek: if kodek.is_empty() { "MP3".into() } else { kodek.to_ascii_uppercase() },
            bitrate: s.get("bitrate").and_then(|b| b.as_u64()).unwrap_or(0).min(10_000) as u32,
        });
    }
    Ok((out, pominiete))
}

/// Odpowiedź `/json/servers` → nazwy luster (tylko `*.api.radio-browser.info`).
pub fn parsuj_lustra(json: &[u8]) -> Vec<String> {
    let Ok(serde_json::Value::Array(v)) = serde_json::from_slice::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for s in &v {
        let n = tekst(s, "name").to_ascii_lowercase();
        let ok = crate::dns::normalize(&n).is_ok() && n.ends_with(".api.radio-browser.info");
        if ok && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

fn obroc<T>(v: &mut [T]) {
    let mut b = [0u8; 1];
    if !v.is_empty() && getrandom::getrandom(&mut b).is_ok() {
        let k = b[0] as usize % v.len();
        v.rotate_left(k);
    }
}

fn lustra(rozwiaz: &dyn Fn(&str, u16) -> Result<std::net::SocketAddr, String>) -> Vec<String> {
    if let Some((v, kiedy)) = LUSTRA.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if kiedy.elapsed() < LUSTRA_TTL {
            return v.clone();
        }
    }
    let mut v = karmazyn_radio::pobierz(&katalog::adres_luster(), rozwiaz, CZEKANIE, 64 * 1024)
        .map(|j| parsuj_lustra(&j))
        .unwrap_or_default();
    if v.is_empty() {
        v = katalog::LUSTRA_AWARYJNE.iter().map(|s| s.to_string()).collect();
    }
    obroc(&mut v);
    v.truncate(katalog::MAX_LUSTER);
    *LUSTRA.lock().unwrap_or_else(|e| e.into_inner()) = Some((v.clone(), Instant::now()));
    v
}

// ── własne lustro (atom w korzeniu radio) ───────────────────────────────

pub fn wlasne_lustro(store: &Store) -> Option<String> {
    let b = crate::radio::find_root(store)?;
    let aid = store.bubble_bindings(b)?.into_iter().find(|(n, _)| n == KATALOG).map(|(_, a)| a)?;
    let p = String::from_utf8(store.atom_payload(aid)?).ok()?;
    p.lines().find_map(|l| l.strip_prefix("lustro=")).map(str::to_string)
}

/// `radio katalog <host[:port]>` / `-` (z powrotem radio-browser.info).
pub fn ustaw_lustro(store: &Store, lustro: Option<&str>) -> Result<String, String> {
    let b = crate::radio::root(store);
    let Some(l) = lustro else {
        store.unbind(b, KATALOG);
        return Ok(format!("Radio-Browser ({})", katalog::ODKRYWANIE));
    };
    // walidacja tym samym parserem co adresy stacji
    let a = karmazyn_radio::Adres::parsuj(&format!("http://{l}/"))?;
    let l = a.naglowek_host();
    let aid = store.atom_new("katalog", "radio", T_INIT);
    store.atom_set_guest(aid, 0, Some(format!("lustro={l}\n").into_bytes()));
    store.bind(b, KATALOG, aid).map_err(|e| e.to_string())?;
    Ok(l)
}

// ── wyniki (atomy w korzeniu radio:wyniki) ──────────────────────────────

fn wyniki_root(store: &Store) -> BubbleId {
    store
        .bubble_ids()
        .into_iter()
        .filter(|b| store.bubble_label(*b).as_deref() == Some(WYNIKI) && store.is_root(*b))
        .max()
        .unwrap_or_else(|| {
            let b = store.bubble_new(WYNIKI, None);
            store.set_root(b);
            b
        })
}

pub fn zapisz_wyniki(store: &Store, v: &[Wynik]) {
    let b = wyniki_root(store);
    // poprzednia odpowiedź: odpięta, stygnie sama
    for (n, _) in store.bubble_bindings(b).unwrap_or_default() {
        store.unbind(b, &n);
    }
    for (i, w) in v.iter().enumerate() {
        let aid = store.atom_new(ATOM_WYNIK, &w.nazwa, T_INIT);
        store.atom_set_guest(aid, 0, Some(w.payload().into_bytes()));
        let _ = store.bind(b, &format!("w{}", i + 1), aid);
    }
}

/// Bieżące wyniki w kolejności `w1`, `w2`, …
pub fn wyniki(store: &Store) -> Vec<Wynik> {
    let b = wyniki_root(store);
    let mut v: Vec<(usize, Wynik)> = store
        .bubble_bindings(b)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, a)| store.has_atom(*a))
        .filter_map(|(n, a)| {
            let nr = n.strip_prefix('w')?.parse().ok()?;
            let w = Wynik::z_payload(&String::from_utf8(store.atom_payload(a)?).ok()?)?;
            Some((nr, w))
        })
        .collect();
    v.sort_by_key(|(n, _)| *n);
    v.into_iter().map(|(_, w)| w).collect()
}

/// `w3` → wynik nr 3.
pub fn wynik(store: &Store, kto: &str) -> Option<Wynik> {
    let nr: usize = kto.strip_prefix('w')?.parse().ok()?;
    wyniki(store).into_iter().nth(nr.checked_sub(1)?)
}

/// Pyta katalog; zapisuje wyniki jako atomy. Zwraca je i liczbę pominiętych.
pub fn szukaj(store: &Store, tekst: &str) -> Result<(Vec<Wynik>, usize, String), String> {
    if tekst.trim().is_empty() {
        return Err("usage: radio szukaj <nazwa stacji>".into());
    }
    let s = store.clone();
    let rozwiaz = move |host: &str, port: u16| -> Result<std::net::SocketAddr, String> {
        let r = crate::dns::resolve(&s, host)?;
        Ok(std::net::SocketAddr::from((r.addrs[0], port)))
    };
    let lista = match wlasne_lustro(store) {
        Some(l) => vec![l],
        None => lustra(&rozwiaz),
    };
    let mut ostatni = String::from("brak lustra");
    for l in &lista {
        let adres = katalog::adres_szukaj(l, tekst, DOMYSLNY_LIMIT);
        match karmazyn_radio::pobierz(&adres, &rozwiaz, CZEKANIE, katalog::MAX_ODPOWIEDZ).and_then(|j| parsuj_wyniki(&j)) {
            Ok((v, pominiete)) => {
                zapisz_wyniki(store, &v);
                return Ok((v, pominiete, l.clone()));
            }
            Err(e) => ostatni = e,
        }
    }
    // lustra z odkrycia mogły paść — następnym razem odkryj od nowa
    *LUSTRA.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Err(ostatni)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"[
      {"name":"Jazz \u001b[31mFM","url":"https://x/s","url_resolved":"http://jazz.test:8000/s","countrycode":"PL","codec":"MP3","bitrate":128,"stationuuid":"1"},
      {"name":"Tylko https","url":"https://tls.test/s","url_resolved":"","countrycode":"DE","codec":"MP3","bitrate":192},
      {"name":"AAC","url_resolved":"http://aac.test/s","countrycode":"FR","codec":"AAC+","bitrate":64},
      {"name":"","url":"http://bez.nazwy/","url_resolved":"","codec":"","bitrate":"zle"},
      {"name":"plik","url_resolved":"file:///etc/passwd","codec":"MP3"}
    ]"#;

    #[test]
    fn wyniki_z_katalogu() {
        let (v, pominiete) = parsuj_wyniki(JSON.as_bytes()).unwrap();
        assert_eq!(pominiete, 3, "https, AAC, file:");
        assert_eq!(v.len(), 2);
        assert_eq!(
            v[0],
            Wynik { nazwa: "Jazz  [31mFM".into(), adres: "http://jazz.test:8000/s".into(), kraj: "PL".into(), kodek: "MP3".into(), bitrate: 128 }
        );
        assert_eq!((v[1].nazwa.as_str(), v[1].kraj.as_str(), v[1].bitrate), ("?", "??", 0));
        assert_eq!(v[0].linia(1), "w1. Jazz  [31mFM [PL MP3 128 kb/s]  http://jazz.test:8000/s");
        assert!(parsuj_wyniki(b"{}").is_err());
        assert!(parsuj_wyniki(b"nie json").is_err());
    }

    #[test]
    fn lustra_tylko_radio_browser() {
        let j = br#"[{"name":"de1.api.radio-browser.info"},{"name":"DE1.api.radio-browser.info"},
                     {"name":"zly.example.com"},{"name":"x.api.radio-browser.info.zly.pl"},{"ip":"1.2.3.4"}]"#;
        assert_eq!(parsuj_lustra(j), vec!["de1.api.radio-browser.info".to_string()]);
        assert!(parsuj_lustra(b"[").is_empty());
    }

    #[test]
    fn wyniki_to_atomy_biezacej_odpowiedzi() {
        let s = Store::new(true);
        let (v, _) = parsuj_wyniki(JSON.as_bytes()).unwrap();
        zapisz_wyniki(&s, &v);
        assert_eq!(wyniki(&s), v);
        assert_eq!(wynik(&s, "w2").unwrap().adres, "http://bez.nazwy/");
        assert!(wynik(&s, "w0").is_none() && wynik(&s, "w3").is_none() && wynik(&s, "x").is_none());
        // osiągalne: przeżywają epoki
        for _ in 0..200 {
            s.tick();
        }
        assert_eq!(wyniki(&s).len(), 2);
        // nowa odpowiedź odpina starą; stare atomy stygną i znikają
        let stare: Vec<_> = s.bubble_bindings(wyniki_root(&s)).unwrap().into_iter().map(|(_, a)| a).collect();
        zapisz_wyniki(&s, &v[..1]);
        assert_eq!(wyniki(&s).len(), 1);
        for _ in 0..200 {
            s.tick();
        }
        assert!(stare.iter().all(|a| !s.has_atom(*a)));
        // wyniki nie mieszają się ze stacjami
        assert!(crate::radio::stacje(&s).is_empty());
    }

    #[test]
    fn wlasne_lustro_w_swiecie() {
        let s = Store::new(true);
        assert_eq!(wlasne_lustro(&s), None);
        assert_eq!(ustaw_lustro(&s, Some("Radio.Test:8080")).unwrap(), "radio.test:8080");
        assert_eq!(wlasne_lustro(&s).as_deref(), Some("radio.test:8080"));
        assert!(crate::radio::stacje(&s).is_empty(), "lustro to nie stacja");
        assert!(ustaw_lustro(&s, Some("zly host/x")).is_err());
        ustaw_lustro(&s, None).unwrap();
        assert_eq!(wlasne_lustro(&s), None);
    }
}
