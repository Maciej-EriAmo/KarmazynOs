//! `radio` — radio internetowe w konsoli (kroki R1–R2 planu Radiozaura).
//!
//! Wszystko, co radio wie, jest bąblami i atomami w Store; życiem rządzi
//! T×reach. Pamięć PID 1 trzyma tylko uchwyt wątku nośnika (`App::dzwiek`).
//!
//! | Bąbel | Korzeń? | Atomy | Reach = czy |
//! |-------|---------|-------|-------------|
//! | `radio` | tak | `stacja` (`e` = nazwa, `adres=`) | jest na liście |
//! | `radio:ustawienia` | tak | `glosnosc`, `katalog` (`wartosc=`) | ustawione |
//! | `lustra` (dziecko ustawień) | nie | `lustra` | — żyje tylko T |
//! | `radio:wyniki` | tak | `wynik` jako `w1…` | bieżąca odpowiedź |
//! | `dzwiek:radio` | gdy gra | ramki PCM, `grane`, `tytul` | strumień otwarty |
//!
//! T mówi „kiedy”: odczyt z polecenia (lista, wybór stacji, ustawienie,
//! stan) grzeje atom jak `lookup` (`HEAT_READ`), zapis grzeje jak zapis.
//! Wyjątek: odtwarzacz próbkuje głośność co 20 ms bez grzania — to odczyt
//! nośnika, nie użycie przez kogoś.
//!
//! Stan grania (stacja, adres, playlista, tytuł ICY) to atomy w bąblu
//! strumienia: osiągalne, dopóki strumień jest korzeniem; po stopie bąbel
//! przestaje być korzeniem i stygną same. Głośność odtwarzacz czyta co
//! porcję prosto z atomu `glosnosc` — zmiana atomu dowolną drogą (polecenie,
//! Lua, `atom`) słychać po ≤ 20 ms.
//!
//! `radio graj` czeka na połączenie i pierwszą ramkę (do ok. 15 s), potem
//! gra w tle; konsola odpowiada. Katalog: `radio szukaj` (`radio_katalog.rs`).
//! Stacje domyślne, wspólne dla płyt: Karmin_DB (`radio domyslne`,
//! `radio udostepnij`, `radio_baza.rs`).
//!
//! **Servitor `radio`** (ziarno `lua_bin/radio.lua`): zamiar „ma grać” to
//! atom `graj` w `radio:ustawienia` (stacja, adres, liczba prób, termin
//! następnej). `radio stop` go odpina. Gdy uchwyt nośnika radia z tej sesji
//! skończył grać (zerwanie, serwer zamknął strumień), a zamiar jest, PID 1
//! budzi servitor przez T; krok woła `karmazyn.radio.wznow()`. Nowe
//! połączenie powstaje, zanim martwy uchwyt zostanie zdjęty — po nieudanej
//! próbie zerwanie nadal widać. Odstęp: 0, 4, 8 … 60 s, najwyżej
//! [`MAX_PROB`] prób (połączenie blokuje PID 1). Po restarcie płyty nie ma
//! uchwytu z tej sesji, więc nic nie gra samo; `radio wznow` gra zamiar.

use karmazyn_substrate::{AtomId, BubbleId, Store, T_INIT};
use std::time::Duration;

const LABEL: &str = "radio";
const USTAWIENIA: &str = "radio:ustawienia";
/// Bąbel strumienia radia w `karmazyn_dzwiek` (`dzwiek:<nazwa>`).
const STRUMIEN: &str = "radio";
const BABEL_STRUMIENIA: &str = "dzwiek:radio";
const ATOM: &str = "stacja";
const GLOSNOSC_DOMYSLNA: u32 = 100;
/// Servitor wznawiania (bąbel kodu z ziarna `lua_bin/radio.lua`).
pub const SERVITOR: &str = "radio";
/// Zamiar „ma grać” w `radio:ustawienia`.
const ZAMIAR: &str = "graj";
pub const MAX_PROB: u32 = 10;
const ODSTEP_MAX: u64 = 60;
const MAX_NAZWA: usize = 40;
/// Najdłuższa cisza serwera w trakcie grania.
const CZEKANIE: Duration = Duration::from_secs(15);

// ── bąble ───────────────────────────────────────────────────────────────

fn find_label_root(store: &Store, label: &str) -> Option<BubbleId> {
    store
        .bubble_ids()
        .into_iter()
        .filter(|b| store.bubble_label(*b).as_deref() == Some(label) && store.is_root(*b))
        .max()
}

fn label_root(store: &Store, label: &str) -> BubbleId {
    find_label_root(store, label).unwrap_or_else(|| {
        let b = store.bubble_new(label, None);
        store.set_root(b);
        b
    })
}

pub(crate) fn find_root(store: &Store) -> Option<BubbleId> {
    find_label_root(store, LABEL)
}

pub(crate) fn root(store: &Store) -> BubbleId {
    label_root(store, LABEL)
}

pub(crate) fn find_ustawienia(store: &Store) -> Option<BubbleId> {
    find_label_root(store, USTAWIENIA)
}

pub(crate) fn ustawienia(store: &Store) -> BubbleId {
    label_root(store, USTAWIENIA)
}

/// Atom związany jako `nazwa` w `bid`, jeśli żyje.
pub(crate) fn zwiazany(store: &Store, bid: BubbleId, nazwa: &str) -> Option<AtomId> {
    store
        .bubble_bindings(bid)?
        .into_iter()
        .find(|(n, a)| n == nazwa && store.has_atom(*a))
        .map(|(_, a)| a)
}

/// Pole ładunku bez grzania (próbkowanie nośnika).
fn pole(store: &Store, aid: AtomId, klucz: &str) -> Option<String> {
    let p = String::from_utf8(store.atom_payload(aid)?).ok()?;
    p.lines().find_map(|l| l.strip_prefix(klucz)).map(str::to_string)
}

/// Pole ładunku czytane przez kogoś (polecenie, skóra): odczyt grzeje.
pub(crate) fn pole_uzyte(store: &Store, aid: AtomId, klucz: &str) -> Option<String> {
    store.heat(aid);
    pole(store, aid, klucz)
}

/// Zapisuje (albo podmienia) atom `rodzaj` związany jako `nazwa` w `bid`.
pub(crate) fn zapisz(store: &Store, bid: BubbleId, rodzaj: &str, nazwa: &str, payload: String) -> Result<AtomId, String> {
    let p = Some(payload.into_bytes());
    if let Some(aid) = zwiazany(store, bid, nazwa) {
        if store.atom_se(aid).is_some_and(|(s, _)| s == rodzaj) {
            store.atom_set_guest(aid, 0, p);
            return Ok(aid);
        }
    }
    let aid = store.atom_new(rodzaj, nazwa, T_INIT);
    store.atom_set_guest(aid, 0, p);
    store.bind(bid, nazwa, aid).map_err(|e| e.to_string())?;
    Ok(aid)
}

/// Wartość ustawienia (`glosnosc`, `katalog`) z korzenia `radio:ustawienia`.
pub(crate) fn ustawienie(store: &Store, nazwa: &str) -> Option<String> {
    let b = find_ustawienia(store)?;
    pole_uzyte(store, zwiazany(store, b, nazwa)?, "wartosc=")
}

/// `None` odpina ustawienie (wraca domyślne).
pub(crate) fn ustaw(store: &Store, nazwa: &str, wartosc: Option<&str>) -> Result<(), String> {
    let b = ustawienia(store);
    match wartosc {
        None => {
            store.unbind(b, nazwa);
            Ok(())
        }
        Some(w) => zapisz(store, b, nazwa, nazwa, format!("wartosc={w}\n")).map(|_| ()),
    }
}

// ── stacje ──────────────────────────────────────────────────────────────

/// Stacje (nazwa, adres) posortowane po nazwie; numer = pozycja od 1.
/// Stacja to atom rodzaju `stacja` — nie nazwa wiązania ani treść.
pub fn stacje(store: &Store) -> Vec<(String, String)> {
    let Some(b) = find_root(store) else {
        return Vec::new();
    };
    let mut v: Vec<(String, String)> = store
        .bubble_bindings(b)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, a)| store.has_atom(*a) && store.atom_se(*a).is_some_and(|(s, _)| s == ATOM))
        .filter_map(|(n, a)| Some((n, pole_uzyte(store, a, "adres=")?)))
        .collect();
    v.sort();
    v
}

fn sprawdz_nazwe(n: &str) -> Result<(), String> {
    let ok = !n.is_empty()
        && n.chars().count() <= MAX_NAZWA
        && n.chars().all(|c| !c.is_control() && !c.is_whitespace())
        && n.parse::<usize>().is_err()
        && !n.contains("://")
        && !(n.starts_with('w') && n[1..].parse::<usize>().is_ok());
    if ok {
        Ok(())
    } else {
        Err(format!("{n:?}: nazwa stacji to jedno słowo do {MAX_NAZWA} znaków, nie liczba, nie adres i nie w<nr>"))
    }
}

pub fn dodaj(store: &Store, nazwa: &str, adres: &str) -> Result<String, String> {
    sprawdz_nazwe(nazwa)?;
    // `w3` = adres trzeciego wyniku `radio szukaj`
    let z_wyniku = crate::radio_katalog::wynik(store, adres).map(|w| w.adres);
    let a = karmazyn_radio::Adres::parsuj(z_wyniku.as_deref().unwrap_or(adres))?;
    zapisz(store, root(store), ATOM, nazwa, format!("adres={a}\n"))?;
    Ok(a.to_string())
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
    if kto.starts_with('w') && kto[1..].parse::<usize>().is_ok() {
        return Err(format!("{kto}: to wynik wyszukiwania, nie stacja"));
    }
    let (nazwa, _) = znajdz(store, kto).ok_or_else(|| format!("{kto}: nie ma takiej stacji"))?;
    // odpięty atom stygnie i znika sam; nie idzie już do świata
    store.unbind(root(store), &nazwa);
    Ok(nazwa)
}

// ── głośność ────────────────────────────────────────────────────────────

fn glosnosc_w(store: &Store, bid: Option<BubbleId>) -> u32 {
    bid.and_then(|b| zwiazany(store, b, "glosnosc"))
        .and_then(|a| pole(store, a, "wartosc="))
        .and_then(|w| w.parse::<u32>().ok())
        .map_or(GLOSNOSC_DOMYSLNA, |p| p.min(100))
}

/// Głośność zapisana w świecie (domyślnie 100). Odczyt z polecenia grzeje.
pub fn glosnosc(store: &Store) -> u32 {
    let b = find_ustawienia(store);
    if let Some(a) = b.and_then(|b| zwiazany(store, b, "glosnosc")) {
        store.heat(a);
    }
    glosnosc_w(store, b)
}

/// `50`, `+10`, `-10` → nowa głośność w atomie `glosnosc`.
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
    ustaw(store, "glosnosc", Some(&nowa.to_string()))?;
    Ok(nowa)
}

// ── stan grania (atomy w bąblu strumienia) ──────────────────────────────

/// Ten sam wybór co `Strumien::otworz` (pierwszy bąbel o etykiecie).
fn babel_strumienia(store: &Store) -> Option<BubbleId> {
    store
        .bubble_ids()
        .into_iter()
        .find(|b| store.bubble_label(*b).as_deref() == Some(BABEL_STRUMIENIA))
}

/// Co gra: atom `grane` (stacja, adresy, opis) i `tytul` z ICY.
#[derive(Debug, Default, PartialEq)]
pub struct Grane {
    pub stacja: String,
    pub adres: String,
    pub playlista: Option<String>,
    pub tytul: Option<String>,
    /// Bąbel strumienia jest korzeniem (strumień otwarty).
    pub otwarte: bool,
}

pub fn grane(store: &Store) -> Option<Grane> {
    let b = babel_strumienia(store)?;
    let aid = zwiazany(store, b, "grane")?;
    Some(Grane {
        stacja: pole_uzyte(store, aid, "stacja=")?,
        adres: pole(store, aid, "adres=").unwrap_or_default(),
        playlista: pole(store, aid, "playlista=").filter(|p| !p.is_empty()),
        tytul: zwiazany(store, b, "tytul").and_then(|t| pole_uzyte(store, t, "tytul=")),
        otwarte: store.is_root(b),
    })
}

fn zapisz_grane(store: &Store, stacja: &str, info: &karmazyn_radio::Info) -> Result<BubbleId, String> {
    let b = babel_strumienia(store).ok_or("radio: strumień bez bąbla")?;
    // tytuł poprzedniej stacji nie może zostać przy nowej
    store.unbind(b, "tytul");
    let payload = format!(
        "stacja={stacja}\nadres={}\nplaylista={}\nnazwa={}\nbitrate={}\n",
        info.adres,
        info.playlista.as_deref().unwrap_or(""),
        info.nazwa.as_deref().unwrap_or(""),
        info.bitrate.unwrap_or(0)
    );
    zapisz(store, b, "grane", "grane", payload)?;
    Ok(b)
}

/// Uchwyt odtwarzacza, jeśli gra radio (nie `dzwiek sinus`).
fn gra_radio(app: &crate::App) -> bool {
    app.dzwiek.borrow().as_ref().is_some_and(|g| g.strumien() == STRUMIEN)
}

// ── zamiar i wznawianie (servitor `radio`) ──────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct Zamiar {
    pub stacja: String,
    pub adres: String,
    pub proby: u32,
    /// Czas uniksowy najbliższej dozwolonej próby.
    pub nastepna: u64,
}

pub fn zamiar(store: &Store) -> Option<Zamiar> {
    let b = find_ustawienia(store)?;
    let a = zwiazany(store, b, ZAMIAR)?;
    Some(Zamiar {
        stacja: pole(store, a, "stacja=")?,
        adres: pole(store, a, "adres=")?,
        proby: pole(store, a, "proby=").and_then(|p| p.parse().ok()).unwrap_or(0),
        nastepna: pole(store, a, "nastepna=").and_then(|p| p.parse().ok()).unwrap_or(0),
    })
}

fn zapisz_zamiar(store: &Store, z: &Zamiar) -> Result<(), String> {
    let p = format!("stacja={}\nadres={}\nproby={}\nnastepna={}\n", z.stacja, z.adres, z.proby, z.nastepna);
    zapisz(store, ustawienia(store), ZAMIAR, ZAMIAR, p).map(|_| ())
}

/// `radio stop`, `dzwiek …`: radio nie ma już grać — zamiar odpięty, stygnie.
pub fn porzuc(store: &Store) {
    if let Some(b) = find_ustawienia(store) {
        store.unbind(b, ZAMIAR);
    }
}

/// Odstęp po `proby` nieudanych próbach: 0, 4, 8, 16 … 60 s.
pub fn odstep(proby: u32) -> u64 {
    if proby == 0 {
        0
    } else {
        (2u64 << proby.min(6)).min(ODSTEP_MAX)
    }
}

/// Czy uchwyt radia z tej sesji skończył grać, a zamiar każe grać dalej
/// (i odstęp minął). Bez uchwytu (po restarcie, po `radio stop`) — nie.
pub fn do_wznowienia(store: &Store, dzwiek: &std::cell::RefCell<Option<karmazyn_dzwiek::odtwarzacz::Gra>>, teraz: u64) -> bool {
    let skonczone = dzwiek
        .borrow()
        .as_ref()
        .is_some_and(|g| g.strumien() == STRUMIEN && g.wynik().is_some());
    skonczone && zamiar(store).is_some_and(|z| z.proby < MAX_PROB && teraz >= z.nastepna)
}

/// `karmazyn.radio.wznow()`: `None` = nic do zrobienia; napis = gra znowu;
/// błąd = próba nieudana (zapisana w zamiarze z terminem następnej).
pub fn wznow(store: &Store, dzwiek: &std::cell::RefCell<Option<karmazyn_dzwiek::odtwarzacz::Gra>>) -> Result<Option<String>, String> {
    let teraz = crate::dhcp::now_secs();
    if !do_wznowienia(store, dzwiek, teraz) {
        return Ok(None);
    }
    let mut z = zamiar(store).expect("sprawdzone");
    // koniec źródła = serwer zamknął strumień; błąd dogrywania (np. DRAIN po
    // niedopełnieniu karty) jest wtedy skutkiem, nie przyczyną
    let powod = match dzwiek.borrow().as_ref().map(|g| (g.stan().koniec_zrodla, g.wynik())) {
        Some((false, Some(Err(e)))) => e,
        _ => "serwer zamknął strumień".into(),
    };
    match otworz_radio(store, &z.stacja, &z.adres) {
        Ok((o, linia)) => {
            // martwy uchwyt dopiero teraz: urządzenie już zwolnione przez jego koniec
            if let Some(g) = dzwiek.borrow_mut().take() {
                let _ = g.zatrzymaj();
            }
            *dzwiek.borrow_mut() = Some(o.graj_w_tle());
            z.proby = 0;
            z.nastepna = 0;
            zapisz_zamiar(store, &z)?;
            Ok(Some(format!("wznowione po: {powod}; {linia}")))
        }
        Err(e) => {
            z.proby += 1;
            z.nastepna = teraz + odstep(z.proby);
            zapisz_zamiar(store, &z)?;
            let dalej = if z.proby >= MAX_PROB {
                "koniec prób (radio wznow)".to_string()
            } else {
                format!("następna za {} s", odstep(z.proby))
            };
            Err(format!("{}: {e} (próba {}/{MAX_PROB}, {dalej})", z.stacja, z.proby))
        }
    }
}

// ── polecenie ───────────────────────────────────────────────────────────

/// `radio …` w shellu.
pub fn cmd(app: &crate::App, parts: &[&str]) -> crate::Outcome {
    let res = match parts.get(1).copied().unwrap_or("lista") {
        "lista" => {
            let v = stacje(&app.store);
            if v.is_empty() {
                println!("radio: brak stacji (radio dodaj <nazwa> http://… · radio szukaj <tekst>)");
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
            crate::radio_katalog::szukaj(&app.store, &tekst).map(|(v, pominiete, lustro)| {
                for (i, w) in v.iter().enumerate() {
                    println!("{}", w.linia(i + 1));
                }
                let pom = if pominiete > 0 { format!(", pominięte {pominiete} (https albo nie MP3)") } else { String::new() };
                format!("{} wyników z {lustro}{pom} — radio graj w<nr> · radio dodaj <nazwa> w<nr>", v.len())
            })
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
            None => Err("usage: radio graj <nr|nazwa|w<nr>|http://…>".into()),
        },
        "domyslne" | "domyślne" => polacz_db(app).and_then(|_| {
            crate::radio_baza::domyslne(&app.store, &app.db).map(|(v, pominiete, swiat)| {
                for (i, w) in v.iter().enumerate() {
                    println!("{}", w.linia(i + 1));
                }
                let pom = if pominiete > 0 { format!(", pominięte {pominiete} (bez adresu http://)") } else { String::new() };
                format!("{} stacji domyślnych z Karmin_DB {swiat}{pom} — radio graj w<nr> · radio dodaj <nazwa> w<nr>", v.len())
            })
        }),
        "udostepnij" | "udostępnij" => match parts.get(2) {
            Some(k) => polacz_db(app).and_then(|_| crate::radio_baza::udostepnij(&app.store, &app.db, k)),
            None => Err("usage: radio udostepnij <nr|nazwa>".into()),
        },
        "baza" => match parts.get(2).copied() {
            None => Ok(format!("baza: Karmin_DB świat {}", crate::radio_baza::swiat(&app.store))),
            Some("-") => crate::radio_baza::ustaw_swiat(&app.store, None).map(|s| format!("baza: {s}")),
            Some(s) => crate::radio_baza::ustaw_swiat(&app.store, Some(s)).map(|s| format!("baza: {s}")),
        },
        "wznow" | "wznów" => match zamiar(&app.store) {
            Some(z) => graj_zamiar(app, &z.stacja, &z.adres),
            None => Err("nic do wznowienia (radio graj …)".into()),
        },
        "stop" => {
            porzuc(&app.store);
            if gra_radio(app) {
                let g = app.dzwiek.borrow_mut().take().expect("gra radio");
                let stacja = grane(&app.store).map(|g| g.stacja).unwrap_or_else(|| "radio".into());
                g.zatrzymaj().map(|st| format!("{stacja} zatrzymane po {} ms", st.zagrane_ms))
            } else {
                Ok("cisza".into())
            }
        }
        "stan" => Ok(stan(app)),
        "glosnosc" | "głośność" => match parts.get(2) {
            None => Ok(format!("głośność {}", glosnosc(&app.store))),
            // grające radio czyta atom samo, co porcję
            Some(a) => ustaw_glosnosc(&app.store, a).map(|p| format!("głośność {p}")),
        },
        _ => Err("usage: radio [lista] | radio domyslne | radio udostepnij <nr|nazwa> | radio baza [świat|-] | radio szukaj <tekst> | radio wyniki | radio dodaj <nazwa> <url|w<nr>> | radio usun <nr|nazwa> | radio graj <nr|nazwa|w<nr>|url> | radio stop | radio stan | radio glosnosc [0-100|+N|-N] | radio katalog [host[:port]|-]".into()),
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

/// Tunel do Karmin_DB: otwarty albo z `KARMAZYN_DB` (jak `db <zapytanie>`).
fn polacz_db(app: &crate::App) -> Result<(), String> {
    if app.db.borrow().is_some() {
        return Ok(());
    }
    let cel = std::env::var("KARMAZYN_DB")
        .map_err(|_| "brak połączenia z Karmin_DB (db connect <host> [port] albo KARMAZYN_DB)".to_string())?;
    match crate::db_connect(app, &cel, None) {
        crate::Outcome::Ok => Ok(()),
        _ => Err(format!("Karmin_DB {cel}: brak połączenia")),
    }
}

fn graj(app: &crate::App, kto: &str) -> Result<String, String> {
    let (stacja, adres) = if kto.contains("://") {
        (kto.to_string(), kto.to_string())
    } else {
        znajdz(&app.store, kto).ok_or_else(|| format!("{kto}: nie ma takiej stacji"))?
    };
    graj_zamiar(app, &stacja, &adres)
}

/// Gra `stacja` i zapisuje zamiar; servitor `radio` wchodzi w zasięg.
fn graj_zamiar(app: &crate::App, stacja: &str, adres: &str) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    if crate::is_pid1() {
        let _ = crate::disk::mount_dev();
        let _ = crate::disk::load_modules();
    }
    // poprzedni dźwięk oddaje urządzenie, zanim otworzy je nowy
    if let Some(g) = app.dzwiek.borrow_mut().take() {
        let _ = g.zatrzymaj();
    }
    let (o, mut linia) = otworz_radio(&app.store, stacja, adres)?;
    *app.dzwiek.borrow_mut() = Some(o.graj_w_tle());
    zapisz_zamiar(&app.store, &Zamiar { stacja: stacja.into(), adres: adres.into(), proby: 0, nastepna: 0 })?;
    if app.lua.code_src(&app.store, SERVITOR).is_some() {
        match crate::servitor::up(&app.store, &app.lua, SERVITOR) {
            Ok(_) => linia.push_str("; servitor radio wznowi po zerwaniu"),
            Err(e) => linia.push_str(&format!("; bez wznawiania: {e}")),
        }
    }
    Ok(linia)
}

/// Połączenie, dekoder, wyjście i stan grania w Store; jeszcze nie gra.
fn otworz_radio(
    store: &Store,
    stacja: &str,
    adres: &str,
) -> Result<(karmazyn_dzwiek::odtwarzacz::Odtwarzacz, String), String> {
    use karmazyn_dzwiek::odtwarzacz::{Glosnosc, Odtwarzacz, Ustawienia};
    use karmazyn_dzwiek::zrodlo::{Mp3, Zrodlo};

    let dla_dns = store.clone();
    let rozwiaz = move |host: &str, port: u16| -> Result<std::net::SocketAddr, String> {
        let r = crate::dns::resolve(&dla_dns, host)?;
        Ok(std::net::SocketAddr::from((r.addrs[0], port)))
    };
    let s = karmazyn_radio::polacz(adres, &rozwiaz, CZEKANIE)?;
    let info = s.info.clone();
    let tytul = s.tytul.clone();
    let zrodlo = Mp3::z_czytnika(Box::new(s))?;
    let f = zrodlo.format();
    let out = karmazyn_dzwiek::wyjscie::systemowe(f)?;
    let ust = Ustawienia { atomow_na_epoke: 0, ..Ustawienia::default() };
    let mut o = Odtwarzacz::new(store, STRUMIEN, Box::new(zrodlo), out, ust)?;
    // stan grania = atomy w bąblu strumienia (otwartym przez Odtwarzacz::new)
    let b = zapisz_grane(store, stacja, &info)?;
    let st = store.clone();
    tytul.przy_zmianie(move |t| {
        let _ = zapisz(&st, b, "tytul", "tytul", format!("tytul={t}\n"));
    });
    // głośność: atom `glosnosc` czytany co porcję (bąbel ustawień ustalony raz)
    let st = store.clone();
    let u = ustawienia(store);
    o.ustaw_glosnosc(Glosnosc::z(move || glosnosc_w(&st, Some(u))));
    let nazwa = info.nazwa.as_deref().map(|n| format!(" «{n}»")).unwrap_or_default();
    let br = info.bitrate.map(|b| format!(", {b} kb/s")).unwrap_or_default();
    let z_listy = if info.playlista.is_some() { ", z playlisty" } else { "" };
    Ok((o, format!("gra {stacja}{nazwa} ({}{br}{z_listy})", f.opis())))
}

fn stan(app: &crate::App) -> String {
    // uchwyt wątku mówi tylko, czy nośnik jeszcze gra; resztę mówi Store
    let dzwiek = app.dzwiek.borrow();
    let Some(g) = dzwiek.as_ref().filter(|g| g.strumien() == STRUMIEN) else {
        return "cisza".into();
    };
    let Some(s) = grane(&app.store) else {
        return "cisza".into();
    };
    let st = g.stan();
    let ile = format!("{} ms, atomów {}, w kolejce {}, ciepłych {}", st.zagrane_ms, st.zagrane_atomy, st.w_kolejce, st.cieple);
    let wznawianie = match zamiar(&app.store) {
        Some(z) if z.proby >= MAX_PROB => " — koniec prób wznowienia (radio wznow)".to_string(),
        Some(z) if z.proby > 0 => format!(" — wznawianie: próba {}/{MAX_PROB}", z.proby),
        Some(_) => " — wznawianie".to_string(),
        None => String::new(),
    };
    let gra = match g.wynik() {
        None => format!("gra: {ile}"),
        Some(Ok(())) => format!("koniec strumienia: {ile}{wznawianie}"),
        Some(Err(e)) => format!("błąd: {e}{wznawianie}"),
    };
    let tytul = s.tytul.unwrap_or_else(|| "-".into());
    let lista = s.playlista.map(|p| format!(" (z {p})")).unwrap_or_default();
    format!("{} — tytuł: {tytul}; {gra}; głośność {}; {}{lista}", s.stacja, g.glosnosc(), s.adres)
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
        assert!(dodaj(&s, "x", "https://h/").unwrap_err().contains("TLS"));
        // atom innego rodzaju związany w korzeniu nie jest stacją
        let obcy = s.atom_new("notatka", "x", T_INIT);
        s.atom_set_guest(obcy, 0, Some(b"adres=http://h/\n".to_vec()));
        s.bind(root(&s), "notatka", obcy).unwrap();
        assert_eq!(stacje(&s).len(), 1);
    }

    #[test]
    fn zamiar_w_swiecie_i_odstepy() {
        let s = Store::new(true);
        assert_eq!(zamiar(&s), None);
        let z = Zamiar { stacja: "jazz".into(), adres: "http://j/".into(), proby: 2, nastepna: 99 };
        zapisz_zamiar(&s, &z).unwrap();
        assert_eq!(zamiar(&s), Some(z));
        // zamiar to ustawienie, nie stacja; przeżywa epoki
        assert!(stacje(&s).is_empty());
        for _ in 0..200 {
            s.tick();
        }
        assert!(zamiar(&s).is_some());
        // bez uchwytu z tej sesji (np. po restarcie) nic nie wznawia
        let brak = std::cell::RefCell::new(None);
        assert!(!do_wznowienia(&s, &brak, 1000));
        assert_eq!(wznow(&s, &brak).unwrap(), None);
        porzuc(&s);
        assert_eq!(zamiar(&s), None);
        assert_eq!((0..8).map(odstep).collect::<Vec<_>>(), vec![0, 4, 8, 16, 32, 60, 60, 60]);
    }

    #[test]
    fn uzycie_grzeje_proba_nosnika_nie() {
        let s = Store::new(true);
        dodaj(&s, "a", "http://h/").unwrap();
        ustaw_glosnosc(&s, "50").unwrap();
        let stacja = zwiazany(&s, root(&s), "a").unwrap();
        let glos = zwiazany(&s, ustawienia(&s), "glosnosc").unwrap();
        for _ in 0..30 {
            s.tick();
        }
        let t0 = (s.get_atom_t(stacja).unwrap(), s.get_atom_t(glos).unwrap());
        // odtwarzacz próbkuje głośność: T bez zmian
        let u = ustawienia(&s);
        for _ in 0..100 {
            let _ = glosnosc_w(&s, Some(u));
        }
        assert_eq!(s.get_atom_t(glos).unwrap(), t0.1);
        // lista stacji i `radio glosnosc` to użycie: grzeją
        let _ = stacje(&s);
        let _ = glosnosc(&s);
        assert!(s.get_atom_t(stacja).unwrap() > t0.0);
        assert!(s.get_atom_t(glos).unwrap() > t0.1);
    }

    #[test]
    fn glosnosc_w_bablu_ustawien() {
        let s = Store::new(true);
        dodaj(&s, "a", "http://h/").unwrap();
        assert_eq!(glosnosc(&s), 100);
        assert_eq!(ustaw_glosnosc(&s, "40").unwrap(), 40);
        assert_eq!(ustaw_glosnosc(&s, "+15").unwrap(), 55);
        assert_eq!(ustaw_glosnosc(&s, "-80").unwrap(), 0);
        assert_eq!(ustaw_glosnosc(&s, "+500").unwrap(), 100);
        assert!(ustaw_glosnosc(&s, "101").is_err() && ustaw_glosnosc(&s, "głośno").is_err());
        // ustawienia nie mieszają się ze stacjami i przeżywają epoki (reach)
        assert_eq!(stacje(&s).len(), 1);
        assert!(s.bubble_bindings(root(&s)).unwrap().iter().all(|(n, _)| n == "a"));
        ustaw_glosnosc(&s, "30").unwrap();
        for _ in 0..200 {
            s.tick();
        }
        assert_eq!(glosnosc(&s), 30);
        // odtwarzacz czyta atom: zmiana inną drogą niż polecenie też działa
        let u = ustawienia(&s);
        let st = s.clone();
        let g = karmazyn_dzwiek::odtwarzacz::Glosnosc::z(move || glosnosc_w(&st, Some(u)));
        let aid = zwiazany(&s, u, "glosnosc").unwrap();
        s.atom_set_guest(aid, 0, Some(b"wartosc=70\n".to_vec()));
        assert_eq!(g.procent(), 70);
        ustaw(&s, "glosnosc", None).unwrap();
        assert_eq!(g.procent(), 100, "odpięte = domyślna");
    }

    #[test]
    fn grane_zyje_z_babelem_strumienia() {
        use karmazyn_dzwiek::{strumien::Strumien, Format};
        let s = Store::new(true);
        let st = Strumien::otworz(&s, STRUMIEN, Format::CD).unwrap();
        let info = karmazyn_radio::Info {
            adres: "http://r.test/s".into(),
            playlista: Some("http://r.test/l.pls".into()),
            ..Default::default()
        };
        let b = zapisz_grane(&s, "jazz", &info).unwrap();
        zapisz(&s, b, "tytul", "tytul", "tytul=Utwór\n".into()).unwrap();
        let g = grane(&s).unwrap();
        assert_eq!((g.stacja.as_str(), g.tytul.as_deref(), g.otwarte), ("jazz", Some("Utwór"), true));
        assert_eq!(g.playlista.as_deref(), Some("http://r.test/l.pls"));
        // nowa stacja nie dziedziczy tytułu
        zapisz_grane(&s, "rock", &karmazyn_radio::Info::default()).unwrap();
        assert_eq!(grane(&s).unwrap().tytul, None);
        // osiągalne, dopóki strumień otwarty
        for _ in 0..200 {
            s.tick();
        }
        assert_eq!(grane(&s).unwrap().stacja, "rock");
        // koniec strumienia: bąbel nie jest korzeniem, stan stygnie i znika
        st.zamknij();
        assert!(!grane(&s).unwrap().otwarte);
        for _ in 0..200 {
            s.tick();
        }
        assert!(grane(&s).is_none());
    }
}
