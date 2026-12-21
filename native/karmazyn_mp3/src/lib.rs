//! Minister dekodowania MP3 KarmazynOS: własny dekoder Layer III
//! (MPEG-1, MPEG-2 i MPEG-2.5).
//!
//! Bez `unsafe`, bez obcych crate'ów (Tor B: świat składa `rustc` z własnych
//! crate'ów). Dane z normy ISO/IEC 11172-3 (tablice Huffmana B.7, okno
//! syntezy B.3) są w źródle; skrypty w `narzedzia/` je generują i sprawdzają.
//!
//! Dekoder nie zna Store ani wyjścia dźwięku: bajty wchodzą przez
//! [`Dekoder::dopisz`], ramki PCM wychodzą z [`Dekoder::ramka`]. Atomy dźwięku
//! robi z tego `karmazyn_dzwiek`.
//!
//! Złe dane (sieć, plik) nie panikują: śmieci między ramkami są pomijane,
//! zła granula daje ciszę, bufory mają limity ([`dekoder::MAX_BUFOR`]).
//!
//! Stan: MPEG-1 (32 / 44,1 / 48 kHz), MPEG-2 LSF (16 / 22,05 / 24 kHz),
//! MPEG-2.5 (8 / 11,025 / 12 kHz), mono, stereo, joint stereo (MS
//! i intensywność), bloki długie, krótkie i mieszane, CRC pomijane,
//! rezerwuar bitów, ID3v2, Xing/Info/VBRI. Jeszcze nie: format wolny,
//! przycinanie gapless z tagu LAME.

#![forbid(unsafe_code)]

mod bity;
pub mod dekoder;
mod huffman;
mod huffman_tablice;
pub mod naglowek;
mod okno_syntezy;
mod warstwa3;

pub use dekoder::{Blad, Dekoder, Ramka};

/// Cały plik zdekodowany: format, próbki i statystyka.
#[derive(Debug, Clone, Default)]
pub struct Wynik {
    pub czestotliwosc: u32,
    pub kanaly: u16,
    /// Próbki przeplatane; ramki w innym formacie niż pierwsza są pomijane.
    pub probki: Vec<i16>,
    pub ramki: u64,
    pub pominiete_bajty: u64,
    pub uszkodzone_ramki: u64,
}

/// Cały plik, podawany dekoderowi kawałkami (bufor ma limit).
pub fn dekoduj_wszystko(dane: &[u8]) -> Result<Wynik, Blad> {
    let mut d = Dekoder::new();
    let mut w = Wynik { czestotliwosc: 44_100, kanaly: 2, ..Default::default() };
    let mut fmt = None;
    let mut wez = |d: &mut Dekoder, w: &mut Wynik| -> Result<(), Blad> {
        while let Some(r) = d.ramka()? {
            w.ramki += 1;
            let f = *fmt.get_or_insert((r.czestotliwosc, r.kanaly));
            if f == (r.czestotliwosc, r.kanaly) {
                (w.czestotliwosc, w.kanaly) = f;
                w.probki.extend_from_slice(&r.probki);
            }
        }
        Ok(())
    };
    for kawalek in dane.chunks(dekoder::MAX_BUFOR / 2) {
        d.dopisz(kawalek);
        wez(&mut d, &mut w)?;
    }
    d.zakoncz();
    wez(&mut d, &mut w)?;
    w.pominiete_bajty = d.pominiete;
    w.uszkodzone_ramki = d.uszkodzone;
    Ok(w)
}
