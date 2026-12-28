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
//! gra w tle; konsola odpowiada. Servitor `radio` i skóra Lua — krok R2.

use karmazyn_substrate::{AtomId, BubbleId, Store, T_INIT};
use std::time::Duration;

const LABEL: &str = "radio";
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

fn find_root(store: &Store) -> Option<BubbleId> {
    store
        .bubble_ids()
        .into_iter()
        .filter(|b| store.bubble_label(*b).as_deref() == Some(LABEL) && store.is_root(*b))
        .max()
}

fn root(store: &Store) -> BubbleId {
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
        .filter(|(_, a)| store.has_atom(*a))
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
        && !n.contains("://");
    if ok {
        Ok(())
    } else {
        Err(format!("{n:?}: nazwa stacji to jedno słowo do {MAX_NAZWA} znaków, nie liczba i nie adres"))
    }
}

pub fn dodaj(store: &Store, nazwa: &str, adres: &str) -> Result<String, String> {
    sprawdz_nazwe(nazwa)?;
    let a = karmazyn_radio::Adres::parsuj(adres)?;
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

/// Stacja po numerze albo nazwie.
pub fn znajdz(store: &Store, kto: &str) -> Option<(String, String)> {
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
            _ => Err("usage: radio dodaj <nazwa> http://host[:port]/ścieżka".into()),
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
        _ => Err("usage: radio [lista] | radio dodaj <nazwa> <url> | radio usun <nr|nazwa> | radio graj <nr|nazwa|url> | radio stop | radio stan".into()),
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
    *app.dzwiek.borrow_mut() = Some(o.graj_w_tle());
    let nazwa = info.nazwa.as_deref().map(|n| format!(" «{n}»")).unwrap_or_default();
    let br = info.bitrate.map(|b| format!(", {b} kb/s")).unwrap_or_default();
    let linia = format!("gra {stacja}{nazwa} ({}{br})", f.opis());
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
    format!("{} — tytuł: {tytul}; {gra}; {}", s.stacja, s.info.adres)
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
        assert!(dodaj(&s, "x", "https://h/").unwrap_err().contains("TLS"));
    }
}
