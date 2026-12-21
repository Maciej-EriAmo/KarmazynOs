//! Pętla odtwarzania: źródło → atomy strumienia → wyjście.
//!
//! Jeden [`Odtwarzacz::krok`] dopełnia kolejkę do okna, gra jedną ramkę
//! i co `ramek_na_epoke` ramek robi tick Store (0 = epoki daje ktoś inny,
//! np. zegar PID 1 na płycie: odtwarzacz nie przyspiesza wtedy świata). Tick to epoka: zagrane ramki
//! stygną, a te w TOMB i bez wiązania znikają. Kolejka nie ma własnego
//! limitu pamięci poza oknem: resztą rządzi prawo Store.
//!
//! Odtwarzacz nie rysuje. Skóra (konsola, Lua, grafika) czyta [`Stan`].

use karmazyn_substrate::Store;

use crate::strumien::Strumien;
use crate::wyjscie::Wyjscie;
use crate::zrodlo::Zrodlo;

#[derive(Debug, Clone, Copy)]
pub struct Ustawienia {
    /// Długość ramki (= atomu) w ms.
    pub ms_ramki: u32,
    /// Ile ramek najwyżej czeka w kolejce.
    pub okno: u64,
    /// Co ile zagranych ramek tick Store (epoka). 0 = odtwarzacz nie tyka,
    /// epoki przychodzą z zewnątrz (PID 1).
    pub ramek_na_epoke: u32,
}

impl Default for Ustawienia {
    fn default() -> Self {
        // 20 ms ramki, 0,5 s kolejki, epoka co 100 ms
        Self { ms_ramki: 20, okno: 25, ramek_na_epoke: 5 }
    }
}

/// Co widać z zewnątrz (dla skóry).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stan {
    pub zagrane_ramki: u64,
    pub zagrane_ms: u64,
    pub w_kolejce: u64,
    /// Zagrane ramki, które jeszcze żyją w Store (zasięg `cofnij`).
    pub cieple: usize,
    pub epoki: u64,
    pub koniec_zrodla: bool,
}

pub struct Odtwarzacz {
    store: Store,
    strumien: Strumien,
    zrodlo: Box<dyn Zrodlo>,
    wyjscie: Box<dyn Wyjscie>,
    ust: Ustawienia,
    stan: Stan,
}

impl Odtwarzacz {
    pub fn new(
        store: &Store,
        nazwa: &str,
        zrodlo: Box<dyn Zrodlo>,
        wyjscie: Box<dyn Wyjscie>,
        ust: Ustawienia,
    ) -> Result<Self, String> {
        if ust.ms_ramki == 0 || ust.okno == 0 {
            return Err("dzwiek: długość ramki i okno muszą być dodatnie".into());
        }
        let strumien = Strumien::otworz(store, nazwa, zrodlo.format())?;
        Ok(Self { store: store.clone(), strumien, zrodlo, wyjscie, ust, stan: Stan::default() })
    }

    pub fn stan(&self) -> Stan {
        let mut s = self.stan;
        s.w_kolejce = self.strumien.w_kolejce();
        s.cieple = self.strumien.cieple_za_glowica();
        s
    }

    fn dopelnij(&mut self) -> Result<(), String> {
        let n = self.strumien.format().probki_w_ramce(self.ust.ms_ramki);
        while !self.stan.koniec_zrodla && self.strumien.w_kolejce() < self.ust.okno {
            match self.zrodlo.czytaj(n) {
                Some(pcm) if !pcm.is_empty() => {
                    self.strumien.dopisz(&pcm)?;
                }
                Some(_) => {}
                None => self.stan.koniec_zrodla = true,
            }
        }
        Ok(())
    }

    /// Gra jedną ramkę. `Ok(false)` = źródło skończone i kolejka pusta.
    pub fn krok(&mut self) -> Result<bool, String> {
        self.dopelnij()?;
        let Some(pcm) = self.strumien.nastepna() else {
            return Ok(false);
        };
        self.wyjscie.zapisz(&pcm)?;
        self.stan.zagrane_ramki += 1;
        self.stan.zagrane_ms += self.strumien.format().ms(pcm.len());
        let co = self.ust.ramek_na_epoke as u64;
        if co > 0 && self.stan.zagrane_ramki.is_multiple_of(co) {
            self.store.tick();
            self.stan.epoki += 1;
        }
        Ok(true)
    }

    /// Cofa odtwarzanie o `ms`, o ile zagrane ramki jeszcze żyją.
    /// Zwraca, o ile ms faktycznie cofnięto.
    pub fn cofnij_ms(&mut self, ms: u64) -> Result<u64, String> {
        let ramki = ms.div_ceil(self.ust.ms_ramki as u64);
        let n = self.strumien.cofnij(ramki)?;
        self.stan.zagrane_ramki = self.stan.zagrane_ramki.saturating_sub(n);
        let wstecz = n * self.ust.ms_ramki as u64;
        self.stan.zagrane_ms = self.stan.zagrane_ms.saturating_sub(wstecz);
        Ok(wstecz)
    }

    /// Gra do końca źródła, potem zamyka wyjście i strumień.
    pub fn graj(mut self) -> Result<Stan, String> {
        while self.krok()? {}
        self.zakoncz()
    }

    /// Zamyka wyjście i strumień (bąbel przestaje być korzeniem).
    pub fn zakoncz(mut self) -> Result<Stan, String> {
        self.wyjscie.dokoncz()?;
        let stan = self.stan();
        self.strumien.zamknij();
        Ok(stan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::Format;
    use crate::wyjscie::Pamiec;
    use crate::zrodlo::{Sinus, Wav};
    use std::sync::{Arc, Mutex};

    /// Pamięć współdzielona, żeby test widział próbki po `graj`.
    struct Wspolna(Arc<Mutex<Vec<i16>>>);
    impl Wyjscie for Wspolna {
        fn zapisz(&mut self, pcm: &[i16]) -> Result<(), String> {
            self.0.lock().unwrap().extend_from_slice(pcm);
            Ok(())
        }
        fn dokoncz(&mut self) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn gra_wszystko_po_kolei() {
        let f = Format::new(8000, 1).unwrap();
        let p: Vec<i16> = (0..8000).map(|i| (i % 1000) as i16).collect();
        let wav = Wav::z_bajtow(&crate::wyjscie::wav_bajty(f, &p)).unwrap();
        let out = Arc::new(Mutex::new(Vec::new()));
        let store = Store::new(true);
        let o = Odtwarzacz::new(&store, "t", Box::new(wav), Box::new(Wspolna(out.clone())), Ustawienia::default())
            .unwrap();
        let stan = o.graj().unwrap();
        assert_eq!(*out.lock().unwrap(), p);
        assert_eq!(stan.zagrane_ramki, 50);
        assert_eq!(stan.zagrane_ms, 1000);
        assert_eq!(stan.epoki, 10);
    }

    #[test]
    fn pamiec_atomow_jest_ograniczona_prawem_store() {
        // 10 s dźwięku = 500 ramek; w Store nigdy nie żyje ich tyle naraz
        let f = Format::new(8000, 1).unwrap();
        let store = Store::new(true);
        let mut o = Odtwarzacz::new(
            &store,
            "t",
            Box::new(Sinus::new(f, 440.0, 10_000).unwrap()),
            Box::new(Pamiec::default()),
            Ustawienia::default(),
        )
        .unwrap();
        let mut max_atomow = 0;
        while o.krok().unwrap() {
            max_atomow = max_atomow.max(store.atom_count());
        }
        assert_eq!(o.stan().zagrane_ramki, 500);
        assert!(max_atomow < 300, "żyło naraz {max_atomow} atomów");
        assert!(store.stats().reaped > 100);
    }

    #[test]
    fn epoki_z_zewnatrz_nie_tykaja_store() {
        let f = Format::new(8000, 1).unwrap();
        let store = Store::new(true);
        let ust = Ustawienia { ramek_na_epoke: 0, ..Ustawienia::default() };
        let o = Odtwarzacz::new(
            &store,
            "t",
            Box::new(Sinus::new(f, 440.0, 1000).unwrap()),
            Box::new(Pamiec::default()),
            ust,
        )
        .unwrap();
        let stan = o.graj().unwrap();
        assert_eq!(stan.zagrane_ramki, 50);
        assert_eq!(stan.epoki, 0);
        assert_eq!(store.ticks(), 0);
    }

    #[test]
    fn cofnij_powtarza_cieple_ramki() {
        let f = Format::new(1000, 1).unwrap();
        let p: Vec<i16> = (0..1000).collect();
        let wav = Wav::z_bajtow(&crate::wyjscie::wav_bajty(f, &p)).unwrap();
        let out = Arc::new(Mutex::new(Vec::new()));
        let store = Store::new(true);
        let mut o =
            Odtwarzacz::new(&store, "t", Box::new(wav), Box::new(Wspolna(out.clone())), Ustawienia::default()).unwrap();
        for _ in 0..10 {
            o.krok().unwrap();
        }
        assert_eq!(o.cofnij_ms(40).unwrap(), 40);
        o.krok().unwrap();
        let got = out.lock().unwrap().clone();
        // ramki 20 próbek: po 10 ramkach cofnięcie o 2 powtarza ramkę 8
        assert_eq!(&got[200..220], &p[160..180]);
    }
}
