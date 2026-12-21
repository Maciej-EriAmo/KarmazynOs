//! Wektory testowe: 1,5 s sygnału syntetycznego (tony, glissando, szum,
//! uderzenia, różne L/R), zakodowane LAME przez mpv (`narzedzia/`).
//!
//! Skróty wyjścia zapisano, gdy dekoder zgadzał się z dekoderem wzorcowym
//! (ffmpeg w mpv): joint 128 kb/s SNR 101,0 / 97,9 dB, mono 64 kb/s 99,2 dB,
//! największa różnica 1 LSB (`narzedzia/porownaj.py`). Zmiana skrótu =
//! zmiana wyjścia: trzeba powtórzyć porównanie z wzorcem i dopiero wtedy
//! przepisać skrót.

use karmazyn_mp3::{Dekoder, Ramka};

const JOINT: &[u8] = include_bytes!("dane/krotki_joint128.mp3");
const MONO: &[u8] = include_bytes!("dane/krotki_mono64.mp3");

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

fn sprawdz(dane: &[u8], kanaly: u16, skrot: u64) {
    for n in [1, 17, 4096, dane.len()] {
        let (ramki, d) = dekoduj(dane, n);
        assert_eq!(ramki.len(), 59, "kawałki {n}: ramka Xing pominięta, reszta zdekodowana");
        assert_eq!((d.pominiete, d.uszkodzone), (0, 0), "kawałki {n}");
        assert!(ramki.iter().all(|r| r.czestotliwosc == 44_100 && r.kanaly == kanaly));
        let p: Vec<i16> = ramki.iter().flat_map(|r| r.probki.iter().copied()).collect();
        assert_eq!(p.len(), 59 * 1152 * kanaly as usize);
        assert_eq!(fnv(&p), skrot, "kawałki {n}: wyjście inne niż zweryfikowane");
    }
}

#[test]
fn joint_stereo_128() {
    sprawdz(JOINT, 2, SKROT_JOINT);
}

#[test]
fn mono_64() {
    sprawdz(MONO, 1, SKROT_MONO);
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
    for _ in 0..200 {
        let mut d = JOINT.to_vec();
        for _ in 0..(los() % 40 + 1) {
            let i = (los() as usize) % d.len();
            d[i] = los() as u8;
        }
        let ciecie = (los() as usize) % d.len();
        d.truncate(ciecie.max(1));
        let (ramki, _) = dekoduj(&d, 1 + (los() as usize % 3000));
        assert!(ramki.iter().all(|r| r.probki.len() == 1152 * r.kanaly as usize));
    }
}

const SKROT_JOINT: u64 = 11_436_417_110_265_490_496;
const SKROT_MONO: u64 = 18_134_129_563_180_947_803;
