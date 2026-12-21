//! Format próbek: PCM 16 bit ze znakiem, przeplatane kanały.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// Próbek na sekundę na kanał.
    pub czestotliwosc: u32,
    /// 1 = mono, 2 = stereo.
    pub kanaly: u16,
}

impl Format {
    pub const CD: Format = Format { czestotliwosc: 44_100, kanaly: 2 };

    pub fn new(czestotliwosc: u32, kanaly: u16) -> Result<Self, String> {
        if czestotliwosc == 0 || czestotliwosc > 384_000 {
            return Err(format!("format: zła częstotliwość {czestotliwosc}"));
        }
        if kanaly == 0 || kanaly > 8 {
            return Err(format!("format: zła liczba kanałów {kanaly}"));
        }
        Ok(Self { czestotliwosc, kanaly })
    }

    /// Liczba próbek (wszystkie kanały razem) w ramce o długości `ms`.
    /// Zawsze co najmniej jedna próbka na kanał.
    pub fn probki_w_ramce(&self, ms: u32) -> usize {
        let na_kanal = (self.czestotliwosc as u64 * ms as u64 / 1000).max(1);
        na_kanal as usize * self.kanaly as usize
    }

    /// Czas trwania `probki` próbek (wszystkie kanały) w milisekundach.
    pub fn ms(&self, probki: usize) -> u64 {
        let na_kanal = probki as u64 / self.kanaly as u64;
        na_kanal * 1000 / self.czestotliwosc as u64
    }

    pub fn bajty_na_sekunde(&self) -> u32 {
        self.czestotliwosc * self.kanaly as u32 * 2
    }

    /// Zapis w atomie strumienia, np. `44100x2`.
    pub fn opis(&self) -> String {
        format!("{}x{}", self.czestotliwosc, self.kanaly)
    }

    pub fn z_opisu(s: &str) -> Result<Self, String> {
        let (f, k) = s.split_once('x').ok_or_else(|| format!("format: zły opis {s}"))?;
        let f = f.parse().map_err(|_| format!("format: zły opis {s}"))?;
        let k = k.parse().map_err(|_| format!("format: zły opis {s}"))?;
        Self::new(f, k)
    }
}

/// Próbki → bajty LE (ładunek atomu).
pub fn do_bajtow(pcm: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pcm.len() * 2);
    for p in pcm {
        out.extend_from_slice(&p.to_le_bytes());
    }
    out
}

/// Bajty LE → próbki. Nieparzysty ostatni bajt jest pomijany.
pub fn z_bajtow(b: &[u8]) -> Vec<i16> {
    b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramka_20ms_cd() {
        assert_eq!(Format::CD.probki_w_ramce(20), 882 * 2);
        assert_eq!(Format::CD.ms(882 * 2), 20);
    }

    #[test]
    fn opis_w_obie_strony() {
        let f = Format::new(48_000, 1).unwrap();
        assert_eq!(Format::z_opisu(&f.opis()).unwrap(), f);
        assert!(Format::z_opisu("48000").is_err());
        assert!(Format::new(0, 2).is_err());
    }

    #[test]
    fn bajty_w_obie_strony() {
        let p = [0i16, -1, i16::MAX, i16::MIN, 1234];
        assert_eq!(z_bajtow(&do_bajtow(&p)), p);
    }
}
