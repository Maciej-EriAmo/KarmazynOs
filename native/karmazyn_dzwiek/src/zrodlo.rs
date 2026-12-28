//! Źródła próbek. Każde źródło oddaje PCM i16 w swoim formacie.
//!
//! [`Sinus`] (ton do bramek i prób), [`Wav`] (RIFF PCM 16 bit), [`Mp3`]
//! (własny dekoder `karmazyn_mp3`, z pliku albo ze strumienia — radio
//! z `karmazyn_radio` przez [`Mp3::z_czytnika`]).

use crate::format::Format;

/// `Send`: odtwarzacz gra w osobnym wątku ([`crate::Odtwarzacz::graj_w_tle`]).
pub trait Zrodlo: Send {
    fn format(&self) -> Format;
    /// Do `max` próbek (wszystkie kanały, wielokrotność liczby kanałów).
    /// `None` = koniec źródła.
    fn czytaj(&mut self, max: usize) -> Option<Vec<i16>>;
}

/// Ton sinusoidalny o zadanej częstotliwości i długości.
pub struct Sinus {
    format: Format,
    hz: f64,
    glosnosc: f64,
    /// Próbek na kanał do końca.
    zostalo: u64,
    n: u64,
}

impl Sinus {
    pub fn new(format: Format, hz: f64, ms: u64) -> Result<Self, String> {
        if !(hz > 0.0 && hz < format.czestotliwosc as f64 / 2.0) {
            return Err(format!("sinus: {hz} Hz poza zakresem dla {} Hz", format.czestotliwosc));
        }
        Ok(Self {
            format,
            hz,
            glosnosc: 0.3,
            zostalo: format.czestotliwosc as u64 * ms / 1000,
            n: 0,
        })
    }
}

impl Zrodlo for Sinus {
    fn format(&self) -> Format {
        self.format
    }

    fn czytaj(&mut self, max: usize) -> Option<Vec<i16>> {
        if self.zostalo == 0 {
            return None;
        }
        let k = self.format.kanaly as usize;
        let na_kanal = ((max / k) as u64).min(self.zostalo).max(1);
        let mut out = Vec::with_capacity(na_kanal as usize * k);
        let w = 2.0 * std::f64::consts::PI * self.hz / self.format.czestotliwosc as f64;
        for _ in 0..na_kanal {
            let v = ((self.n as f64 * w).sin() * self.glosnosc * i16::MAX as f64) as i16;
            for _ in 0..k {
                out.push(v);
            }
            self.n += 1;
        }
        self.zostalo -= na_kanal;
        Some(out)
    }
}

/// Plik WAV (RIFF, PCM 16 bit) wczytany do pamięci.
pub struct Wav {
    format: Format,
    probki: Vec<i16>,
    poz: usize,
}

fn u16_le(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

fn u32_le(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

impl Wav {
    pub fn z_bajtow(b: &[u8]) -> Result<Self, String> {
        if b.get(0..4) != Some(b"RIFF") || b.get(8..12) != Some(b"WAVE") {
            return Err("wav: brak nagłówka RIFF/WAVE".into());
        }
        let mut i = 12;
        let mut format = None;
        let mut dane = None;
        while i + 8 <= b.len() {
            let id = &b[i..i + 4];
            let len = u32_le(b, i + 4).unwrap() as usize;
            let start = i + 8;
            let end = start.saturating_add(len).min(b.len());
            match id {
                b"fmt " => {
                    let tag = u16_le(b, start).ok_or("wav: krótki fmt")?;
                    let kanaly = u16_le(b, start + 2).ok_or("wav: krótki fmt")?;
                    let czest = u32_le(b, start + 4).ok_or("wav: krótki fmt")?;
                    let bity = u16_le(b, start + 14).ok_or("wav: krótki fmt")?;
                    // 1 = PCM, 0xFFFE = WAVE_FORMAT_EXTENSIBLE (sprawdzamy tylko bity)
                    if (tag != 1 && tag != 0xFFFE) || bity != 16 {
                        return Err(format!("wav: obsługiwany jest tylko PCM 16 bit (tag {tag}, {bity} bit)"));
                    }
                    format = Some(Format::new(czest, kanaly)?);
                }
                b"data" => dane = Some(&b[start..end]),
                _ => {}
            }
            // kawałki mają parzystą długość (bajt wypełnienia)
            i = start.saturating_add(len).saturating_add(len & 1);
        }
        let format = format.ok_or("wav: brak kawałka fmt")?;
        let dane = dane.ok_or("wav: brak kawałka data")?;
        let mut probki = crate::format::z_bajtow(dane);
        probki.truncate(probki.len() / format.kanaly as usize * format.kanaly as usize);
        Ok(Self { format, probki, poz: 0 })
    }

    pub fn czas_ms(&self) -> u64 {
        self.format.ms(self.probki.len())
    }
}

impl Zrodlo for Wav {
    fn format(&self) -> Format {
        self.format
    }

    fn czytaj(&mut self, max: usize) -> Option<Vec<i16>> {
        if self.poz >= self.probki.len() {
            return None;
        }
        let k = self.format.kanaly as usize;
        let n = (max / k * k).max(k).min(self.probki.len() - self.poz);
        let out = self.probki[self.poz..self.poz + n].to_vec();
        self.poz += n;
        Some(out)
    }
}

/// Skąd dekoder MP3 bierze bajty.
enum Dane {
    Pamiec { dane: Vec<u8>, poz: usize },
    /// Strumień (np. radio z `karmazyn_radio`): czytany w wątku odtwarzacza.
    Czytnik(Box<dyn std::io::Read + Send>),
}

/// MP3 z pliku w pamięci albo ze strumienia. Dekoder dostaje dane
/// kawałkami; format zna się po pierwszej ramce. Ramka w innym formacie niż
/// pierwsza (zmiana częstotliwości albo kanałów) kończy źródło.
pub struct Mp3 {
    dekoder: karmazyn_mp3::Dekoder,
    dane: Dane,
    format: Format,
    gotowe: Vec<i16>,
    koniec: bool,
    /// Ramki odrzucone z powodu zmiany formatu.
    pub inny_format: bool,
    /// Błąd odczytu strumienia, który go zakończył (sieć, czas).
    pub blad: Option<String>,
}

const MP3_KAWALEK: usize = 16 * 1024;

impl Mp3 {
    pub fn z_bajtow(dane: Vec<u8>) -> Result<Self, String> {
        Self::nowy(Dane::Pamiec { dane, poz: 0 })
    }

    /// Ze strumienia. Czeka na pierwszą ramkę (format), więc blokuje, dopóki
    /// strumień jej nie przyśle albo nie zgłosi błędu czasu.
    pub fn z_czytnika(r: Box<dyn std::io::Read + Send>) -> Result<Self, String> {
        Self::nowy(Dane::Czytnik(r))
    }

    fn nowy(dane: Dane) -> Result<Self, String> {
        let mut m = Self {
            dekoder: karmazyn_mp3::Dekoder::new(),
            dane,
            format: Format::CD,
            gotowe: Vec::new(),
            koniec: false,
            inny_format: false,
            blad: None,
        };
        let Some(r) = m.nastepna_ramka()? else {
            return Err(match m.blad.take() {
                Some(e) => format!("mp3: {e}"),
                None => "mp3: brak ramek MPEG Layer III".into(),
            });
        };
        m.format = Format::new(r.czestotliwosc, r.kanaly)?;
        m.gotowe = r.probki;
        Ok(m)
    }

    /// Następny kawałek bajtów; pusty = koniec danych.
    fn dolej(&mut self) -> Vec<u8> {
        match &mut self.dane {
            Dane::Pamiec { dane, poz } => {
                let k = (*poz + MP3_KAWALEK).min(dane.len());
                let v = dane[*poz..k].to_vec();
                *poz = k;
                v
            }
            Dane::Czytnik(r) => {
                let mut b = vec![0u8; MP3_KAWALEK];
                loop {
                    match r.read(&mut b) {
                        Ok(n) => {
                            b.truncate(n);
                            return b;
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            self.blad = Some(e.to_string());
                            return Vec::new();
                        }
                    }
                }
            }
        }
    }

    fn nastepna_ramka(&mut self) -> Result<Option<karmazyn_mp3::Ramka>, String> {
        loop {
            if let Some(r) = self.dekoder.ramka().map_err(|e| e.to_string())? {
                return Ok(Some(r));
            }
            if self.koniec {
                return Ok(None);
            }
            let kawalek = self.dolej();
            if kawalek.is_empty() {
                self.koniec = true;
                self.dekoder.zakoncz();
                continue;
            }
            self.dekoder.dopisz(&kawalek);
        }
    }
}

impl Zrodlo for Mp3 {
    fn format(&self) -> Format {
        self.format
    }

    fn czytaj(&mut self, max: usize) -> Option<Vec<i16>> {
        let k = self.format.kanaly as usize;
        let max = (max / k * k).max(k);
        while self.gotowe.len() < max && !self.inny_format {
            match self.nastepna_ramka() {
                Ok(Some(r)) if r.czestotliwosc == self.format.czestotliwosc && r.kanaly == self.format.kanaly => {
                    self.gotowe.extend_from_slice(&r.probki)
                }
                Ok(Some(_)) => self.inny_format = true,
                // koniec danych albo format nieobsługiwany w środku strumienia
                Ok(None) | Err(_) => break,
            }
        }
        if self.gotowe.is_empty() {
            return None;
        }
        let n = max.min(self.gotowe.len());
        Some(self.gotowe.drain(..n).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wyjscie::wav_bajty;

    #[test]
    fn sinus_ma_zadana_dlugosc() {
        let f = Format::new(8000, 2).unwrap();
        let mut s = Sinus::new(f, 440.0, 100).unwrap();
        let mut n = 0;
        while let Some(p) = s.czytaj(333) {
            assert_eq!(p.len() % 2, 0);
            n += p.len();
        }
        assert_eq!(n, 800 * 2);
        assert!(Sinus::new(f, 5000.0, 10).is_err());
    }

    #[test]
    fn wav_w_obie_strony() {
        let f = Format::new(22_050, 2).unwrap();
        let p: Vec<i16> = (0..100).map(|i| i * 3 - 150).collect();
        let mut w = Wav::z_bajtow(&wav_bajty(f, &p)).unwrap();
        assert_eq!(w.format(), f);
        let mut got = Vec::new();
        while let Some(c) = w.czytaj(7) {
            got.extend(c);
        }
        assert_eq!(got, p);
    }

    #[test]
    fn mp3_daje_to_samo_co_dekoder() {
        let dane = include_bytes!("../../karmazyn_mp3/tests/dane/krotki_joint128.mp3");
        let wzor = karmazyn_mp3::dekoduj_wszystko(dane).unwrap();
        let mut m = Mp3::z_bajtow(dane.to_vec()).unwrap();
        assert_eq!(m.format(), Format::new(44_100, 2).unwrap());
        let mut got = Vec::new();
        while let Some(c) = m.czytaj(1001) {
            assert_eq!(c.len() % 2, 0);
            got.extend(c);
        }
        assert_eq!(got, wzor.probki);
        assert!(Mp3::z_bajtow(b"nie mp3".to_vec()).is_err());
        // MPEG-2.5 8 kHz: format z pierwszej ramki
        let lsf = include_bytes!("../../karmazyn_mp3/tests/dane/krotki_lsf8k_24.mp3");
        let mut m = Mp3::z_bajtow(lsf.to_vec()).unwrap();
        assert_eq!(m.format(), Format::new(8_000, 2).unwrap());
        let mut n = 0;
        while let Some(c) = m.czytaj(500) {
            n += c.len();
        }
        assert_eq!(n, karmazyn_mp3::dekoduj_wszystko(lsf).unwrap().probki.len());
    }

    /// Czytnik oddający po `po` bajtów, potem (opcjonalnie) błąd zamiast końca.
    struct Kroplami {
        dane: Vec<u8>,
        poz: usize,
        po: usize,
        blad_na_koncu: bool,
    }

    impl std::io::Read for Kroplami {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.poz >= self.dane.len() {
                if self.blad_na_koncu {
                    return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "cisza serwera"));
                }
                return Ok(0);
            }
            let n = buf.len().min(self.po).min(self.dane.len() - self.poz);
            buf[..n].copy_from_slice(&self.dane[self.poz..self.poz + n]);
            self.poz += n;
            Ok(n)
        }
    }

    #[test]
    fn mp3_ze_strumienia_jak_z_pliku() {
        let dane = include_bytes!("../../karmazyn_mp3/tests/dane/krotki_mono64.mp3").to_vec();
        let wzor = karmazyn_mp3::dekoduj_wszystko(&dane).unwrap();
        for blad_na_koncu in [false, true] {
            let r = Kroplami { dane: dane.clone(), poz: 0, po: 333, blad_na_koncu };
            let mut m = Mp3::z_czytnika(Box::new(r)).unwrap();
            let mut got = Vec::new();
            while let Some(c) = m.czytaj(999) {
                got.extend(c);
            }
            // błąd po wszystkich danych: ostatnia ramka i tak jest zdekodowana
            assert_eq!(got, wzor.probki);
            assert_eq!(m.blad.is_some(), blad_na_koncu);
        }
        // strumień milczy od początku: błąd czasu w komunikacie
        let r = Kroplami { dane: Vec::new(), poz: 0, po: 1, blad_na_koncu: true };
        let e = Mp3::z_czytnika(Box::new(r)).err().unwrap();
        assert!(e.contains("cisza serwera"), "{e}");
    }

    #[test]
    fn wav_odrzuca_zle_pliki() {
        assert!(Wav::z_bajtow(b"nie wav").is_err());
        let mut b = wav_bajty(Format::CD, &[1, 2]);
        b[34] = 8; // bity na próbkę
        assert!(Wav::z_bajtow(&b).is_err());
    }
}
