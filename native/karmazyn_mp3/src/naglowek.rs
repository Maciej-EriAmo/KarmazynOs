//! Nagłówek ramki MPEG audio (4 bajty, ISO 11172-3 §2.4.1.3).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wersja {
    Mpeg1,
    Mpeg2,
    Mpeg25,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Naglowek {
    pub wersja: Wersja,
    /// Po nagłówku jest 16 bitów CRC.
    pub crc: bool,
    /// Bity na sekundę.
    pub bitrate: u32,
    pub czestotliwosc: u32,
    /// Indeks częstotliwości w tablicach pasm (0..3 dla MPEG-1).
    pub indeks_czest: usize,
    pub padding: bool,
    /// 0 stereo, 1 joint stereo, 2 dual channel, 3 mono.
    pub tryb: u8,
    pub tryb_ext: u8,
}

const BITRATE_MPEG1: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
const BITRATE_MPEG2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
const CZEST: [[u32; 3]; 3] = [[44_100, 48_000, 32_000], [22_050, 24_000, 16_000], [11_025, 12_000, 8_000]];

pub const TRYB_JOINT: u8 = 1;
pub const TRYB_MONO: u8 = 3;

impl Naglowek {
    /// Tylko Layer III. Format wolny (bitrate 0) i wartości zastrzeżone = `None`.
    pub fn parsuj(b: &[u8]) -> Option<Self> {
        if b.len() < 4 || b[0] != 0xFF || b[1] & 0xE0 != 0xE0 {
            return None;
        }
        let wersja = match (b[1] >> 3) & 3 {
            3 => Wersja::Mpeg1,
            2 => Wersja::Mpeg2,
            0 => Wersja::Mpeg25,
            _ => return None,
        };
        if (b[1] >> 1) & 3 != 1 {
            return None; // nie Layer III
        }
        let bi = (b[2] >> 4) as usize;
        let si = ((b[2] >> 2) & 3) as usize;
        if bi == 0 || bi == 15 || si == 3 {
            return None;
        }
        let (tab, wi) = match wersja {
            Wersja::Mpeg1 => (&BITRATE_MPEG1, 0),
            Wersja::Mpeg2 => (&BITRATE_MPEG2, 1),
            Wersja::Mpeg25 => (&BITRATE_MPEG2, 2),
        };
        Some(Self {
            wersja,
            crc: b[1] & 1 == 0,
            bitrate: tab[bi] * 1000,
            czestotliwosc: CZEST[wi][si],
            indeks_czest: wi * 3 + si,
            padding: (b[2] >> 1) & 1 == 1,
            tryb: b[3] >> 6,
            tryb_ext: (b[3] >> 4) & 3,
        })
    }

    pub fn kanaly(&self) -> usize {
        if self.tryb == TRYB_MONO {
            1
        } else {
            2
        }
    }

    /// Długość całej ramki w bajtach (z nagłówkiem).
    pub fn dlugosc(&self) -> usize {
        let wsp = if self.wersja == Wersja::Mpeg1 { 144 } else { 72 };
        (wsp * self.bitrate / self.czestotliwosc) as usize + self.padding as usize
    }

    /// Długość informacji pobocznej w bajtach.
    pub fn side_info(&self) -> usize {
        match (self.wersja == Wersja::Mpeg1, self.kanaly()) {
            (true, 1) => 17,
            (true, _) => 32,
            (false, 1) => 9,
            (false, _) => 17,
        }
    }

    /// Ta sama „rodzina” strumienia: wersja i częstotliwość. Liczba kanałów
    /// może się zmieniać między ramkami (mono ↔ stereo).
    pub fn zgodny(&self, inny: &Naglowek) -> bool {
        self.wersja == inny.wersja && self.czestotliwosc == inny.czestotliwosc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpeg1_128k_44100_stereo() {
        // FF FB 90 64: MPEG-1 L3, bez CRC, 128 kb/s, 44,1 kHz, bez paddingu, joint stereo
        let h = Naglowek::parsuj(&[0xFF, 0xFB, 0x90, 0x64]).unwrap();
        assert_eq!(h.wersja, Wersja::Mpeg1);
        assert!(!h.crc);
        assert_eq!((h.bitrate, h.czestotliwosc), (128_000, 44_100));
        assert_eq!(h.tryb, TRYB_JOINT);
        assert_eq!(h.dlugosc(), 417);
        assert_eq!(h.side_info(), 32);
    }

    #[test]
    fn odrzuca_inne_warstwy_i_zastrzezone() {
        assert!(Naglowek::parsuj(&[0xFF, 0xFD, 0x90, 0x64]).is_none()); // Layer II
        assert!(Naglowek::parsuj(&[0xFF, 0xFB, 0xF0, 0x64]).is_none()); // bitrate 15
        assert!(Naglowek::parsuj(&[0xFF, 0xFB, 0x0C, 0x64]).is_none()); // free + częst. 3
        assert!(Naglowek::parsuj(&[0xFF, 0xEB, 0x90, 0x64]).is_none()); // wersja zastrzeżona
        assert!(Naglowek::parsuj(&[0xFF, 0xFB]).is_none());
    }

    #[test]
    fn mpeg2_dlugosc() {
        // FF F3: MPEG-2 L3; 64 kb/s (bi 8), 22,05 kHz, mono
        let h = Naglowek::parsuj(&[0xFF, 0xF3, 0x80, 0xC0]).unwrap();
        assert_eq!(h.wersja, Wersja::Mpeg2);
        assert_eq!(h.czestotliwosc, 22_050);
        assert_eq!(h.dlugosc(), 72 * 64_000 / 22_050);
        assert_eq!(h.side_info(), 9);
    }
}
