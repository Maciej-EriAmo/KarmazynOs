//! Pętla odtwarzania: źródło → atomy strumienia → wyjście.
//!
//! Atom dźwięku trwa `ms_atomu` (domyślnie 1 s). Na wyjście idzie w kawałkach
//! po `ms_wyjscia` (20 ms), więc stop działa od razu, a urządzenie dostaje
//! równe porcje. Jeden [`Odtwarzacz::krok`] dopełnia kolejkę do okna i gra
//! jeden atom. Co `atomow_na_epoke` atomów robi tick Store (0 = epoki daje
//! ktoś inny, np. zegar PID 1 na płycie; odtwarzacz nie przyspiesza wtedy
//! świata). Resztą pamięci rządzi prawo Store.
//!
//! Głośność ([`Glosnosc`]) działa na wyjściu, porcja po porcji: zmiana
//! słychać po najwyżej 20 ms, a atomy w Store zostają nietknięte (`cofnij`
//! gra je w głośności z chwili powtórki). Odtwarzacz nie trzyma głośności
//! sam: pyta o nią co porcję funkcję od wołającego ([`Glosnosc::z`]), np.
//! odczyt atomu ustawień — prawdą jest Store, nie kopia w wątku.
//!
//! Odtwarzacz nie rysuje. Skóra (konsola, Lua, grafika) czyta [`Stan`].
//! [`Odtwarzacz::graj_w_tle`] gra w osobnym wątku i oddaje [`Gra`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use karmazyn_substrate::Store;

use crate::strumien::Strumien;
use crate::wyjscie::Wyjscie;
use crate::zrodlo::Zrodlo;

#[derive(Debug, Clone, Copy)]
pub struct Ustawienia {
    /// Długość atomu dźwięku w ms.
    pub ms_atomu: u32,
    /// Porcja zapisu na urządzenie w ms.
    pub ms_wyjscia: u32,
    /// Ile atomów najwyżej czeka w kolejce.
    pub okno: u64,
    /// Co ile zagranych atomów tick Store (epoka). 0 = odtwarzacz nie tyka,
    /// epoki przychodzą z zewnątrz (PID 1).
    pub atomow_na_epoke: u32,
}

impl Default for Ustawienia {
    fn default() -> Self {
        // atom 1 s, porcja 20 ms, 2 s kolejki, epoka co atom
        Self { ms_atomu: 1000, ms_wyjscia: 20, okno: 2, atomow_na_epoke: 1 }
    }
}

/// Co widać z zewnątrz (dla skóry).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stan {
    pub zagrane_atomy: u64,
    pub zagrane_ms: u64,
    pub w_kolejce: u64,
    /// Zagrane atomy, które jeszcze żyją w Store (zasięg `cofnij`).
    pub cieple: usize,
    pub epoki: u64,
    pub koniec_zrodla: bool,
}

/// Głośność 0–100 czytana co porcję. Krzywa sześcienna (jak w mpv, którego
/// używał Radiozaur): 50 = ok. −18 dB, 0 = cisza.
#[derive(Clone)]
pub struct Glosnosc(Arc<dyn Fn() -> u32 + Send + Sync>);

impl Default for Glosnosc {
    fn default() -> Self {
        Self::stala(100)
    }
}

impl Glosnosc {
    /// Stała głośność (ton, testy).
    pub fn stala(procent: u32) -> Self {
        Self(Arc::new(move || procent))
    }

    /// Głośność z funkcji wołającego, np. odczyt atomu ustawień w Store.
    pub fn z(f: impl Fn() -> u32 + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    pub fn procent(&self) -> u32 {
        (self.0)().min(100)
    }

    /// Mnożnik amplitudy w 1/65536 (bez liczb zmiennoprzecinkowych w pętli).
    fn mnoznik(&self) -> i64 {
        let p = self.procent() as i64;
        p * p * p * 65_536 / 1_000_000
    }

    /// Skaluje porcję; przy 100 % zwraca ją bez kopii.
    pub fn zastosuj<'a>(&self, pcm: &'a [i16]) -> std::borrow::Cow<'a, [i16]> {
        let m = self.mnoznik();
        if m >= 65_536 {
            return std::borrow::Cow::Borrowed(pcm);
        }
        std::borrow::Cow::Owned(pcm.iter().map(|&x| ((x as i64 * m) >> 16) as i16).collect())
    }
}

pub struct Odtwarzacz {
    store: Store,
    strumien: Strumien,
    zrodlo: Box<dyn Zrodlo>,
    wyjscie: Box<dyn Wyjscie>,
    ust: Ustawienia,
    stan: Stan,
    stop: Arc<AtomicBool>,
    glosnosc: Glosnosc,
    nazwa: String,
}

impl Odtwarzacz {
    pub fn new(
        store: &Store,
        nazwa: &str,
        zrodlo: Box<dyn Zrodlo>,
        wyjscie: Box<dyn Wyjscie>,
        ust: Ustawienia,
    ) -> Result<Self, String> {
        if ust.ms_atomu == 0 || ust.ms_wyjscia == 0 || ust.okno == 0 {
            return Err("dzwiek: długość atomu, porcja i okno muszą być dodatnie".into());
        }
        let strumien = Strumien::otworz(store, nazwa, zrodlo.format())?;
        Ok(Self {
            store: store.clone(),
            strumien,
            zrodlo,
            wyjscie,
            ust,
            stan: Stan::default(),
            stop: Arc::new(AtomicBool::new(false)),
            glosnosc: Glosnosc::default(),
            nazwa: nazwa.to_string(),
        })
    }

    /// Skąd brać głośność (domyślnie stałe 100).
    pub fn ustaw_glosnosc(&mut self, g: Glosnosc) {
        self.glosnosc = g;
    }

    pub fn stan(&self) -> Stan {
        let mut s = self.stan;
        s.w_kolejce = self.strumien.w_kolejce();
        s.cieple = self.strumien.cieple_za_glowica();
        s
    }

    fn dopelnij(&mut self) -> Result<(), String> {
        let n = self.strumien.format().probki_w_ramce(self.ust.ms_atomu);
        while !self.stan.koniec_zrodla && self.strumien.w_kolejce() < self.ust.okno {
            // źródło może oddawać mniej niż atom naraz: zbieramy do pełnego
            let mut atom = Vec::with_capacity(n);
            while atom.len() < n {
                match self.zrodlo.czytaj(n - atom.len()) {
                    Some(pcm) => atom.extend_from_slice(&pcm),
                    None => {
                        self.stan.koniec_zrodla = true;
                        break;
                    }
                }
            }
            if !atom.is_empty() {
                self.strumien.dopisz(&atom)?;
            }
        }
        Ok(())
    }

    /// Gra jeden atom. `Ok(false)` = źródło skończone i kolejka pusta albo stop.
    pub fn krok(&mut self) -> Result<bool, String> {
        if self.stop.load(Ordering::Relaxed) {
            return Ok(false);
        }
        self.dopelnij()?;
        let Some(pcm) = self.strumien.nastepna() else {
            return Ok(false);
        };
        let f = self.strumien.format();
        let porcja = f.probki_w_ramce(self.ust.ms_wyjscia);
        for kawalek in pcm.chunks(porcja) {
            if self.stop.load(Ordering::Relaxed) {
                return Ok(false);
            }
            self.wyjscie.zapisz(&self.glosnosc.zastosuj(kawalek))?;
            self.stan.zagrane_ms += f.ms(kawalek.len());
        }
        self.stan.zagrane_atomy += 1;
        let co = self.ust.atomow_na_epoke as u64;
        if co > 0 && self.stan.zagrane_atomy.is_multiple_of(co) {
            self.store.tick();
            self.stan.epoki += 1;
        }
        Ok(true)
    }

    /// Cofa odtwarzanie o `ms` (w pełnych atomach), o ile zagrane atomy
    /// jeszcze żyją. Zwraca, o ile ms faktycznie cofnięto.
    pub fn cofnij_ms(&mut self, ms: u64) -> Result<u64, String> {
        let atomy = ms.div_ceil(self.ust.ms_atomu as u64);
        let n = self.strumien.cofnij(atomy)?;
        self.stan.zagrane_atomy = self.stan.zagrane_atomy.saturating_sub(n);
        let wstecz = n * self.ust.ms_atomu as u64;
        self.stan.zagrane_ms = self.stan.zagrane_ms.saturating_sub(wstecz);
        Ok(wstecz)
    }

    /// Gra do końca źródła, potem zamyka wyjście i strumień.
    pub fn graj(mut self) -> Result<Stan, String> {
        while self.krok()? {}
        self.zakoncz()
    }

    /// Zamyka wyjście i strumień (bąbel przestaje być korzeniem). Po stopie
    /// wyjście jest przerywane, a nie dogrywane.
    pub fn zakoncz(mut self) -> Result<Stan, String> {
        if self.stop.load(Ordering::Relaxed) {
            self.wyjscie.przerwij()?;
        } else {
            self.wyjscie.dokoncz()?;
        }
        let stan = self.stan();
        self.strumien.zamknij();
        Ok(stan)
    }

    /// Gra w osobnym wątku. Store jest wspólny (ten sam król), wątek tylko
    /// przenosi próbki do urządzenia.
    pub fn graj_w_tle(self) -> Gra {
        let stop = self.stop.clone();
        let glosnosc = self.glosnosc.clone();
        let nazwa = self.nazwa.clone();
        let wspolny = Arc::new(Mutex::new(StanGry { stan: self.stan(), wynik: None }));
        let w = wspolny.clone();
        let watek = std::thread::spawn(move || {
            let mut o = self;
            let blad = loop {
                match o.krok() {
                    Ok(true) => {
                        if let Ok(mut g) = w.lock() {
                            g.stan = o.stan();
                        }
                    }
                    Ok(false) => break None,
                    Err(e) => break Some(e),
                }
            };
            let wynik = match (o.zakoncz(), blad) {
                (_, Some(e)) => Err(e),
                (Ok(s), None) => Ok(s),
                (Err(e), None) => Err(e),
            };
            if let Ok(mut g) = w.lock() {
                if let Ok(s) = &wynik {
                    g.stan = *s;
                }
                g.wynik = Some(wynik.map(|_| ()));
            }
        });
        Gra { stop, wspolny, watek: Some(watek), glosnosc, nazwa }
    }
}

struct StanGry {
    stan: Stan,
    /// `None` = jeszcze gra.
    wynik: Option<Result<(), String>>,
}

/// Uchwyt odtwarzania w tle.
pub struct Gra {
    stop: Arc<AtomicBool>,
    wspolny: Arc<Mutex<StanGry>>,
    watek: Option<std::thread::JoinHandle<()>>,
    glosnosc: Glosnosc,
    nazwa: String,
}

impl Gra {
    /// Głośność, którą odtwarzacz słyszy teraz.
    pub fn glosnosc(&self) -> u32 {
        self.glosnosc.procent()
    }

    /// Nazwa strumienia (bąbel `dzwiek:<nazwa>`), np. `radio`, `sinus`.
    pub fn strumien(&self) -> &str {
        &self.nazwa
    }

    pub fn stan(&self) -> Stan {
        self.wspolny.lock().map(|g| g.stan).unwrap_or_default()
    }

    /// `None` = gra; `Some(Ok)` = skończyło; `Some(Err)` = błąd.
    pub fn wynik(&self) -> Option<Result<(), String>> {
        self.wspolny.lock().ok().and_then(|g| g.wynik.clone())
    }

    pub fn gra(&self) -> bool {
        self.wynik().is_none()
    }

    /// Czeka do końca (bez stopu).
    pub fn czekaj(mut self) -> Result<Stan, String> {
        if let Some(w) = self.watek.take() {
            let _ = w.join();
        }
        self.wynik().unwrap_or(Ok(())).map(|_| self.stan())
    }

    /// Stop: najpóźniej po bieżącej porcji (20 ms) i przerwaniu urządzenia.
    pub fn zatrzymaj(self) -> Result<Stan, String> {
        self.stop.store(true, Ordering::Relaxed);
        self.czekaj()
    }
}

impl Drop for Gra {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(w) = self.watek.take() {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::Format;
    use crate::wyjscie::Pamiec;
    use crate::zrodlo::{Sinus, Wav};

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

    fn wav(f: Format, p: &[i16]) -> Box<Wav> {
        Box::new(Wav::z_bajtow(&crate::wyjscie::wav_bajty(f, p)).unwrap())
    }

    #[test]
    fn glosnosc_na_wyjsciu_atomy_bez_zmian() {
        let p = [1000i16, -32768, 32767];
        assert!(matches!(Glosnosc::default().zastosuj(&p), std::borrow::Cow::Borrowed(_)), "100 % bez kopii");
        assert_eq!(Glosnosc::stala(50).zastosuj(&p).as_ref(), &[125, -4096, 4095], "krzywa sześcienna: 1/8");
        assert_eq!(Glosnosc::stala(0).zastosuj(&p).as_ref(), &[0, 0, 0]);
        assert_eq!(Glosnosc::stala(500).procent(), 100, "przycięte do 100");
        // funkcja wołającego: zmiana źródła = zmiana głośności, bez kopii w odtwarzaczu
        let zrodlo = Arc::new(std::sync::atomic::AtomicU32::new(100));
        let z = zrodlo.clone();
        let g = Glosnosc::z(move || z.load(Ordering::Relaxed));
        zrodlo.store(50, Ordering::Relaxed);
        assert_eq!(g.procent(), 50);

        // odtwarzacz: wyjście ściszone, atom w Store ma pełne próbki
        let f = Format::new(8000, 1).unwrap();
        let wejscie = vec![8000i16; 8000];
        let out = Arc::new(Mutex::new(Vec::new()));
        let store = Store::new(true);
        let ust = Ustawienia { atomow_na_epoke: 0, ..Ustawienia::default() };
        let mut o = Odtwarzacz::new(&store, "g", wav(f, &wejscie), Box::new(Wspolna(out.clone())), ust).unwrap();
        o.ustaw_glosnosc(Glosnosc::stala(50));
        while o.krok().unwrap() {}
        assert!(out.lock().unwrap().iter().all(|&x| x == 1000));
        let atom = store.atom_ids().into_iter().find(|a| store.atom_payload(*a).is_some_and(|p| p.len() == 16_000));
        let payload = store.atom_payload(atom.expect("atom 1 s")).unwrap();
        assert_eq!(i16::from_le_bytes([payload[0], payload[1]]), 8000);
    }

    #[test]
    fn gra_wszystko_po_kolei() {
        let f = Format::new(8000, 1).unwrap();
        let p: Vec<i16> = (0..20_000).map(|i| (i % 1000) as i16).collect();
        let out = Arc::new(Mutex::new(Vec::new()));
        let store = Store::new(true);
        let o = Odtwarzacz::new(&store, "t", wav(f, &p), Box::new(Wspolna(out.clone())), Ustawienia::default())
            .unwrap();
        let stan = o.graj().unwrap();
        assert_eq!(*out.lock().unwrap(), p);
        // 2,5 s = dwa pełne atomy i pół
        assert_eq!(stan.zagrane_atomy, 3);
        assert_eq!(stan.zagrane_ms, 2500);
        assert_eq!(stan.epoki, 3);
    }

    #[test]
    fn pamiec_atomow_jest_ograniczona_prawem_store() {
        // 120 s dźwięku = 120 atomów; w Store nigdy nie żyje ich tyle naraz
        let f = Format::new(8000, 1).unwrap();
        let store = Store::new(true);
        let mut o = Odtwarzacz::new(
            &store,
            "t",
            Box::new(Sinus::new(f, 440.0, 120_000).unwrap()),
            Box::new(Pamiec::default()),
            Ustawienia::default(),
        )
        .unwrap();
        let mut max_atomow = 0;
        while o.krok().unwrap() {
            max_atomow = max_atomow.max(store.atom_count());
        }
        assert_eq!(o.stan().zagrane_atomy, 120);
        assert!(max_atomow < 60, "żyło naraz {max_atomow} atomów");
        assert!(store.stats().reaped > 50);
    }

    #[test]
    fn epoki_z_zewnatrz_nie_tykaja_store() {
        let f = Format::new(8000, 1).unwrap();
        let store = Store::new(true);
        let ust = Ustawienia { atomow_na_epoke: 0, ..Ustawienia::default() };
        let o = Odtwarzacz::new(
            &store,
            "t",
            Box::new(Sinus::new(f, 440.0, 3000).unwrap()),
            Box::new(Pamiec::default()),
            ust,
        )
        .unwrap();
        let stan = o.graj().unwrap();
        assert_eq!(stan.zagrane_atomy, 3);
        assert_eq!(stan.epoki, 0);
        assert_eq!(store.ticks(), 0);
    }

    #[test]
    fn cofnij_powtarza_cieple_atomy() {
        let f = Format::new(1000, 1).unwrap();
        let p: Vec<i16> = (0..10_000).map(|i| i as i16).collect();
        let out = Arc::new(Mutex::new(Vec::new()));
        let store = Store::new(true);
        let mut o =
            Odtwarzacz::new(&store, "t", wav(f, &p), Box::new(Wspolna(out.clone())), Ustawienia::default()).unwrap();
        for _ in 0..5 {
            o.krok().unwrap();
        }
        assert_eq!(o.cofnij_ms(1500).unwrap(), 2000);
        o.krok().unwrap();
        let got = out.lock().unwrap().clone();
        // atomy po 1000 próbek: po 5 atomach cofnięcie o 2 powtarza atom 3
        assert_eq!(&got[5000..6000], &p[3000..4000]);
    }

    #[test]
    fn w_tle_gra_do_konca_i_zatrzymuje_sie() {
        let f = Format::new(8000, 1).unwrap();
        let store = Store::new(true);
        let out = Arc::new(Mutex::new(Vec::new()));
        let g = Odtwarzacz::new(
            &store,
            "a",
            Box::new(Sinus::new(f, 440.0, 2000).unwrap()),
            Box::new(Wspolna(out.clone())),
            Ustawienia::default(),
        )
        .unwrap()
        .graj_w_tle();
        let s = g.czekaj().unwrap();
        assert_eq!(s.zagrane_ms, 2000);
        assert_eq!(out.lock().unwrap().len(), 16_000);

        // stop przed końcem: wyjście, które czeka 5 ms na porcję
        struct Wolna;
        impl Wyjscie for Wolna {
            fn zapisz(&mut self, _: &[i16]) -> Result<(), String> {
                std::thread::sleep(std::time::Duration::from_millis(5));
                Ok(())
            }
            fn dokoncz(&mut self) -> Result<(), String> {
                Ok(())
            }
        }
        let g = Odtwarzacz::new(
            &store,
            "b",
            Box::new(Sinus::new(f, 440.0, 60_000).unwrap()),
            Box::new(Wolna),
            Ustawienia::default(),
        )
        .unwrap()
        .graj_w_tle();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(g.gra());
        let s = g.zatrzymaj().unwrap();
        assert!(s.zagrane_ms < 60_000);
    }

    #[test]
    fn blad_wyjscia_konczy_gre_z_bledem() {
        struct Zepsuta;
        impl Wyjscie for Zepsuta {
            fn zapisz(&mut self, _: &[i16]) -> Result<(), String> {
                Err("urządzenie odpadło".into())
            }
            fn dokoncz(&mut self) -> Result<(), String> {
                Ok(())
            }
        }
        let f = Format::new(8000, 1).unwrap();
        let store = Store::new(true);
        let g = Odtwarzacz::new(
            &store,
            "z",
            Box::new(Sinus::new(f, 440.0, 1000).unwrap()),
            Box::new(Zepsuta),
            Ustawienia::default(),
        )
        .unwrap()
        .graj_w_tle();
        assert_eq!(g.czekaj().unwrap_err(), "urządzenie odpadło");
    }
}
