//! Wektory testowe: 1,5 s sygnału syntetycznego (tony, glissando, szum,
//! uderzenia), zakodowane LAME przez mpv (`narzedzia/`).
//!
//! Skróty wyjścia zapisano, gdy dekoder zgadzał się z dekoderem wzorcowym
//! (ffmpeg w mpv), największa różnica 1 LSB (`narzedzia/porownaj.py`):
//! MPEG-1 joint 128 kb/s SNR 101,0 / 97,9 dB, mono 64 kb/s 99,2 dB;
//! MPEG-2 22,05 kHz joint 48 kb/s 100,9 / 100,0 dB, MPEG-2.5 8 kHz 24 kb/s
//! 100,1 / 99,5 dB (`--pomin 2304`: początek LSF sprawdzony ze źródłem). Zmiana skrótu =
//! zmiana wyjścia: trzeba powtórzyć porównanie z wzorcem i dopiero wtedy
//! przepisać skrót.

use karmazyn_mp3::{Dekoder, Ramka};

const JOINT: &[u8] = include_bytes!("dane/krotki_joint128.mp3");
const MONO: &[u8] = include_bytes!("dane/krotki_mono64.mp3");
const LSF22: &[u8] = include_bytes!("dane/krotki_lsf22k_joint48.mp3");
const LSF8: &[u8] = include_bytes!("dane/krotki_lsf8k_24.mp3");

fn fnv(p: &[i16]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for s in p {
        for b in s.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

/// Kawałkami po `n` bajtów, jak z sieci.
fn dekoduj(dane: &[u8], n: usize) -> (Vec<Ramka>, Dekoder) {
    let mut d = Dekoder::new();
    let mut ramki = Vec::new();
    for k in dane.chunks(n) {
        d.dopisz(k);
        while let Some(r) = d.ramka().expect("MPEG-1") {
            ramki.push(r);
        }
    }
    d.zakoncz();
    while let Some(r) = d.ramka().expect("MPEG-1") {
        ramki.push(r);
    }
    (ramki, d)
}

fn sprawdz(dane: &[u8], czest: u32, kanaly: u16, ile_ramek: usize, skrot: u64) {
    let na_ramke = if czest >= 32_000 { 1152 } else { 576 };
    for n in [1, 17, 4096, dane.len()] {
        let (ramki, d) = dekoduj(dane, n);
        assert_eq!(ramki.len(), ile_ramek, "kawałki {n}: ramka Info pominięta, reszta zdekodowana");
        assert_eq!((d.pominiete, d.uszkodzone), (0, 0), "kawałki {n}");
        assert!(ramki.iter().all(|r| r.czestotliwosc == czest && r.kanaly == kanaly));
        let p: Vec<i16> = ramki.iter().flat_map(|r| r.probki.iter().copied()).collect();
        assert_eq!(p.len(), ile_ramek * na_ramke * kanaly as usize);
        assert_eq!(fnv(&p), skrot, "kawałki {n}: wyjście inne niż zweryfikowane");
    }
}

#[test]
fn joint_stereo_128() {
    sprawdz(JOINT, 44_100, 2, 59, SKROT_JOINT);
}

#[test]
fn mono_64() {
    sprawdz(MONO, 44_100, 1, 59, SKROT_MONO);
}

#[test]
fn mpeg2_22050_joint_48() {
    sprawdz(LSF22, 22_050, 2, 60, SKROT_LSF22);
}

#[test]
fn mpeg25_8000_24() {
    sprawdz(LSF8, 8_000, 2, 23, SKROT_LSF8);
}

/// Uszkodzone dane z sieci: losowe bajty w prawdziwym strumieniu i ucięcia.
/// Dekoder nie panikuje, a ramki mają zawsze pełną długość.
#[test]
fn uszkodzenia_nie_panikuja() {
    let mut x: u64 = 0x5eed;
    let mut los = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for proba in 0..200 {
        let mut d = [JOINT, LSF22, LSF8][proba % 3].to_vec();
        for _ in 0..(los() % 40 + 1) {
            let i = (los() as usize) % d.len();
            d[i] = los() as u8;
        }
        let ciecie = (los() as usize) % d.len();
        d.truncate(ciecie.max(1));
        let (ramki, _) = dekoduj(&d, 1 + (los() as usize % 3000));
        assert!(ramki.iter().all(|r| {
            let na_ramke = if r.czestotliwosc >= 32_000 { 1152 } else { 576 };
            r.probki.len() == na_ramke * r.kanaly as usize
        }));
    }
}

const SKROT_JOINT: u64 = 11_436_417_110_265_490_496;
const SKROT_MONO: u64 = 18_134_129_563_180_947_803;
const SKROT_LSF22: u64 = 8_383_530_556_544_435_169;
const SKROT_LSF8: u64 = 2_676_306_870_582_983_159;
