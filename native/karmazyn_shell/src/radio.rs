//! `radio` — radio internetowe w konsoli (krok R1 planu Radiozaura).
//!
//! Stacja to atom `s="stacja"`, `e=<nazwa>` w bąblu-korzeniu `radio`
//! (ładunek `adres=http://…`), więc lista żyje ze światem KAFD. Strumień
//! otwiera `karmazyn_radio` (HTTP/1.1, ICY; nazwę hosta rozwiązuje `dns.rs`),
//! dekoduje `karmazyn_dzwiek::zrodlo::Mp3`, a ramki PCM są atomami bąbla
//! `dzwiek:radio` jak przy `dzwiek sinus`: zagrane stygną w epokach PID 1
//! i nie idą na dysk. Tytuł z metadanych ICY trzyma sesja (pamięć PID 1).
//!
//! `radio graj` czeka na połączenie i pierwszą ramkę (do ok. 15 s), potem
//! gra w tle; konsola odpowiada. Lista stacji z katalogu Radio-Browser:
//! `radio szukaj` (`radio_katalog.rs`). Servitor `radio` i skóra Lua — R2.

use karmazyn_substrate::{AtomId, BubbleId, Store, T_INIT};
use std::time::Duration;

const LABEL: &str = "radio";
/// Atom głośności w korzeniu `radio` (ustawienie, nie stacja).
const GLOSNOSC: &str = ":glosnosc";
const GLOSNOSC_DOMYSLNA: u32 = 100;
const ATOM: &str = "stacja";
const MAX_NAZWA: usize = 40;
/// Najdłuższa cisza serwera w trakcie grania.
const CZEKANIE: Duration = Duration::from_secs(15);

/// Grane teraz radio (obok `App::dzwiek`, który trzyma wątek odtwarzacza).
pub struct Sesja {
    pub stacja: String,
    pub info: karmazyn_radio::Info,
    pub tytul: karmazyn_radio::Tytul,
}

pub(crate) fn find_root(store: &Store) -> Option<BubbleId> {
    store
        .bubble_ids()
        .into_iter()
        .filter(|b| store.bubble_label(*b).as_deref() == Some(LABEL) && store.is_root(*b))
        .max()
}

pub(crate) fn root(store: &Store) -> BubbleId {
    find_root(store).unwrap_or_else(|| {
        let b = store.bubble_new(LABEL, None);
        store.set_root(b);
        b
    })
}

/// Stacje (nazwa, adres) posortowane po nazwie; numer = pozycja od 1.
pub fn stacje(store: &Store) -> Vec<(String, String)> {
    let Some(b) = find_root(store) else {
        return Vec::new();
    };
    let mut v: Vec<(String, String)> = store
        .bubble_bindings(b)
        .unwrap_or_default()
        .into_iter()
        // `:katalog` i inne ustawienia korzenia to nie stacje
        .filter(|(n, a)| !n.starts_with(':') && store.has_atom(*a))
        .filter_map(|(n, a)| {
            let p = String::from_utf8(store.atom_payload(a)?).ok()?;
            let adres = p.lines().find_map(|l| l.strip_prefix("adres="))?.to_string();
            Some((n, adres))
        })
        .collect();
    v.sort();
    v
}

fn sprawdz_nazwe(n: &str) -> Result<(), String> {
    let ok = !n.is_empty()
        && n.chars().count() <= MAX_NAZWA
        && n.chars().all(|c| !c.is_control() && !c.is_whitespace())
        && n.parse::<usize>().is_err()
        && !n.contains(':')
        && !(n.starts_with('w') && n[1..].parse::<usize>().is_ok());
    if ok {
        Ok(())
    } else {
        Err(format!("{n:?}: nazwa stacji to jedno słowo do {MAX_NAZWA} znaków, bez `:`, nie liczba i nie w<nr>"))
    }
}

pub fn dodaj(store: &Store, nazwa: &str, adres: &str) -> Result<String, String> {
    sprawdz_nazwe(nazwa)?;
    // `w3` = adres trzeciego wyniku `radio szukaj`
    let z_wyniku = crate::radio_katalog::wynik(store, adres).map(|w| w.adres);
    let a = karmazyn_radio::Adres::parsuj(z_wyniku.as_deref().unwrap_or(adres))?;
    let b = root(store);
    let payload = Some(format!("adres={a}\n").into_bytes());
    let istnieje: Option<AtomId> = store
        .bubble_bindings(b)
        .unwrap_or_default()
        .into_iter()
        .find(|(n, x)| n == nazwa && store.has_atom(*x))
        .map(|(_, x)| x);
    match istnieje {
        Some(aid) => {
            store.atom_set_guest(aid, 0, payload);
        }
        None => {
            let aid = store.atom_new(ATOM, nazwa, T_INIT);
            store.atom_set_guest(aid, 0, payload);
            store.bind(b, nazwa, aid).map_err(|e| e.to_string())?;
        }
    }
    Ok(a.to_string())
}

/// Głośność zapisana w świecie (domyślnie 100).
pub fn glosnosc(store: &Store) -> u32 {
    find_root(store)
        .and_then(|b| store.bubble_bindings(b)?.into_iter().find(|(n, _)| n == GLOSNOSC))
        .and_then(|(_, a)| String::from_utf8(store.atom_payload(a)?).ok())
        .and_then(|p| p.lines().find_map(|l| l.strip_prefix("procent=")?.parse().ok()))
        .map_or(GLOSNOSC_DOMYSLNA, |p: u32| p.min(100))
}

/// `50`, `+10`, `-10` → nowa głośność, zapisana jako atom `:glosnosc`.
pub fn ustaw_glosnosc(store: &Store, arg: &str) -> Result<u32, String> {
    let teraz = glosnosc(store) as i64;
    let zla = || format!("{arg:?}: głośność 0–100 albo +N / -N");
    let nowa = if let Some(d) = arg.strip_prefix('+') {
        teraz + d.parse::<i64>().map_err(|_| zla())?
    } else if arg.starts_with('-') && arg.len() > 1 {
        teraz + arg.parse::<i64>().map_err(|_| zla())?
    } else {
        let p = arg.parse::<i64>().map_err(|_| zla())?;
        if !(0..=100).contains(&p) {
            return Err(zla());
        }
        p
    };
    let nowa = nowa.clamp(0, 100) as u32;
    let b = root(store);
    let payload = Some(format!("procent={nowa}\n").into_bytes());
    match store.bubble_bindings(b).unwrap_or_default().into_iter().find(|(n, a)| n == GLOSNOSC && store.has_atom(*a)) {
        Some((_, aid)) => {
            store.atom_set_guest(aid, 0, payload);
        }
        None => {
            let aid = store.atom_new("glosnosc", LABEL, T_INIT);
            store.atom_set_guest(aid, 0, payload);
            store.bind(b, GLOSNOSC, aid).map_err(|e| e.to_string())?;
        }
    }
    Ok(nowa)
}

/// Stacja po numerze albo nazwie; `w<nr>` = wynik wyszukiwania.
pub fn znajdz(store: &Store, kto: &str) -> Option<(String, String)> {
    if let Some(w) = crate::radio_katalog::wynik(store, kto) {
        return Some((w.nazwa, w.adres));
    }
    let v = stacje(store);
    match kto.parse::<usize>() {
        Ok(n) if n >= 1 => v.get(n - 1).cloned(),
        Ok(_) => None,
        Err(_) => v.into_iter().find(|(n, _)| n == kto),
    }
}

pub fn usun(store: &Store, kto: &str) -> Result<String, String> {
    let (nazwa, _) = znajdz(store, kto).ok_or_else(|| format!("{kto}: nie ma takiej stacji"))?;
    let b = root(store);
    // odpięty atom stygnie i znika sam; nie idzie już do świata
    store.unbind(b, &nazwa);
    Ok(nazwa)
}

/// `radio …` w shellu.
pub fn cmd(app: &crate::App, parts: &[&str]) -> crate::Outcome {
    let res = match parts.get(1).copied().unwrap_or("lista") {
        "lista" => {
            let v = stacje(&app.store);
            if v.is_empty() {
                println!("radio: brak stacji (radio dodaj <nazwa> http://…)");
            }
            for (i, (n, a)) in v.iter().enumerate() {
                println!("{:>3}. {n}  {a}", i + 1);
            }
            return crate::Outcome::Ok;
        }
        "dodaj" => match (parts.get(2), parts.get(3), parts.len()) {
            (Some(n), Some(a), 4) => dodaj(&app.store, n, a).map(|a| format!("{n} = {a}")),
            _ => Err("usage: radio dodaj <nazwa> <http://host[:port]/ścieżka | w<nr>>".into()),
        },
        "szukaj" => {
            let tekst = parts[2..].join(" ");
            match crate::radio_katalog::szukaj(&app.store, &tekst) {
                Ok((v, pominiete, lustro)) => {
                    for (i, w) in v.iter().enumerate() {
                        println!("{}", w.linia(i + 1));
                    }
                    let pom = if pominiete > 0 { format!(", pominięte {pominiete} (https albo nie MP3)") } else { String::new() };
                    Ok(format!("{} wyników z {lustro}{pom} — radio graj w<nr> · radio dodaj <nazwa> w<nr>", v.len()))
                }
                Err(e) => Err(e),
            }
        }
        "wyniki" => {
            let v = crate::radio_katalog::wyniki(&app.store);
            for (i, w) in v.iter().enumerate() {
                println!("{}", w.linia(i + 1));
            }
            Ok(format!("{} wyników", v.len()))
        }
        "katalog" => match parts.get(2).copied() {
            None => Ok(match crate::radio_katalog::wlasne_lustro(&app.store) {
                Some(l) => format!("katalog: {l} (radio katalog -: Radio-Browser)"),
                None => format!("katalog: Radio-Browser ({})", karmazyn_radio::katalog::ODKRYWANIE),
            }),
            Some("-") => crate::radio_katalog::ustaw_lustro(&app.store, None).map(|l| format!("katalog: {l}")),
            Some(l) => crate::radio_katalog::ustaw_lustro(&app.store, Some(l)).map(|l| format!("katalog: {l}")),
        },
        "usun" | "usuń" => match parts.get(2) {
            Some(k) => usun(&app.store, k).map(|n| format!("usunięto {n}")),
            None => Err("usage: radio usun <nr|nazwa>".into()),
        },
        "graj" => match parts.get(2) {
            Some(k) => graj(app, k),
            None => Err("usage: radio graj <nr|nazwa|http://…>".into()),
        },
        "stop" => {
            let sesja = app.radio.borrow_mut().take();
            match (sesja, app.dzwiek.borrow_mut().take()) {
                (Some(s), Some(g)) => g.zatrzymaj().map(|st| format!("{} zatrzymane po {} ms", s.stacja, st.zagrane_ms)),
                _ => Ok("cisza".into()),
            }
        }
        "stan" => Ok(stan(app)),
        "glosnosc" | "głośność" => match parts.get(2) {
            None => Ok(format!("głośność {}", glosnosc(&app.store))),
            Some(a) => ustaw_glosnosc(&app.store, a).map(|p| {
                // grające radio słyszy zmianę od następnej porcji (20 ms)
                if app.radio.borrow().is_some() {
                    if let Some(g) = app.dzwiek.borrow().as_ref() {
                        g.glosnosc().ustaw(p);
                    }
                }
                format!("głośność {p}")
            }),
        },
        _ => Err("usage: radio [lista] | radio szukaj <tekst> | radio wyniki | radio dodaj <nazwa> <url|w<nr>> | radio usun <nr|nazwa> | radio graj <nr|nazwa|w<nr>|url> | radio stop | radio stan | radio glosnosc [0-100|+N|-N] | radio katalog [host[:port]|-]".into()),
    };
    match res {
        Ok(l) => {
            println!("radio: {l}");
            crate::Outcome::Ok
        }
        Err(e) => {
            println!("radio: {e}");
            crate::Outcome::Err
        }
    }
}

fn graj(app: &crate::App, kto: &str) -> Result<String, String> {
    use karmazyn_dzwiek::odtwarzacz::{Odtwarzacz, Ustawienia};
    use karmazyn_dzwiek::zrodlo::{Mp3, Zrodlo};

    let (stacja, adres) = if kto.contains("://") {
        (kto.to_string(), kto.to_string())
    } else {
        znajdz(&app.store, kto).ok_or_else(|| format!("{kto}: nie ma takiej stacji"))?
    };
    #[cfg(target_os = "linux")]
    if crate::is_pid1() {
        let _ = crate::disk::mount_dev();
        let _ = crate::disk::load_modules();
    }
    // poprzedni dźwięk oddaje urządzenie, zanim otworzy je nowy
    app.radio.borrow_mut().take();
    if let Some(g) = app.dzwiek.borrow_mut().take() {
        let _ = g.zatrzymaj();
    }
    let store = app.store.clone();
    let rozwiaz = move |host: &str, port: u16| -> Result<std::net::SocketAddr, String> {
        let r = crate::dns::resolve(&store, host)?;
        Ok(std::net::SocketAddr::from((r.addrs[0], port)))
    };
    let s = karmazyn_radio::polacz(&adres, &rozwiaz, CZEKANIE)?;
    let info = s.info.clone();
    let tytul = s.tytul.clone();
    let zrodlo = Mp3::z_czytnika(Box::new(s))?;
    let f = zrodlo.format();
    let out = karmazyn_dzwiek::wyjscie::systemowe(f)?;
    let ust = Ustawienia { atomow_na_epoke: 0, ..Ustawienia::default() };
    let o = Odtwarzacz::new(&app.store, LABEL, Box::new(zrodlo), out, ust)?;
    o.glosnosc().ustaw(glosnosc(&app.store));
    *app.dzwiek.borrow_mut() = Some(o.graj_w_tle());
    let nazwa = info.nazwa.as_deref().map(|n| format!(" «{n}»")).unwrap_or_default();
    let br = info.bitrate.map(|b| format!(", {b} kb/s")).unwrap_or_default();
    let z_listy = if info.playlista.is_some() { ", z playlisty" } else { "" };
    let linia = format!("gra {stacja}{nazwa} ({}{br}{z_listy})", f.opis());
    *app.radio.borrow_mut() = Some(Sesja { stacja, info, tytul });
    Ok(linia)
}

fn stan(app: &crate::App) -> String {
    let radio = app.radio.borrow();
    let Some(s) = radio.as_ref() else {
        return "cisza".into();
    };
    let tytul = s.tytul.teraz().unwrap_or_else(|| "-".into());
    let gra = match app.dzwiek.borrow().as_ref() {
        Some(g) => {
            let st = g.stan();
            let ile = format!("{} ms, atomów {}, w kolejce {}, ciepłych {}", st.zagrane_ms, st.zagrane_atomy, st.w_kolejce, st.cieple);
            match g.wynik() {
                None => format!("gra: {ile}"),
                Some(Ok(())) => format!("koniec strumienia: {ile}"),
                Some(Err(e)) => format!("błąd: {e}"),
            }
        }
        None => "zatrzymane".into(),
    };
    let glos = app.dzwiek.borrow().as_ref().map_or(glosnosc(&app.store), |g| g.glosnosc().procent());
    let lista = s.info.playlista.as_deref().map(|p| format!(" (z {p})")).unwrap_or_default();
    format!("{} — tytuł: {tytul}; {gra}; głośność {glos}; {}{lista}", s.stacja, s.info.adres)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacje_to_atomy_w_korzeniu() {
        let s = Store::new(true);
        assert!(stacje(&s).is_empty());
        assert_eq!(dodaj(&s, "trojka", "http://Radio.Test:8000/s").unwrap(), "http://radio.test:8000/s");
        dodaj(&s, "atrapa", "http://10.0.2.2:9000/").unwrap();
        assert_eq!(stacje(&s)[0].0, "atrapa");
        assert_eq!(znajdz(&s, "2").unwrap(), ("trojka".into(), "http://radio.test:8000/s".into()));
        assert_eq!(znajdz(&s, "trojka").unwrap().0, "trojka");
        assert!(znajdz(&s, "0").is_none() && znajdz(&s, "3").is_none());
        // ponowne dodanie podmienia adres, nie dubluje
        dodaj(&s, "trojka", "http://inna/").unwrap();
        assert_eq!(stacje(&s).len(), 2);
        assert_eq!(znajdz(&s, "trojka").unwrap().1, "http://inna/");
        // stacja przeżywa epoki: reach trzyma ją w korzeniu
        for _ in 0..200 {
            s.tick();
        }
        assert_eq!(stacje(&s).len(), 2);
        assert_eq!(usun(&s, "1").unwrap(), "atrapa");
        assert_eq!(stacje(&s).len(), 1);
        assert!(usun(&s, "atrapa").is_err());

        assert!(dodaj(&s, "zla nazwa", "http://h/").is_err());
        assert!(dodaj(&s, "7", "http://h/").is_err());
        assert!(dodaj(&s, "w3", "http://h/").is_err());
        assert!(dodaj(&s, "a:b", "http://h/").is_err());

        // głośność: atom w korzeniu, nie stacja; względna i przycięta
        let przed = stacje(&s).len();
        assert_eq!(glosnosc(&s), 100);
        assert_eq!(ustaw_glosnosc(&s, "40").unwrap(), 40);
        assert_eq!(ustaw_glosnosc(&s, "+15").unwrap(), 55);
        assert_eq!(ustaw_glosnosc(&s, "-80").unwrap(), 0);
        assert_eq!(ustaw_glosnosc(&s, "+500").unwrap(), 100);
        assert!(ustaw_glosnosc(&s, "101").is_err() && ustaw_glosnosc(&s, "głośno").is_err());
        assert_eq!(glosnosc(&s), 100);
        assert_eq!(stacje(&s).len(), przed);
        assert!(dodaj(&s, "x", "https://h/").unwrap_err().contains("TLS"));
    }
}
