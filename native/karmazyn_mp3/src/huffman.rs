//! Dekodowanie Huffmana Layer III na drzewach zbudowanych z tablic normy
//! ([`crate::huffman_tablice`]). Zły kod (za długi) = `None`, bez paniki.

use std::sync::OnceLock;

use crate::bity::Bity;
use crate::huffman_tablice::{tablica, MAX_DLUGOSC};

/// Węzeł: dzieci dla bitu 0 i 1. Wartość >= 0 = indeks węzła,
/// ujemna = liść `-(1 + wartość)`.
struct Drzewo {
    wezly: Vec<[i32; 2]>,
}

impl Drzewo {
    fn z_tablicy(nr: usize) -> Self {
        let mut wezly = vec![[0i32; 2]];
        for &(kod, dl, x, y) in tablica(nr).unwrap_or(&[]) {
            let wartosc = ((x as i32) << 4) | y as i32;
            let mut n = 0usize;
            for i in (0..dl).rev() {
                let bit = ((kod >> i) & 1) as usize;
                if i == 0 {
                    wezly[n][bit] = -(1 + wartosc);
                } else {
                    if wezly[n][bit] <= 0 {
                        wezly.push([0, 0]);
                        let nowy = (wezly.len() - 1) as i32;
                        wezly[n][bit] = nowy;
                    }
                    n = wezly[n][bit] as usize;
                }
            }
        }
        Self { wezly }
    }

    fn dekoduj(&self, b: &mut Bity) -> Option<u8> {
        let mut n = 0usize;
        for _ in 0..MAX_DLUGOSC {
            let v = self.wezly[n][b.bit() as usize];
            if v < 0 {
                return Some((-v - 1) as u8);
            }
            if v == 0 {
                return None;
            }
            n = v as usize;
        }
        None
    }
}

const NUMERY: [usize; 17] = [1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15, 16, 24, 32, 33];

fn drzewa() -> &'static Vec<Option<Drzewo>> {
    static D: OnceLock<Vec<Option<Drzewo>>> = OnceLock::new();
    D.get_or_init(|| (0..34).map(|nr| NUMERY.contains(&nr).then(|| Drzewo::z_tablicy(nr))).collect())
}

/// Linbits tablic 16..=31 (ISO 11172-3, tabela B.7).
const LINBITS: [u32; 16] = [1, 2, 3, 4, 6, 8, 10, 13, 4, 5, 6, 7, 8, 9, 11, 13];

/// Para wartości z obszaru big_values. Tablica 0 = zera bez bitów.
/// Tablice 4 i 14 nie istnieją w normie: `None`.
pub fn para(b: &mut Bity, tab: usize) -> Option<(i32, i32)> {
    if tab == 0 {
        return Some((0, 0));
    }
    let (drzewo, linbits) = match tab {
        1..=15 => (tab, 0),
        16..=23 => (16, LINBITS[tab - 16]),
        24..=31 => (24, LINBITS[tab - 16]),
        _ => return None,
    };
    let d = drzewa()[drzewo].as_ref()?;
    let v = d.dekoduj(b)?;
    let mut x = (v >> 4) as i32;
    let mut y = (v & 15) as i32;
    if linbits > 0 && x == 15 {
        x += b.czytaj(linbits) as i32;
    }
    if x > 0 && b.bit() == 1 {
        x = -x;
    }
    if linbits > 0 && y == 15 {
        y += b.czytaj(linbits) as i32;
    }
    if y > 0 && b.bit() == 1 {
        y = -y;
    }
    Some((x, y))
}

/// Czwórka (v, w, x, y) z obszaru count1; tablica B (33) to 4 bity zanegowane.
pub fn czworka(b: &mut Bity, tablica_b: bool) -> Option<[i32; 4]> {
    let v = if tablica_b {
        (!b.czytaj(4) & 15) as u8
    } else {
        drzewa()[32].as_ref()?.dekoduj(b)?
    };
    let mut q = [((v >> 3) & 1) as i32, ((v >> 2) & 1) as i32, ((v >> 1) & 1) as i32, (v & 1) as i32];
    for x in q.iter_mut() {
        if *x != 0 && b.bit() == 1 {
            *x = -*x;
        }
    }
    Some(q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::huffman_tablice::Kod;

    /// Koduje wartości kodem z tablicy i sprawdza, że drzewo je odczytuje.
    fn zapisz(bity: &mut Vec<u8>, kod: u32, dl: u8) {
        for i in (0..dl).rev() {
            bity.push(((kod >> i) & 1) as u8);
        }
    }

    fn spakuj(bity: &[u8]) -> Vec<u8> {
        bity.chunks(8)
            .map(|c| c.iter().enumerate().fold(0u8, |a, (i, b)| a | (b << (7 - i))))
            .collect()
    }

    #[test]
    fn kazdy_kod_kazdej_tablicy_wraca() {
        for &nr in &NUMERY[..15] {
            let t: &[Kod] = tablica(nr).unwrap();
            let mut bity = Vec::new();
            // tablice 16 i 24 przez numer z linbits (16: 1 bit, 24: 4 bity)
            let lin = match nr {
                16 => 1,
                24 => 4,
                _ => 0,
            };
            for &(kod, dl, x, y) in t {
                zapisz(&mut bity, kod, dl);
                // x: linbits (zera) przy 15, znak dodatni (bit 0); potem y
                for v in [x, y] {
                    if lin > 0 && v == 15 {
                        bity.extend(std::iter::repeat_n(0, lin));
                    }
                    if v > 0 {
                        bity.push(0);
                    }
                }
            }
            let dane = spakuj(&bity);
            let mut b = Bity::new(&dane);
            for &(_, _, x, y) in t {
                assert_eq!(para(&mut b, nr), Some((x as i32, y as i32)), "tablica {nr}");
            }
        }
    }

    #[test]
    fn linbits_i_znak() {
        // tablica 16 (linbits 1): kod dla (15, 0), 1 bit linbits = 1, znak x ujemny
        let &(kod, dl, _, _) = tablica(16).unwrap().iter().find(|e| e.2 == 15 && e.3 == 0).unwrap();
        let mut bity = Vec::new();
        zapisz(&mut bity, kod, dl);
        bity.push(1); // linbits
        bity.push(1); // znak
        let dane = spakuj(&bity);
        assert_eq!(para(&mut Bity::new(&dane), 16), Some((-16, 0)));
    }

    #[test]
    fn czworki_obu_tablic() {
        // tablica B: 0000 = 1111 = v w x y wszystkie 1, potem 4 bity znaku
        let dane = spakuj(&[0, 0, 0, 0, 1, 0, 1, 0]);
        assert_eq!(czworka(&mut Bity::new(&dane), true), Some([-1, 1, -1, 1]));
        // tablica A: kod "1" = 0000 (zera, bez znaków)
        let dane = spakuj(&[1]);
        assert_eq!(czworka(&mut Bity::new(&dane), false), Some([0, 0, 0, 0]));
    }

    #[test]
    fn nieistniejace_tablice() {
        let dane = [0u8; 4];
        assert_eq!(para(&mut Bity::new(&dane), 4), None);
        assert_eq!(para(&mut Bity::new(&dane), 14), None);
        assert_eq!(para(&mut Bity::new(&dane), 0), Some((0, 0)));
    }
}
