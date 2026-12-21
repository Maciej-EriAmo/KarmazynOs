//! Źródła próbek. Każde źródło oddaje PCM i16 w swoim formacie.
//!
//! Dziś: [`Sinus`] (ton do bramek i prób) oraz [`Wav`] (RIFF PCM 16 bit).
//! Plan: dekoder MP3 (własny crate) i strumień HTTP/ICY dla Radiozaura.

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
    fn wav_odrzuca_zle_pliki() {
        assert!(Wav::z_bajtow(b"nie wav").is_err());
        let mut b = wav_bajty(Format::CD, &[1, 2]);
        b[34] = 8; // bity na próbkę
        assert!(Wav::z_bajtow(&b).is_err());
    }
}
