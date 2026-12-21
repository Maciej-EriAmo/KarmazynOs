//! Strumień = bąbel-korzeń w Store, ramka PCM = atom.
//!
//! Wiązania w bąblu `dzwiek:<nazwa>`:
//!
//! | nazwa     | atom                                         |
//! |-----------|----------------------------------------------|
//! | `format`  | `s = "format"`, `e = "44100x2"`              |
//! | `glowica` | numer następnej ramki do odtworzenia (ładunek u64 LE) |
//! | `ogon`    | numer następnej ramki do dopisania (ładunek u64 LE)   |
//! | `f<n>`    | ramka `n`: `s = "ramka"`, `e = n`, ładunek = próbki i16 LE |
//!
//! Ramki od `glowica` do `ogon - 1` są związane, czyli osiągalne. Odtworzenie
//! ramki odwiązuje ją. Dalej rządzi prawo Store: zagrana ramka stygnie
//! i znika przy ticku, gdy spadnie do TOMB.
//!
//! Token wartości atomów jest zawsze 0. Haki `env_of` gości (Lua, Lisp)
//! czytają tokeny jako swoje środowiska, a ramka nie jest środowiskiem.

use std::collections::VecDeque;

use karmazyn_substrate::{AtomId, BubbleId, Store, T_INIT};

use crate::format::{do_bajtow, z_bajtow, Format};

/// Przedrostek etykiety bąbla strumienia.
pub const PRZEDROSTEK: &str = "dzwiek:";

/// Ile zagranych ramek pamiętamy do `cofnij`. To tylko indeks numerów
/// atomów: czy ramka jeszcze istnieje, rozstrzyga Store.
const SLAD_MAX: usize = 4096;

pub struct Strumien {
    store: Store,
    bid: BubbleId,
    format: Format,
    /// (numer, atom) zagranych ramek, od najstarszej.
    slad: VecDeque<(u64, AtomId)>,
}

fn nazwa_ramki(n: u64) -> String {
    format!("f{n}")
}

impl Strumien {
    /// Otwiera strumień `nazwa` od pustej kolejki. Istniejący bąbel o tej
    /// etykiecie jest używany ponownie i znów staje się korzeniem; to, co
    /// w nim czekało (np. kolejka sprzed restartu płyty, zapisana w świecie),
    /// zostaje odpięte i dalej rządzi tym prawo Store.
    pub fn otworz(store: &Store, nazwa: &str, format: Format) -> Result<Self, String> {
        if nazwa.is_empty() || nazwa.chars().any(|c| c.is_whitespace()) {
            return Err(format!("dzwiek: zła nazwa strumienia {nazwa:?}"));
        }
        let etykieta = format!("{PRZEDROSTEK}{nazwa}");
        let bid = store
            .bubble_ids()
            .into_iter()
            .find(|b| store.bubble_label(*b).as_deref() == Some(etykieta.as_str()))
            .unwrap_or_else(|| store.bubble_new(&etykieta, None));
        store.set_root(bid);
        let s = Self { store: store.clone(), bid, format, slad: VecDeque::new() };
        let zgodny = s.zapisany_format() == Some(format);
        s.wyczysc_kolejke(zgodny);
        if !zgodny {
            let fa = store.atom_new("format", &format.opis(), T_INIT);
            store.bind(bid, "format", fa).map_err(|e| e.to_string())?;
        }
        s.ustaw_licznik("glowica", 0)?;
        s.ustaw_licznik("ogon", 0)?;
        Ok(s)
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn bubble(&self) -> BubbleId {
        self.bid
    }

    fn zapisany_format(&self) -> Option<Format> {
        let aid = self.bindings().into_iter().find(|(n, _)| n == "format")?.1;
        let (_, e) = self.store.atom_se(aid)?;
        Format::z_opisu(&e).ok()
    }

    fn bindings(&self) -> Vec<(String, AtomId)> {
        self.store.bubble_bindings(self.bid).unwrap_or_default()
    }

    /// Odczyt licznika grzeje jego atom, jak każdy odczyt w Store.
    fn licznik(&self, nazwa: &str) -> Option<u64> {
        let aid = self.store.lookup(self.bid, nazwa)?;
        let b = self.store.atom_payload(aid)?;
        Some(u64::from_le_bytes(b.get(..8)?.try_into().ok()?))
    }

    fn ustaw_licznik(&self, nazwa: &str, v: u64) -> Result<(), String> {
        let bytes = v.to_le_bytes().to_vec();
        if let Some(aid) = self.store.lookup(self.bid, nazwa) {
            if self.store.atom_set_guest(aid, 0, Some(bytes.clone())) {
                return Ok(());
            }
        }
        let aid = self.store.atom_new(nazwa, "licznik", T_INIT);
        self.store.atom_set_guest(aid, 0, Some(bytes));
        self.store.bind(self.bid, nazwa, aid).map_err(|e| e.to_string())
    }

    /// Odpina ramki (i atom formatu, chyba że `zostaw_format`).
    fn wyczysc_kolejke(&self, zostaw_format: bool) {
        for (n, _) in self.bindings() {
            let ramka = n.len() > 1 && n.starts_with('f') && n[1..].bytes().all(|b| b.is_ascii_digit());
            if ramka || (n == "format" && !zostaw_format) {
                self.store.unbind(self.bid, &n);
            }
        }
    }

    /// Dopisuje ramkę na koniec kolejki. Zwraca jej atom.
    pub fn dopisz(&self, pcm: &[i16]) -> Result<AtomId, String> {
        let ogon = self.licznik("ogon").ok_or("dzwiek: strumień bez licznika ogon")?;
        let aid = self.store.atom_new("ramka", &ogon.to_string(), T_INIT);
        self.store.atom_set_guest(aid, 0, Some(do_bajtow(pcm)));
        self.store.bind(self.bid, &nazwa_ramki(ogon), aid).map_err(|e| e.to_string())?;
        self.ustaw_licznik("ogon", ogon + 1)?;
        Ok(aid)
    }

    /// Liczba ramek czekających na odtworzenie.
    pub fn w_kolejce(&self) -> u64 {
        match (self.licznik("glowica"), self.licznik("ogon")) {
            (Some(g), Some(o)) => o.saturating_sub(g),
            _ => 0,
        }
    }

    /// Bierze następną ramkę: odczyt grzeje atom, potem wiązanie znika.
    /// Atom zostaje w Store, dopóki nie wystygnie.
    pub fn nastepna(&mut self) -> Option<Vec<i16>> {
        let g = self.licznik("glowica")?;
        let o = self.licznik("ogon")?;
        if g >= o {
            return None;
        }
        let nazwa = nazwa_ramki(g);
        let aid = self.store.lookup(self.bid, &nazwa)?;
        let pcm = z_bajtow(&self.store.atom_payload(aid).unwrap_or_default());
        self.store.unbind(self.bid, &nazwa);
        self.ustaw_licznik("glowica", g + 1).ok()?;
        self.slad.push_back((g, aid));
        while self.slad.len() > SLAD_MAX {
            self.slad.pop_front();
        }
        Some(pcm)
    }

    /// Wiąże z powrotem do `n` ostatnio zagranych ramek, o ile jeszcze żyją.
    /// Zatrzymuje się na pierwszej ramce, która już wystygła. Zwraca, ile
    /// ramek wróciło do kolejki.
    pub fn cofnij(&mut self, n: u64) -> Result<u64, String> {
        let mut g = self.licznik("glowica").ok_or("dzwiek: brak głowicy")?;
        let mut wrocilo = 0;
        while wrocilo < n {
            let Some(&(nr, aid)) = self.slad.back() else { break };
            let zywa = nr + 1 == g && self.store.atom_is_dead(aid) == Some(false);
            if !zywa {
                break;
            }
            self.store.bind(self.bid, &nazwa_ramki(nr), aid).map_err(|e| e.to_string())?;
            self.slad.pop_back();
            g = nr;
            wrocilo += 1;
        }
        self.ustaw_licznik("glowica", g)?;
        Ok(wrocilo)
    }

    /// Ile zagranych ramek jeszcze żyje w Store (górna granica `cofnij`).
    pub fn cieple_za_glowica(&self) -> usize {
        self.slad
            .iter()
            .rev()
            .take_while(|(_, aid)| self.store.atom_is_dead(*aid) == Some(false))
            .count()
    }

    /// Kończy strumień: bąbel przestaje być korzeniem, wiązania ramek znikają.
    /// Atomy stygną i znikają w kolejnych epokach.
    pub fn zamknij(self) {
        self.wyczysc_kolejke(false);
        self.store.unset_root(self.bid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt() -> Format {
        Format::new(1000, 1).unwrap()
    }

    #[test]
    fn kolejka_fifo() {
        let store = Store::new(true);
        let mut s = Strumien::otworz(&store, "t", fmt()).unwrap();
        s.dopisz(&[1, 2]).unwrap();
        s.dopisz(&[3]).unwrap();
        assert_eq!(s.w_kolejce(), 2);
        assert_eq!(s.nastepna(), Some(vec![1, 2]));
        assert_eq!(s.nastepna(), Some(vec![3]));
        assert_eq!(s.nastepna(), None);
        assert_eq!(s.w_kolejce(), 0);
    }

    #[test]
    fn czekajaca_ramka_przezywa_ticki() {
        let store = Store::new(true);
        let mut s = Strumien::otworz(&store, "t", fmt()).unwrap();
        s.dopisz(&[7]).unwrap();
        store.settle(200);
        // zimna, ale osiągalna: retained TOMB, dane są
        assert_eq!(s.nastepna(), Some(vec![7]));
    }

    #[test]
    fn zagrana_ramka_stygnie_i_znika() {
        let store = Store::new(true);
        let mut s = Strumien::otworz(&store, "t", fmt()).unwrap();
        let aid = s.dopisz(&[7]).unwrap();
        s.nastepna().unwrap();
        assert!(store.has_atom(aid));
        store.settle(200);
        assert!(!store.has_atom(aid));
    }

    #[test]
    fn cofnij_wraca_tylko_cieple_ramki() {
        let store = Store::new(true);
        let mut s = Strumien::otworz(&store, "t", fmt()).unwrap();
        for i in 0..4 {
            s.dopisz(&[i]).unwrap();
        }
        s.nastepna().unwrap();
        s.nastepna().unwrap();
        store.settle(200); // ramki 0 i 1 wystygły
        s.nastepna().unwrap();
        assert_eq!(s.cieple_za_glowica(), 1);
        assert_eq!(s.cofnij(5).unwrap(), 1);
        assert_eq!(s.nastepna(), Some(vec![2]));
        assert_eq!(s.nastepna(), Some(vec![3]));
    }

    #[test]
    fn otworz_ponownie_ten_sam_babel() {
        let store = Store::new(true);
        let a = Strumien::otworz(&store, "radio", fmt()).unwrap();
        a.dopisz(&[1]).unwrap();
        let stara = a.dopisz(&[2]).unwrap();
        // nowe otwarcie (np. po restarcie płyty) zaczyna od pustej kolejki
        let b = Strumien::otworz(&store, "radio", fmt()).unwrap();
        assert_eq!(a.bubble(), b.bubble());
        assert_eq!(b.w_kolejce(), 0);
        assert!(!store.reachable().contains(&stara));
        b.dopisz(&[3]).unwrap();
        let c = Strumien::otworz(&store, "radio", Format::CD).unwrap();
        assert_eq!(c.w_kolejce(), 0);
        assert_eq!(c.zapisany_format(), Some(Format::CD));
    }

    #[test]
    fn zamkniety_strumien_znika_z_prawa() {
        let store = Store::new(true);
        let s = Strumien::otworz(&store, "t", fmt()).unwrap();
        let aid = s.dopisz(&[1]).unwrap();
        let bid = s.bubble();
        s.zamknij();
        assert!(!store.is_root(bid));
        store.settle(200);
        assert!(!store.has_atom(aid));
    }

    #[test]
    fn zla_nazwa() {
        let store = Store::new(true);
        assert!(Strumien::otworz(&store, "a b", fmt()).is_err());
        assert!(Strumien::otworz(&store, "", fmt()).is_err());
    }
}
