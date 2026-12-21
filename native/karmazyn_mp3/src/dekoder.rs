//! Dekoder strumieniowy: bajty wchodzą kawałkami (plik, sieć), ramki PCM
//! wychodzą po jednej. Synchronizacja po nagłówku potwierdzonym następną
//! ramką, pominięcie ID3v2 i ramki Xing/Info/VBRI, rezerwuar bitów.
//!
//! Limity (SECURITY_POLICY §5 pkt 6): bufor wejścia najwyżej
//! [`MAX_BUFOR`] bajtów (nadmiar starszych bajtów jest odrzucany), rezerwuar
//! [`MAX_REZERWUAR`], znacznik ID3 pomijany bez alokacji.

use crate::bity::Bity;
use crate::naglowek::{Naglowek, Wersja};
use crate::warstwa3::{self, Skale};

/// Najwięcej niezdekodowanych bajtów w buforze (kilka ramek 320 kb/s).
pub const MAX_BUFOR: usize = 64 * 1024;
/// main_data_begin ma 9 bitów (≤ 511 B wstecz); trzymamy z zapasem.
pub const MAX_REZERWUAR: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ramka {
    pub czestotliwosc: u32,
    pub kanaly: u16,
    /// Próbki przeplatane (L, R, L, R…): na kanał 1152 (MPEG-1) albo 576
    /// (MPEG-2/2.5).
    pub probki: Vec<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blad {
    /// Zarezerwowane dla formatów spoza dekodera. Dziś nieużywane: format
    /// wolny (bitrate 0) jest pomijany jak śmieci.
    Nieobslugiwane(String),
}

impl std::fmt::Display for Blad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Blad::Nieobslugiwane(s) => write!(f, "mp3: nieobsługiwane: {s}"),
        }
    }
}

struct StanKanalu {
    nakladka: [[f32; 18]; 32],
    v: Box<[f32; 1024]>,
}

impl StanKanalu {
    fn new() -> Self {
        Self { nakladka: [[0.0; 18]; 32], v: Box::new([0.0; 1024]) }
    }
}

pub struct Dekoder {
    bufor: Vec<u8>,
    /// Bajtów ID3v2 jeszcze do pominięcia.
    id3: usize,
    rezerwuar: Vec<u8>,
    kanaly: [StanKanalu; 2],
    /// Pierwsza ramka strumienia: może być nagłówkiem Xing/Info.
    pierwsza: bool,
    koniec: bool,
    /// Pominięte bajty śmieci (do diagnostyki).
    pub pominiete: u64,
    /// Ramki zdekodowane z ciszą, bo brakowało rezerwuaru albo dane były złe.
    pub uszkodzone: u64,
}

impl Default for Dekoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Dekoder {
    pub fn new() -> Self {
        Self {
            bufor: Vec::new(),
            id3: 0,
            rezerwuar: Vec::new(),
            kanaly: [StanKanalu::new(), StanKanalu::new()],
            pierwsza: true,
            koniec: false,
            pominiete: 0,
            uszkodzone: 0,
        }
    }

    /// Dokłada bajty strumienia. Przy przepełnieniu odrzuca najstarsze.
    pub fn dopisz(&mut self, dane: &[u8]) {
        let mut dane = dane;
        if self.id3 > 0 {
            let n = self.id3.min(dane.len());
            self.id3 -= n;
            dane = &dane[n..];
        }
        self.bufor.extend_from_slice(dane);
        if self.bufor.len() > MAX_BUFOR {
            let nadmiar = self.bufor.len() - MAX_BUFOR;
            self.bufor.drain(..nadmiar);
            self.pominiete += nadmiar as u64;
        }
    }

    /// Koniec danych: ostatnia ramka nie musi mieć następnej za sobą.
    pub fn zakoncz(&mut self) {
        self.koniec = true;
    }

    /// Następna ramka PCM albo `Ok(None)`, gdy trzeba więcej bajtów.
    pub fn ramka(&mut self) -> Result<Option<Ramka>, Blad> {
        loop {
            let Some((h, dl)) = self.synchronizuj() else {
                return Ok(None);
            };
            let ramka: Vec<u8> = self.bufor.drain(..dl).collect();
            let pierwsza = std::mem::replace(&mut self.pierwsza, false);
            if pierwsza && naglowek_vbr(&h, &ramka) {
                continue;
            }
            return Ok(Some(self.dekoduj(&h, &ramka)));
        }
    }

    /// Szuka nagłówka. Zwraca go, gdy cała ramka jest w buforze i (poza
    /// końcem danych) za nią stoi zgodny nagłówek.
    fn synchronizuj(&mut self) -> Option<(Naglowek, usize)> {
        let mut i = 0;
        let wynik = loop {
            if i + 4 > self.bufor.len() {
                break None;
            }
            if self.bufor[i..].starts_with(b"ID3") {
                if i + 10 > self.bufor.len() {
                    break None;
                }
                let r = &self.bufor[i + 6..i + 10];
                if r.iter().all(|b| b & 0x80 == 0) {
                    let rozmiar = ((r[0] as usize) << 21) | ((r[1] as usize) << 14) | ((r[2] as usize) << 7) | r[3] as usize;
                    let stopka = if self.bufor[i + 5] & 0x10 != 0 { 10 } else { 0 };
                    let calosc = 10 + rozmiar + stopka;
                    let mam = (self.bufor.len() - i).min(calosc);
                    self.bufor.drain(i..i + mam);
                    self.id3 = calosc - mam;
                    continue;
                }
            }
            if let Some(h) = Naglowek::parsuj(&self.bufor[i..]) {
                let dl = h.dlugosc();
                if dl > 4 + h.side_info() {
                    if i + dl + 4 <= self.bufor.len() {
                        if Naglowek::parsuj(&self.bufor[i + dl..]).is_some_and(|n| n.zgodny(&h)) {
                            break Some((h, dl));
                        }
                    } else if self.koniec && i + dl <= self.bufor.len() {
                        break Some((h, dl));
                    } else {
                        break None; // czekamy na resztę ramki
                    }
                }
            }
            i += 1;
        };
        if i > 0 {
            let n = i.min(self.bufor.len());
            self.bufor.drain(..n);
            self.pominiete += n as u64;
        }
        wynik
    }

    fn dekoduj(&mut self, h: &Naglowek, ramka: &[u8]) -> Ramka {
        let kanaly = h.kanaly();
        let start_si = 4 + if h.crc { 2 } else { 0 };
        let mut b = Bity::new(&ramka[start_si..]);
        let mpeg1 = h.wersja == Wersja::Mpeg1;
        let si = if mpeg1 {
            warstwa3::side_info_mpeg1(&mut b, kanaly)
        } else {
            warstwa3::side_info_lsf(&mut b, kanaly)
        };
        let dane = &ramka[(start_si + h.side_info()).min(ramka.len())..];

        let granul = if mpeg1 { 2 } else { 1 };
        let mut probki = vec![0i16; 576 * granul * kanaly];
        let mdb = si.main_data_begin;
        let gotowe = mdb <= self.rezerwuar.len();
        if gotowe {
            let mut glowne = self.rezerwuar[self.rezerwuar.len() - mdb..].to_vec();
            glowne.extend_from_slice(dane);
            if !self.granule(h, &si, &glowne, &mut probki) {
                self.uszkodzone += 1;
            }
        } else {
            // początek strumienia w środku rezerwuaru: cisza, ale stan dalej
            self.uszkodzone += 1;
        }
        self.rezerwuar.extend_from_slice(dane);
        if self.rezerwuar.len() > MAX_REZERWUAR {
            let n = self.rezerwuar.len() - MAX_REZERWUAR;
            self.rezerwuar.drain(..n);
        }
        Ramka { czestotliwosc: h.czestotliwosc, kanaly: kanaly as u16, probki }
    }

    /// Granule (2 w MPEG-1, 1 w LSF) po 576 próbek na kanał. `false` =
    /// któraś była zła (cisza).
    fn granule(&mut self, h: &Naglowek, si: &warstwa3::SideInfo, glowne: &[u8], probki: &mut [i16]) -> bool {
        let kanaly = h.kanaly();
        let ic = h.indeks_czest;
        let mut b = Bity::new(glowne);
        let mut skale = [Skale::default(); 2];
        let mut dobre = true;
        let mpeg1 = h.wersja == Wersja::Mpeg1;
        let intens = h.tryb == crate::naglowek::TRYB_JOINT && h.tryb_ext & 1 != 0;
        for gr in 0..if mpeg1 { 2 } else { 1 } {
            let mut xr = [[0f32; 576]; 2];
            let mut is = [0i32; 576];
            let mut ok = [true; 2];
            for ch in 0..kanaly {
                let g = &si.gr[gr][ch];
                let start = b.poz();
                let koniec = start + g.part2_3 as usize;
                if g.zla || koniec > b.dlugosc() {
                    ok[ch] = false;
                    b.ustaw(koniec);
                    continue;
                }
                if mpeg1 {
                    warstwa3::skale_mpeg1(&mut b, g, gr, &si.scfsi[ch], &mut skale[ch]);
                } else {
                    warstwa3::skale_lsf(&mut b, g, intens && ch == 1, &mut skale[ch]);
                }
                if b.poz() > koniec || warstwa3::huffman_granuli(&mut b, g, ic, koniec, &mut is).is_none() {
                    ok[ch] = false;
                    b.ustaw(koniec);
                    continue;
                }
                warstwa3::rekwantyzuj(g, &skale[ch], ic, &is, &mut xr[ch]);
            }
            if !ok.iter().take(kanaly).all(|x| *x) {
                dobre = false;
                xr = [[0f32; 576]; 2];
            }
            if kanaly == 2 {
                warstwa3::stereo(h, &si.gr[gr], &skale[1], &mut xr);
            }
            for ch in 0..kanaly {
                let g = &si.gr[gr][ch];
                let x = &mut xr[ch];
                warstwa3::przestaw(g, ic, x);
                warstwa3::antyaliasing(g, x);
                let st = &mut self.kanaly[ch];
                warstwa3::hybryda(g, x, &mut st.nakladka);
                let mut pcm = [0f32; 576];
                warstwa3::synteza(x, &mut st.v, &mut pcm);
                for (i, p) in pcm.iter().enumerate() {
                    let s = (p * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
                    probki[(gr * 576 + i) * kanaly + ch] = s;
                }
            }
        }
        dobre
    }
}

/// Pierwsza ramka z nagłówkiem Xing/Info (LAME) albo VBRI (Fraunhofer):
/// to metadane, nie dźwięk.
fn naglowek_vbr(h: &Naglowek, ramka: &[u8]) -> bool {
    let po_si = 4 + if h.crc { 2 } else { 0 } + h.side_info();
    let tag = |o: usize| ramka.get(o..o + 4);
    matches!(tag(po_si), Some(b"Xing") | Some(b"Info")) || tag(36) == Some(b"VBRI")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smieci_nie_panikuja() {
        let mut d = Dekoder::new();
        let mut x: u32 = 12345;
        let mut dane = Vec::new();
        for _ in 0..200_000 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            dane.push((x >> 16) as u8);
        }
        for kawalek in dane.chunks(1000) {
            d.dopisz(kawalek);
            while let Ok(Some(_)) = d.ramka() {}
        }
        d.zakoncz();
        while let Ok(Some(_)) = d.ramka() {}
    }

    #[test]
    fn ramki_z_losowa_trescia_nie_panikuja() {
        // poprawne nagłówki MPEG-1 128 kb/s, reszta losowa: każda ścieżka
        // dekodera dostaje śmieci (side info, skale, Huffman, stereo)
        let mut x: u32 = 7;
        let mut dane = Vec::new();
        for n in 0..300 {
            let pad = (n % 3 == 0) as usize;
            let tryb = [0x64u8, 0x44, 0x04, 0xC4][n % 4];
            dane.extend_from_slice(&[0xFF, 0xFB, 0x90 | ((pad as u8) << 1), tryb]);
            for _ in 0..417 + pad - 4 {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                dane.push((x >> 16) as u8);
            }
        }
        // kawałkami jak z sieci (bufor ma limit MAX_BUFOR)
        let mut d = Dekoder::new();
        let mut ile = 0;
        for kawalek in dane.chunks(4096) {
            d.dopisz(kawalek);
            while let Some(r) = d.ramka().unwrap() {
                assert_eq!(r.probki.len(), 1152 * r.kanaly as usize);
                ile += 1;
            }
        }
        d.zakoncz();
        loop {
            match d.ramka() {
                Ok(Some(r)) => {
                    assert_eq!(r.probki.len(), 1152 * r.kanaly as usize);
                    ile += 1;
                }
                Ok(None) => break,
                Err(e) => panic!("po {ile} ramkach: {e:?}, pominięte {}, bufor {}", d.pominiete, d.bufor.len()),
            }
        }
        assert_eq!(ile, 300, "pominięte {}, bufor {}", d.pominiete, d.bufor.len());
        assert_eq!(d.pominiete, 0);
    }

    #[test]
    fn bufor_ma_limit() {
        let mut d = Dekoder::new();
        d.dopisz(&vec![0u8; MAX_BUFOR + 1000]);
        assert_eq!(d.bufor.len(), MAX_BUFOR);
        assert_eq!(d.pominiete, 1000);
    }

    #[test]
    fn id3_jest_pomijany_takze_w_kawalkach() {
        let mut d = Dekoder::new();
        // ID3v2.4, rozmiar 300 (syncsafe 0x00 0x00 0x02 0x2C)
        let mut tag = b"ID3\x04\x00\x00\x00\x00\x02\x2C".to_vec();
        tag.extend(std::iter::repeat_n(0xFFu8, 300)); // 0xFF w tagu nie myli synchronizacji
        d.dopisz(&tag[..50]);
        assert_eq!(d.ramka(), Ok(None));
        d.dopisz(&tag[50..]);
        assert_eq!(d.ramka(), Ok(None));
        assert_eq!(d.id3, 0);
        assert!(d.bufor.is_empty());
    }

    #[test]
    fn mpeg2_puste_ramki_to_cisza() {
        let mut dane = Vec::new();
        for _ in 0..3 {
            dane.extend_from_slice(&[0xFF, 0xF3, 0x80, 0xC0]);
            dane.extend(std::iter::repeat_n(0u8, 72 * 64_000 / 22_050 - 4));
        }
        let mut d = Dekoder::new();
        d.dopisz(&dane);
        d.zakoncz();
        let mut ile = 0;
        while let Some(r) = d.ramka().unwrap() {
            assert_eq!((r.czestotliwosc, r.kanaly, r.probki.len()), (22_050, 1, 576));
            assert!(r.probki.iter().all(|s| *s == 0));
            ile += 1;
        }
        assert_eq!(ile, 3);
    }

    #[test]
    fn lsf_z_losowa_trescia_nie_panikuje() {
        // MPEG-2 22,05 kHz 64 kb/s i MPEG-2.5 8 kHz 16 kb/s, różne tryby
        let mut x: u32 = 99;
        let mut dane = Vec::new();
        for n in 0..400 {
            let (b1, b2, dl) = if n % 2 == 0 { (0xF3u8, 0x80u8, 208) } else { (0xE3, 0x28, 144) };
            dane.extend_from_slice(&[0xFF, b1, b2, [0x64u8, 0x54, 0x04, 0xC4][n % 4]]);
            for _ in 0..dl - 4 {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                dane.push((x >> 16) as u8);
            }
        }
        let mut d = Dekoder::new();
        for kawalek in dane.chunks(3000) {
            d.dopisz(kawalek);
            while let Ok(Some(r)) = d.ramka() {
                assert_eq!(r.probki.len(), 576 * r.kanaly as usize);
            }
        }
    }
}
