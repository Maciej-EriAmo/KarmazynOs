//! Layer III, MPEG-1 (ISO/IEC 11172-3 §2.4.3.4) i MPEG-2/2.5 LSF
//! (ISO/IEC 13818-3 §2.4.3.2, MPEG-2.5 jako rozszerzenie 8–12 kHz):
//! informacja poboczna, czynniki skali, Huffman, rekwantyzacja, stereo,
//! przestawienie bloków krótkich, antyaliasing, IMDCT, inwersja
//! częstotliwości, synteza podpasm.
//!
//! Zasada: złe dane nie panikują. Granula, której nie da się odczytać
//! (zła tablica, przekroczona długość), daje ciszę; stan filtrów zostaje.

// Pętle z indeksami odpowiadają wzorom normy (i, k, sb, sfb, w).
#![allow(clippy::needless_range_loop)]

use std::f32::consts::PI;
use std::sync::OnceLock;

use crate::bity::Bity;
use crate::huffman;
use crate::naglowek::{Naglowek, TRYB_JOINT};
use crate::okno_syntezy::D_KROKI;

/// Granice pasm czynników skali, indeks = `Naglowek::indeks_czest`:
/// MPEG-1 44,1 / 48 / 32 kHz (ISO 11172-3 tabela B.8), MPEG-2 22,05 / 24 /
/// 16 kHz (ISO 13818-3 tabela B.2), MPEG-2.5 11,025 / 12 / 8 kHz.
/// Tablice LSF sprawdzone porównaniem z dekoderem wzorcowym (README).
const PASMA_L: [[usize; 23]; 9] = [
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342, 418, 576],
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 42, 50, 60, 72, 88, 106, 128, 156, 190, 230, 276, 330, 384, 576],
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 54, 66, 82, 102, 126, 156, 194, 240, 296, 364, 448, 550, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 114, 136, 162, 194, 232, 278, 332, 394, 464, 540, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 12, 24, 36, 48, 60, 72, 88, 108, 132, 160, 192, 232, 280, 336, 400, 476, 566, 568, 570, 572, 574, 576],
];
const PASMA_S: [[usize; 14]; 9] = [
    [0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192],
    [0, 4, 8, 12, 16, 22, 28, 38, 50, 64, 80, 100, 126, 192],
    [0, 4, 8, 12, 16, 22, 30, 42, 58, 78, 104, 138, 180, 192],
    [0, 4, 8, 12, 18, 24, 32, 42, 56, 74, 100, 132, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 136, 180, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 8, 16, 24, 36, 52, 72, 96, 124, 160, 162, 164, 166, 192],
];
/// LSF: liczba czynników skali w czterech partycjach (ISO 13818-3 tabela
/// B.4): [tablica slen][blok: długi, krótki, mieszany][partycja].
const NR_SFB: [[[usize; 4]; 3]; 6] = [
    [[6, 5, 5, 5], [9, 9, 9, 9], [6, 9, 9, 9]],
    [[6, 5, 7, 3], [9, 9, 12, 6], [6, 9, 12, 6]],
    [[11, 10, 0, 0], [18, 18, 0, 0], [15, 18, 0, 0]],
    [[7, 7, 7, 0], [12, 12, 12, 0], [6, 15, 12, 0]],
    [[6, 6, 6, 3], [12, 9, 9, 6], [6, 12, 9, 6]],
    [[8, 8, 5, 0], [15, 12, 9, 0], [6, 18, 9, 0]],
];
/// scalefac_compress → (slen1, slen2), ISO tabela §2.4.2.7.
const SLEN: [(u32, u32); 16] = [
    (0, 0), (0, 1), (0, 2), (0, 3), (3, 0), (1, 1), (1, 2), (1, 3),
    (2, 1), (2, 2), (2, 3), (3, 1), (3, 2), (3, 3), (4, 2), (4, 3),
];
/// Preemfaza (preflag), ISO tabela B.6.
const PRETAB: [u8; 22] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0];
/// Współczynniki antyaliasingu c_i, ISO tabela B.9.
const CI: [f32; 8] = [-0.6, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037];

#[derive(Debug, Clone, Copy, Default)]
pub struct Granula {
    pub part2_3: u32,
    pub big_values: u32,
    pub global_gain: u32,
    pub scalefac_compress: u32,
    pub wsf: bool,
    pub block_type: u8,
    pub mixed: bool,
    pub table_select: [u8; 3],
    pub subblock_gain: [u32; 3],
    pub region0: u32,
    pub region1: u32,
    pub preflag: bool,
    pub scalefac_scale: bool,
    pub count1_b: bool,
    /// Zakazana kombinacja (okno przełączane z block_type 0): granula = cisza.
    pub zla: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SideInfo {
    pub main_data_begin: usize,
    pub scfsi: [[bool; 4]; 2],
    pub gr: [[Granula; 2]; 2],
}

/// Informacja poboczna LSF (MPEG-2/2.5): jedna granula, bez scfsi,
/// scalefac_compress ma 9 bitów, preflag wynika z czynników skali.
pub fn side_info_lsf(b: &mut Bity, kanaly: usize) -> SideInfo {
    let mut si = SideInfo { main_data_begin: b.czytaj(8) as usize, ..Default::default() };
    b.czytaj(if kanaly == 1 { 1 } else { 2 });
    for ch in 0..kanaly {
        let g = &mut si.gr[0][ch];
        g.part2_3 = b.czytaj(12);
        g.big_values = b.czytaj(9);
        g.global_gain = b.czytaj(8);
        g.scalefac_compress = b.czytaj(9);
        g.wsf = b.bit() == 1;
        if g.wsf {
            g.block_type = b.czytaj(2) as u8;
            g.mixed = b.bit() == 1;
            g.table_select[0] = b.czytaj(5) as u8;
            g.table_select[1] = b.czytaj(5) as u8;
            for w in 0..3 {
                g.subblock_gain[w] = b.czytaj(3);
            }
            g.zla = g.block_type == 0;
            g.region0 = if g.block_type == 2 && !g.mixed { 8 } else { 7 };
            g.region1 = 20 - g.region0;
        } else {
            for t in 0..3 {
                g.table_select[t] = b.czytaj(5) as u8;
            }
            g.region0 = b.czytaj(4);
            g.region1 = b.czytaj(3);
        }
        g.scalefac_scale = b.bit() == 1;
        g.count1_b = b.bit() == 1;
        if g.big_values > 288 {
            g.zla = true;
        }
    }
    si
}

pub fn side_info_mpeg1(b: &mut Bity, kanaly: usize) -> SideInfo {
    let mut si = SideInfo { main_data_begin: b.czytaj(9) as usize, ..Default::default() };
    b.czytaj(if kanaly == 1 { 5 } else { 3 });
    for ch in 0..kanaly {
        for band in 0..4 {
            si.scfsi[ch][band] = b.bit() == 1;
        }
    }
    for gr in 0..2 {
        for ch in 0..kanaly {
            let g = &mut si.gr[gr][ch];
            g.part2_3 = b.czytaj(12);
            g.big_values = b.czytaj(9);
            g.global_gain = b.czytaj(8);
            g.scalefac_compress = b.czytaj(4);
            g.wsf = b.bit() == 1;
            if g.wsf {
                g.block_type = b.czytaj(2) as u8;
                g.mixed = b.bit() == 1;
                g.table_select[0] = b.czytaj(5) as u8;
                g.table_select[1] = b.czytaj(5) as u8;
                for w in 0..3 {
                    g.subblock_gain[w] = b.czytaj(3);
                }
                g.zla = g.block_type == 0;
                g.region0 = if g.block_type == 2 && !g.mixed { 8 } else { 7 };
                g.region1 = 20 - g.region0;
            } else {
                for t in 0..3 {
                    g.table_select[t] = b.czytaj(5) as u8;
                }
                g.region0 = b.czytaj(4);
                g.region1 = b.czytaj(3);
            }
            g.preflag = b.bit() == 1;
            g.scalefac_scale = b.bit() == 1;
            g.count1_b = b.bit() == 1;
            if g.big_values > 288 {
                g.zla = true;
            }
        }
    }
    si
}

/// Czynniki skali jednego kanału: długie (22 pasma) i krótkie (13 × 3 okna).
#[derive(Debug, Clone, Copy, Default)]
pub struct Skale {
    pub l: [u8; 22],
    pub s: [[u8; 3]; 13],
    /// LSF: preflag wynika z scalefac_compress (≥ 500).
    pub preflag: bool,
    /// LSF, prawy kanał z intensywnością: niedozwolona pozycja (2^slen − 1)
    /// dla każdego pasma i bit intensity_scale.
    pub zly_l: [u8; 22],
    pub zly_s: [[u8; 3]; 13],
    pub is_skala: u8,
}

/// Czynniki skali LSF (ISO 13818-3 §2.4.3.2). `intensywnosc` = prawy kanał
/// w ramce z intensity stereo (inny podział scalefac_compress).
pub fn skale_lsf(b: &mut Bity, g: &Granula, intensywnosc: bool, sk: &mut Skale) {
    *sk = Skale::default();
    let blok = match (g.wsf && g.block_type == 2, g.mixed) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 2,
    };
    let sfc = g.scalefac_compress;
    let (slen, tab, pre) = if !intensywnosc {
        if sfc < 400 {
            ([(sfc >> 4) / 5, (sfc >> 4) % 5, (sfc & 15) >> 2, sfc & 3], 0, false)
        } else if sfc < 500 {
            let s = sfc - 400;
            ([(s >> 2) / 5, (s >> 2) % 5, s & 3, 0], 1, false)
        } else {
            let s = sfc - 500;
            ([s / 3, s % 3, 0, 0], 2, true)
        }
    } else {
        let s = sfc >> 1;
        if s < 180 {
            ([s / 36, (s % 36) / 6, (s % 36) % 6, 0], 3, false)
        } else if s < 244 {
            let s = s - 180;
            ([(s & 63) >> 4, (s & 15) >> 2, s & 3, 0], 4, false)
        } else {
            let s = s - 244;
            ([s / 3, s % 3, 0, 0], 5, false)
        }
    };
    sk.preflag = pre;
    sk.is_skala = (sfc & 1) as u8;
    let mut k = 0usize;
    for (part, &n) in NR_SFB[tab][blok].iter().enumerate() {
        let bity = slen[part].min(15);
        let zly = ((1u32 << bity) - 1).min(255) as u8;
        for _ in 0..n {
            let v = b.czytaj(bity) as u8;
            match blok {
                0 if k < 22 => (sk.l[k], sk.zly_l[k]) = (v, zly),
                1 if k / 3 < 13 => (sk.s[k / 3][k % 3], sk.zly_s[k / 3][k % 3]) = (v, zly),
                2 if k < 6 => (sk.l[k], sk.zly_l[k]) = (v, zly),
                2 if 3 + (k - 6) / 3 < 13 => {
                    let (sfb, w) = (3 + (k - 6) / 3, (k - 6) % 3);
                    (sk.s[sfb][w], sk.zly_s[sfb][w]) = (v, zly);
                }
                _ => {}
            }
            k += 1;
        }
    }
}

pub fn skale_mpeg1(b: &mut Bity, g: &Granula, gr: usize, scfsi: &[bool; 4], sk: &mut Skale) {
    let (s1, s2) = SLEN[g.scalefac_compress as usize & 15];
    if g.wsf && g.block_type == 2 {
        if g.mixed {
            for sfb in 0..8 {
                sk.l[sfb] = b.czytaj(s1) as u8;
            }
            for sfb in 3..12 {
                let n = if sfb < 6 { s1 } else { s2 };
                for w in 0..3 {
                    sk.s[sfb][w] = b.czytaj(n) as u8;
                }
            }
        } else {
            for sfb in 0..12 {
                let n = if sfb < 6 { s1 } else { s2 };
                for w in 0..3 {
                    sk.s[sfb][w] = b.czytaj(n) as u8;
                }
            }
        }
        sk.s[12] = [0; 3];
    } else {
        const GRUPY: [(usize, usize); 4] = [(0, 6), (6, 11), (11, 16), (16, 21)];
        for (i, &(a, z)) in GRUPY.iter().enumerate() {
            if gr == 1 && scfsi[i] {
                continue; // te same co w granuli 0
            }
            let n = if i < 2 { s1 } else { s2 };
            for sfb in a..z {
                sk.l[sfb] = b.czytaj(n) as u8;
            }
        }
        sk.l[21] = 0;
    }
}

/// Granice regionów big_values (w liniach). Bloki krótkie: region 0 to
/// trzy pierwsze pasma krótkie we wszystkich oknach (3·s[3]); dekoder ISO
/// wpisuje tu 36, co jest prawdą wszędzie poza 8 kHz (MPEG-2.5: 72).
fn regiony(g: &Granula, ic: usize) -> (usize, usize) {
    if g.wsf {
        let r1 = if g.block_type == 2 && !g.mixed { PASMA_S[ic][3] * 3 } else { PASMA_L[ic][8] };
        (r1, 576)
    } else {
        let r1 = PASMA_L[ic][((g.region0 + 1) as usize).min(22)];
        let r2 = PASMA_L[ic][((g.region0 + g.region1 + 2) as usize).min(22)];
        (r1, r2)
    }
}

/// Linie kwantowane z Huffmana; czyta do bitu `koniec` i ustawia tam pozycję.
/// `None` = zły kod albo nieistniejąca tablica.
pub fn huffman_granuli(b: &mut Bity, g: &Granula, ic: usize, koniec: usize, is: &mut [i32; 576]) -> Option<()> {
    *is = [0; 576];
    let big = (g.big_values as usize * 2).min(576);
    let (r1, r2) = regiony(g, ic);
    let mut i = 0;
    while i < big {
        let tab = if i < r1 {
            g.table_select[0]
        } else if i < r2 {
            g.table_select[1]
        } else {
            g.table_select[2]
        };
        let (x, y) = huffman::para(b, tab as usize)?;
        is[i] = x;
        is[i + 1] = y;
        i += 2;
        if b.poz() > koniec {
            return None;
        }
    }
    while i + 4 <= 576 && b.poz() < koniec {
        let q = huffman::czworka(b, g.count1_b)?;
        if b.poz() > koniec {
            break; // ostatnia czwórka wyszła za granulę: odrzucona (ISO)
        }
        is[i..i + 4].copy_from_slice(&q);
        i += 4;
    }
    b.ustaw(koniec);
    Some(())
}

pub struct Tablice {
    pow43: Vec<f32>,
    cs: [f32; 8],
    ca: [f32; 8],
    /// IMDCT długie: cos(π/72 · (2i + 1 + 18)(2k + 1)), [36][18].
    imdct_l: Vec<[f32; 18]>,
    /// IMDCT krótkie: cos(π/24 · (2i + 1 + 6)(2k + 1)), [12][6].
    imdct_s: [[f32; 6]; 12],
    /// Okna dla block_type 0, 1, 3 (indeks = typ) i krótkie (12).
    okna: [[f32; 36]; 4],
    okno_s: [f32; 12],
    /// Macierz syntezy N[i][k] = cos((16 + i)(2k + 1)π/64), [64][32].
    n: Vec<[f32; 32]>,
    d: [f32; 512],
}

pub fn tablice() -> &'static Tablice {
    static T: OnceLock<Tablice> = OnceLock::new();
    T.get_or_init(|| {
        let pow43 = (0..8207).map(|i| (i as f64).powf(4.0 / 3.0) as f32).collect();
        let mut cs = [0f32; 8];
        let mut ca = [0f32; 8];
        for i in 0..8 {
            let c = CI[i] as f64;
            let s = (1.0 + c * c).sqrt();
            cs[i] = (1.0 / s) as f32;
            ca[i] = (c / s) as f32;
        }
        let pi = std::f64::consts::PI;
        let imdct_l = (0..36)
            .map(|i| {
                let mut r = [0f32; 18];
                for (k, v) in r.iter_mut().enumerate() {
                    *v = (pi / 72.0 * ((2 * i + 1 + 18) * (2 * k + 1)) as f64).cos() as f32;
                }
                r
            })
            .collect();
        let mut imdct_s = [[0f32; 6]; 12];
        for (i, wiersz) in imdct_s.iter_mut().enumerate() {
            for (k, v) in wiersz.iter_mut().enumerate() {
                *v = (pi / 24.0 * ((2 * i + 1 + 6) * (2 * k + 1)) as f64).cos() as f32;
            }
        }
        let sin36 = |i: usize| (pi / 36.0 * (i as f64 + 0.5)).sin() as f32;
        let sin12 = |i: usize| (pi / 12.0 * (i as f64 + 0.5)).sin() as f32;
        let mut okna = [[0f32; 36]; 4];
        for i in 0..36 {
            okna[0][i] = sin36(i);
        }
        // start (1)
        for i in 0..18 {
            okna[1][i] = sin36(i);
        }
        for i in 18..24 {
            okna[1][i] = 1.0;
        }
        for i in 24..30 {
            okna[1][i] = sin12(i - 18);
        }
        // stop (3)
        for i in 6..12 {
            okna[3][i] = sin12(i - 6);
        }
        for i in 12..18 {
            okna[3][i] = 1.0;
        }
        for i in 18..36 {
            okna[3][i] = sin36(i);
        }
        let mut okno_s = [0f32; 12];
        for (i, v) in okno_s.iter_mut().enumerate() {
            *v = sin12(i);
        }
        let n = (0..64)
            .map(|i| {
                let mut r = [0f32; 32];
                for (k, v) in r.iter_mut().enumerate() {
                    *v = (((16 + i) * (2 * k + 1)) as f64 * pi / 64.0).cos() as f32;
                }
                r
            })
            .collect();
        let mut d = [0f32; 512];
        for (i, v) in d.iter_mut().enumerate() {
            *v = D_KROKI[i] as f32 / 65536.0;
        }
        Tablice { pow43, cs, ca, imdct_l, imdct_s, okna, okno_s, n, d }
    })
}

/// 2^(q/4) dokładnie i tak samo na każdej platformie (bez libm): część
/// całkowita przez `powi`, reszta z czterech stałych.
fn cwierc_potega(q: i32) -> f32 {
    const R: [f64; 4] = [1.0, 1.189_207_115_002_721, std::f64::consts::SQRT_2, 1.681_792_830_507_429];
    (2f64.powi(q.div_euclid(4)) * R[q.rem_euclid(4) as usize]) as f32
}

fn pow43(t: &Tablice, v: i32) -> f32 {
    let a = v.unsigned_abs() as usize;
    let m = t.pow43.get(a).copied().unwrap_or_else(|| (a as f32).powf(4.0 / 3.0));
    if v < 0 {
        -m
    } else {
        m
    }
}

/// Rekwantyzacja (ISO §2.4.3.4.7): is → xr.
pub fn rekwantyzuj(g: &Granula, sk: &Skale, ic: usize, is: &[i32; 576], xr: &mut [f32; 576]) {
    let t = tablice();
    // wykładniki w ćwiartkach: 2^((gg-210)/4) · 2^(-mnożnik·sf), mnożnik 0,5 albo 1
    let cwierci_sf = if g.scalefac_scale { 4 } else { 2 };
    let baza = g.global_gain as i32 - 210;
    let dlugie = |xr: &mut [f32; 576], do_pasma: usize| {
        for sfb in 0..do_pasma {
            let pre = if g.preflag || sk.preflag { PRETAB[sfb] } else { 0 };
            let q = baza - cwierci_sf * (sk.l[sfb] as i32 + pre as i32);
            let skala = cwierc_potega(q);
            for i in PASMA_L[ic][sfb]..PASMA_L[ic][sfb + 1] {
                xr[i] = pow43(t, is[i]) * skala;
            }
        }
    };
    let krotkie = |xr: &mut [f32; 576], od_pasma: usize| {
        for sfb in od_pasma..13 {
            let start = PASMA_S[ic][sfb] * 3;
            let szer = PASMA_S[ic][sfb + 1] - PASMA_S[ic][sfb];
            for w in 0..3 {
                let q = baza - 8 * g.subblock_gain[w] as i32 - cwierci_sf * sk.s[sfb][w] as i32;
                let skala = cwierc_potega(q);
                for j in 0..szer {
                    let i = start + w * szer + j;
                    xr[i] = pow43(t, is[i]) * skala;
                }
            }
        }
    };
    if g.wsf && g.block_type == 2 {
        if g.mixed {
            dlugie(xr, 8); // linie 0..36
            krotkie(xr, 3);
        } else {
            krotkie(xr, 0);
        }
    } else {
        dlugie(xr, 22);
    }
}

fn krotka(g: &Granula) -> bool {
    g.wsf && g.block_type == 2
}

/// Współczynniki intensywności (L, R) dla pozycji `poz`; `None` =
/// pozycja niedozwolona (pasmo zwykłe: MS albo L/R).
/// MPEG-1: tan(poz·π/12), poz 7 niedozwolona. LSF (ISO 13818-3
/// §2.4.3.4.9.3): io = 2^(−1/4) albo 2^(−1/2) wg intensity_scale;
/// poz 0 = bez zmian, nieparzysta: L · io^((poz+1)/2), parzysta:
/// R · io^(poz/2); `zly` = 2^slen − 1 jest niedozwolona.
fn intensywnosc(lsf: bool, poz: u8, zly: u8, is_skala: u8) -> Option<(f32, f32)> {
    if !lsf {
        if poz >= 7 {
            return None;
        }
        let tan = (poz as f32 * PI / 12.0).tan();
        return Some((tan / (1.0 + tan), 1.0 / (1.0 + tan)));
    }
    if poz == zly {
        return None;
    }
    let io: f32 = if is_skala == 1 { std::f32::consts::FRAC_1_SQRT_2 } else { 0.840_896_4 };
    Some(match poz {
        0 => (1.0, 1.0),
        p if p % 2 == 1 => (io.powi(p.div_ceil(2) as i32), 1.0),
        p => (1.0, io.powi((p / 2) as i32)),
    })
}

/// Stereo łączone (ISO §2.4.3.4.9): MS i intensywność (MPEG-1 i LSF).
/// Przed przestawieniem bloków krótkich, na liniach w kolejności strumienia.
pub fn stereo(h: &Naglowek, g: &[Granula; 2], sk_prawy: &Skale, xr: &mut [[f32; 576]; 2]) {
    if h.tryb != TRYB_JOINT || h.tryb_ext == 0 {
        return;
    }
    let ic = h.indeks_czest;
    let ms = h.tryb_ext & 2 != 0;
    let intens = h.tryb_ext & 1 != 0;
    let lsf = h.wersja != crate::naglowek::Wersja::Mpeg1;
    // linie objęte intensywnością (dla nich bez MS)
    let mut is_linie = [false; 576];
    if intens {
        let r = &g[1];
        let mut ustaw = |i0: usize, i1: usize, poz: u8, zly: u8, xr: &mut [[f32; 576]; 2]| {
            let Some((kl, kr)) = intensywnosc(lsf, poz, zly, sk_prawy.is_skala) else {
                return; // niedozwolona pozycja: zwykłe (MS albo L/R)
            };
            for i in i0..i1 {
                let l = xr[0][i];
                xr[0][i] = l * kl;
                xr[1][i] = l * kr;
                is_linie[i] = true;
            }
        };
        if krotka(r) {
            let od = if r.mixed { 3 } else { 0 };
            for w in 0..3 {
                // ostatnie niezerowe pasmo prawego kanału w oknie w
                let mut ostatnie: Option<usize> = None;
                for sfb in od..13 {
                    let start = PASMA_S[ic][sfb] * 3;
                    let szer = PASMA_S[ic][sfb + 1] - PASMA_S[ic][sfb];
                    let a = start + w * szer;
                    if xr[1][a..a + szer].iter().any(|v| *v != 0.0) {
                        ostatnie = Some(sfb);
                    }
                }
                let pierwsze = ostatnie.map_or(od, |s| s + 1);
                for sfb in pierwsze..13 {
                    let start = PASMA_S[ic][sfb] * 3;
                    let szer = PASMA_S[ic][sfb + 1] - PASMA_S[ic][sfb];
                    let a = start + w * szer;
                    let poz = sk_prawy.s[sfb.min(11)][w];
                    ustaw(a, a + szer, poz, sk_prawy.zly_s[sfb.min(11)][w], xr);
                }
            }
            if r.mixed && xr[1][36..].iter().all(|v| *v == 0.0) {
                let ostatnie = (0..8).rev().find(|&sfb| {
                    xr[1][PASMA_L[ic][sfb]..PASMA_L[ic][sfb + 1]].iter().any(|v| *v != 0.0)
                });
                for sfb in ostatnie.map_or(0, |s| s + 1)..8 {
                    ustaw(PASMA_L[ic][sfb], PASMA_L[ic][sfb + 1], sk_prawy.l[sfb], sk_prawy.zly_l[sfb], xr);
                }
            }
        } else {
            let ostatnie = (0..22).rev().find(|&sfb| {
                xr[1][PASMA_L[ic][sfb]..PASMA_L[ic][sfb + 1]].iter().any(|v| *v != 0.0)
            });
            for sfb in ostatnie.map_or(0, |s| s + 1)..22 {
                let poz = sk_prawy.l[sfb.min(20)];
                ustaw(PASMA_L[ic][sfb], PASMA_L[ic][sfb + 1], poz, sk_prawy.zly_l[sfb.min(20)], xr);
            }
        }
    }
    if ms {
        let k = std::f32::consts::FRAC_1_SQRT_2;
        for i in 0..576 {
            if !is_linie[i] {
                let (m, s) = (xr[0][i], xr[1][i]);
                xr[0][i] = (m + s) * k;
                xr[1][i] = (m - s) * k;
            }
        }
    }
}

/// Bloki krótkie: z kolejności (pasmo, okno, linia) na (pasmo, linia, okno).
pub fn przestaw(g: &Granula, ic: usize, xr: &mut [f32; 576]) {
    if !krotka(g) {
        return;
    }
    let od = if g.mixed { 3 } else { 0 };
    let mut tmp = [0f32; 576];
    for sfb in od..13 {
        let start = PASMA_S[ic][sfb] * 3;
        let szer = PASMA_S[ic][sfb + 1] - PASMA_S[ic][sfb];
        for w in 0..3 {
            for j in 0..szer {
                tmp[start + 3 * j + w] = xr[start + w * szer + j];
            }
        }
    }
    let a = PASMA_S[ic][od] * 3;
    xr[a..].copy_from_slice(&tmp[a..]);
}

pub fn antyaliasing(g: &Granula, xr: &mut [f32; 576]) {
    if krotka(g) && !g.mixed {
        return;
    }
    let t = tablice();
    let granice = if krotka(g) && g.mixed { 1 } else { 31 };
    for sb in 1..=granice {
        for i in 0..8 {
            let a = xr[18 * sb - 1 - i];
            let b = xr[18 * sb + i];
            xr[18 * sb - 1 - i] = a * t.cs[i] - b * t.ca[i];
            xr[18 * sb + i] = b * t.cs[i] + a * t.ca[i];
        }
    }
}

/// IMDCT z oknem i nakładaniem (ISO §2.4.3.4.10), potem inwersja
/// częstotliwości. `nakladka` to druga połowa poprzedniej granuli.
pub fn hybryda(g: &Granula, xr: &mut [f32; 576], nakladka: &mut [[f32; 18]; 32]) {
    let t = tablice();
    for sb in 0..32 {
        let typ = if g.wsf && g.mixed && sb < 2 { 0 } else if g.wsf { g.block_type } else { 0 };
        let we = &xr[18 * sb..18 * sb + 18];
        let mut wy = [0f32; 36];
        if typ == 2 {
            for w in 0..3 {
                for i in 0..12 {
                    let mut s = 0f32;
                    for k in 0..6 {
                        s += we[3 * k + w] * t.imdct_s[i][k];
                    }
                    wy[6 + 6 * w + i] += s * t.okno_s[i];
                }
            }
        } else {
            let okno = &t.okna[typ as usize & 3];
            for i in 0..36 {
                let mut s = 0f32;
                for k in 0..18 {
                    s += we[k] * t.imdct_l[i][k];
                }
                wy[i] = s * okno[i];
            }
        }
        let dawne = &mut nakladka[sb];
        let pas = &mut xr[18 * sb..18 * sb + 18];
        for i in 0..18 {
            pas[i] = wy[i] + dawne[i];
            dawne[i] = wy[18 + i];
        }
        if sb % 2 == 1 {
            for i in (1..18).step_by(2) {
                pas[i] = -pas[i];
            }
        }
    }
}

/// Synteza podpasm (ISO §2.4.3.2.2 / A.2): 18 chwil × 32 podpasma → 576
/// próbek PCM. `v` to wektor stanu kanału (1024).
pub fn synteza(xr: &[f32; 576], v: &mut [f32; 1024], wyjscie: &mut [f32; 576]) {
    let t = tablice();
    for ss in 0..18 {
        v.copy_within(0..960, 64);
        let mut s = [0f32; 32];
        for (k, x) in s.iter_mut().enumerate() {
            *x = xr[18 * k + ss];
        }
        for i in 0..64 {
            let n = &t.n[i];
            let mut acc = 0f32;
            for k in 0..32 {
                acc += n[k] * s[k];
            }
            v[i] = acc;
        }
        for j in 0..32 {
            let mut acc = 0f32;
            for i in 0..8 {
                acc += t.d[64 * i + j] * v[128 * i + j];
                acc += t.d[64 * i + 32 + j] * v[128 * i + 96 + j];
            }
            wyjscie[32 * ss + j] = acc;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasma_konczą_sie_na_576_i_192() {
        for ic in 0..9 {
            assert_eq!(PASMA_L[ic][22], 576);
            assert_eq!(PASMA_S[ic][13], 192);
            assert!(PASMA_L[ic].windows(2).all(|w| w[0] < w[1]), "{ic}");
            assert!(PASMA_S[ic].windows(2).all(|w| w[0] < w[1]), "{ic}");
        }
        for ic in 0..3 {
            // MPEG-1: pasmo 8 długie = 36 linii = 2 podpasma (bloki mieszane)
            assert_eq!(PASMA_L[ic][8], 36);
            assert_eq!(PASMA_S[ic][3] * 3, 36);
        }
    }

    #[test]
    fn nr_sfb_lsf_sumy() {
        // długie: 21 pasm; krótkie: 12 × 3; mieszane: 6 długich + 9 × 3
        for t in NR_SFB {
            assert!(t[0].iter().sum::<usize>() <= 21);
            assert!(t[1].iter().sum::<usize>() <= 36);
            assert!(t[2].iter().sum::<usize>() <= 33);
        }
        assert_eq!(NR_SFB[0][0].iter().sum::<usize>(), 21);
        assert_eq!(NR_SFB[0][1].iter().sum::<usize>(), 36);
        assert_eq!(NR_SFB[0][2].iter().sum::<usize>(), 33);
    }

    #[test]
    fn intensywnosc_lsf() {
        assert_eq!(intensywnosc(true, 0, 7, 0), Some((1.0, 1.0)));
        assert_eq!(intensywnosc(true, 7, 7, 0), None);
        let (l, r) = intensywnosc(true, 1, 15, 1).unwrap();
        assert!((l - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6 && r == 1.0);
        let (l, r) = intensywnosc(true, 4, 15, 1).unwrap();
        assert!(l == 1.0 && (r - 0.5).abs() < 1e-6);
        // MPEG-1: poz 0 = całość w R, poz 6 = całość w L, 7 niedozwolona
        let (l, r) = intensywnosc(false, 0, 0, 0).unwrap();
        assert!(l.abs() < 1e-6 && (r - 1.0).abs() < 1e-6);
        assert_eq!(intensywnosc(false, 7, 0, 0), None);
    }

    #[test]
    fn przestawienie_krotkich() {
        let g = Granula { wsf: true, block_type: 2, ..Default::default() };
        let mut xr = [0f32; 576];
        // pasmo 0 (szer. 4): okno w, linia j = 10w + j
        for w in 0..3 {
            for j in 0..4 {
                xr[w * 4 + j] = (10 * w + j) as f32;
            }
        }
        przestaw(&g, 0, &mut xr);
        assert_eq!(&xr[..12], &[0., 10., 20., 1., 11., 21., 2., 12., 22., 3., 13., 23.]);
    }

    #[test]
    fn cisza_daje_cisze() {
        let g = Granula::default();
        let mut xr = [0f32; 576];
        let mut nak = [[0f32; 18]; 32];
        hybryda(&g, &mut xr, &mut nak);
        let mut v = [0f32; 1024];
        let mut wy = [1f32; 576];
        synteza(&xr, &mut v, &mut wy);
        assert!(wy.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn cwierc_potegi() {
        for q in -400..100 {
            let a = cwierc_potega(q) as f64;
            let b = 2f64.powf(q as f64 / 4.0);
            assert!((a / b - 1.0).abs() < 1e-6, "q={q}");
        }
        assert_eq!(cwierc_potega(8), 4.0);
        assert_eq!(cwierc_potega(-4), 0.5);
    }

    #[test]
    fn okno_syntezy_szczyt() {
        let t = tablice();
        assert!((t.d[256] - 1.144989).abs() < 1e-5);
        assert!((t.okna[0][17] - (PI / 36.0 * 17.5).sin()).abs() < 1e-6);
    }
}
