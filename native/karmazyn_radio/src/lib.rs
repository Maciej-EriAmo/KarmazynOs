//! Minister radia: strumień internetowego radia jako bajty dźwięku.
//!
//! [`polacz`] otwiera `http://…` (przekierowania, `chunked`, playlisty
//! M3U/PLS, ICY) i oddaje
//! [`Strumien`]: `Read` z samym dźwiękiem (MP3), opis stacji z nagłówków
//! i [`icy::Tytul`] aktualizowany z metadanych. Dekodowanie i odtwarzanie
//! należą do `karmazyn_dzwiek`; stacje jako atomy trzyma shell (korzeń
//! `radio`). Nazwę hosta rozwiązuje wołający (na płycie resolver PID 1).
//!
//! Bez `unsafe`, bez obcych crate'ów. Wszystko od serwera ma limit:
//! nagłówki 16 KiB, linia `chunked` 1 KiB, blok ICY ≤ 4080 B, tytuł 200 znaków.

pub mod adres;
pub mod http;
pub mod icy;
pub mod katalog;
pub mod playlista;

use std::io::{BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

pub use adres::Adres;
pub use icy::Tytul;

const MAX_PRZEKIEROWAN: usize = 5;
const CZAS_POLACZENIA: Duration = Duration::from_secs(10);

/// Co serwer powiedział o strumieniu.
#[derive(Debug, Clone, Default)]
pub struct Info {
    /// Adres po przekierowaniach.
    pub adres: String,
    pub nazwa: Option<String>,
    pub gatunek: Option<String>,
    pub bitrate: Option<u32>,
    pub typ: Option<String>,
    pub metaint: usize,
    pub chunked: bool,
    /// Playlista, z której wzięto adres strumienia.
    pub playlista: Option<String>,
}

pub struct Strumien {
    czytnik: Box<dyn Read + Send>,
    pub info: Info,
    pub tytul: Tytul,
}

impl Read for Strumien {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.czytnik.read(buf)
    }
}

/// Typ treści, którego dekoder nie zagra, z powodem.
fn odmowa_typu(typ: &str) -> Option<&'static str> {
    let t = typ.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match t.as_str() {
        "audio/aac" | "audio/aacp" | "audio/x-aac" | "audio/mp4" => Some("AAC — dekoder jeszcze nie (plan: po MP3)"),
        "audio/ogg" | "application/ogg" | "audio/opus" | "audio/flac" => Some("Ogg/Opus/FLAC — dekoder nie istnieje"),
        "text/html" => Some("to strona HTML, nie strumień"),
        _ => None,
    }
}

/// Otwiera strumień. `rozwiaz(host, port)` daje adres gniazda; `czekanie`
/// to limit pojedynczego odczytu (cisza serwera dłuższa = błąd odczytu).
pub fn polacz(
    adres: &str,
    rozwiaz: &dyn Fn(&str, u16) -> Result<SocketAddr, String>,
    czekanie: Duration,
) -> Result<Strumien, String> {
    polacz_z(adres, rozwiaz, czekanie, true)
}

/// `playlista`: czy wolno rozwinąć playlistę (jeden poziom — playlista
/// w playliście to błąd, nie pętla).
fn polacz_z(
    adres: &str,
    rozwiaz: &dyn Fn(&str, u16) -> Result<SocketAddr, String>,
    czekanie: Duration,
    playlista: bool,
) -> Result<Strumien, String> {
    let (a, o, tcp) = otworz(adres, rozwiaz, czekanie, true)?;
    if !playlista::czy_playlista(o.naglowek("content-type"), &a.sciezka) {
        return strumien(a, o, tcp);
    }
    if !playlista {
        return Err(format!("{a}: playlista w playliście"));
    }
    let tresc = czytaj_tresc(&a, &o, tcp, playlista::MAX_PLAYLISTA)?;
    let adresy = playlista::adresy(&tresc).map_err(|e| format!("{a}: {e}"))?;
    let mut ostatni = String::new();
    for k in &adresy {
        match polacz_z(k, rozwiaz, czekanie, false) {
            Ok(mut s) => {
                s.info.playlista = Some(a.to_string());
                return Ok(s);
            }
            Err(e) => ostatni = e,
        }
    }
    Err(format!("{a}: żaden z {} adresów playlisty nie gra (ostatni: {ostatni})", adresy.len()))
}

/// Cała treść odpowiedzi (np. JSON katalogu stacji), najwyżej `limit` bajtów.
pub fn pobierz(
    adres: &str,
    rozwiaz: &dyn Fn(&str, u16) -> Result<SocketAddr, String>,
    czekanie: Duration,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let (a, o, tcp) = otworz(adres, rozwiaz, czekanie, false)?;
    czytaj_tresc(&a, &o, tcp, limit)
}

fn czytaj_tresc(a: &Adres, o: &http::Odpowiedz, tcp: TcpStream, limit: usize) -> Result<Vec<u8>, String> {
    let mut tresc = Vec::new();
    // limit + 1: wiadomo, że odpowiedź była dłuższa, bez czytania całej
    tresc_odpowiedzi(o, tcp)
        .take(limit as u64 + 1)
        .read_to_end(&mut tresc)
        .map_err(|e| format!("{a}: odczyt: {e}"))?;
    if tresc.len() > limit {
        return Err(format!("{a}: odpowiedź dłuższa niż {limit} B"));
    }
    Ok(tresc)
}

/// Połączenie, zapytanie, przekierowania. Zwraca adres końcowy, nagłówki
/// odpowiedzi 200 i gniazdo ustawione na początku treści.
fn otworz(
    adres: &str,
    rozwiaz: &dyn Fn(&str, u16) -> Result<SocketAddr, String>,
    czekanie: Duration,
    icy: bool,
) -> Result<(Adres, http::Odpowiedz, TcpStream), String> {
    let mut a = Adres::parsuj(adres)?;
    for _ in 0..=MAX_PRZEKIEROWAN {
        let gniazdo = rozwiaz(&a.host, a.port)?;
        let mut tcp = TcpStream::connect_timeout(&gniazdo, CZAS_POLACZENIA)
            .map_err(|e| format!("{}: połączenie: {e}", a.naglowek_host()))?;
        tcp.set_read_timeout(Some(czekanie)).map_err(|e| e.to_string())?;
        tcp.set_write_timeout(Some(czekanie)).map_err(|e| e.to_string())?;
        tcp.write_all(&http::zapytanie(&a.naglowek_host(), &a.sciezka, icy))
            .map_err(|e| format!("{}: zapis: {e}", a.naglowek_host()))?;
        let o = http::czytaj_naglowki(&mut tcp).map_err(|e| format!("{a}: {e}"))?;
        match o.status {
            200 => return Ok((a, o, tcp)),
            301 | 302 | 303 | 307 | 308 => {
                let l = o.naglowek("location").ok_or_else(|| format!("{a}: HTTP {} bez Location", o.status))?;
                a = a.dalej(l).map_err(|e| format!("przekierowanie: {e}"))?;
            }
            s => return Err(format!("{a}: HTTP {s}")),
        }
    }
    Err(format!("{adres}: za dużo przekierowań (> {MAX_PRZEKIEROWAN})"))
}

fn strumien(a: Adres, o: http::Odpowiedz, tcp: TcpStream) -> Result<Strumien, String> {
    let typ = o.naglowek("content-type").map(|s| icy::bezpieczny(s.as_bytes()));
    if let Some(powod) = typ.as_deref().and_then(odmowa_typu) {
        return Err(format!("{a}: {powod}"));
    }
    let metaint = match o.naglowek("icy-metaint") {
        Some(m) => m
            .parse::<usize>()
            .ok()
            .filter(|m| *m <= icy::MAX_METAINT)
            .ok_or_else(|| format!("{a}: zły icy-metaint {m:?}"))?,
        None => 0,
    };
    let chunked = czy_chunked(&o);
    let info = Info {
        adres: a.to_string(),
        nazwa: o.naglowek("icy-name").map(|s| icy::bezpieczny(s.as_bytes())).filter(|s| !s.is_empty()),
        gatunek: o.naglowek("icy-genre").map(|s| icy::bezpieczny(s.as_bytes())).filter(|s| !s.is_empty()),
        bitrate: o.naglowek("icy-br").and_then(|b| b.split(',').next()?.trim().parse().ok()),
        typ,
        metaint,
        chunked,
        playlista: None,
    };
    let tytul = Tytul::default();
    let tresc = tresc_odpowiedzi(&o, tcp);
    let czytnik: Box<dyn Read + Send> =
        if metaint > 0 { Box::new(icy::Icy::new(tresc, metaint, tytul.clone())) } else { tresc };
    Ok(Strumien { czytnik, info, tytul })
}

fn czy_chunked(o: &http::Odpowiedz) -> bool {
    o.naglowek("transfer-encoding")
        .is_some_and(|t| t.to_ascii_lowercase().contains("chunked"))
}

/// Treść: `chunked`, `Content-Length` albo do zamknięcia połączenia.
fn tresc_odpowiedzi(o: &http::Odpowiedz, tcp: TcpStream) -> Box<dyn Read + Send> {
    let surowy = BufReader::with_capacity(16 * 1024, tcp);
    let dlugosc = o.naglowek("content-length").and_then(|d| d.parse::<u64>().ok());
    match (czy_chunked(o), dlugosc) {
        (true, _) => Box::new(http::Chunked::new(surowy)),
        (false, Some(n)) => Box::new(surowy.take(n)),
        (false, None) => Box::new(surowy),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typy() {
        assert!(odmowa_typu("audio/mpeg").is_none());
        assert!(odmowa_typu("application/octet-stream").is_none());
        assert!(odmowa_typu("audio/aacp").unwrap().contains("AAC"));
        assert!(odmowa_typu("Audio/X-MpegURL; charset=utf-8").is_none(), "playlistę rozwija polacz");
    }

    /// Losowe i przekłamane dane od „serwera”: parsery kończą błędem albo
    /// końcem, bez paniki i bez zawieszenia.
    #[test]
    fn losowe_dane_bez_paniki() {
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut los = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let wzor = b"HTTP/1.1 200 OK\r\nicy-metaint: 16\r\n\r\n5\r\nabcde\r\n10\r\n\x01StreamTitle='x';\r\n0\r\n\r\n";
        for _ in 0..3000 {
            let mut d = wzor.to_vec();
            for _ in 0..(los() % 6) {
                let i = (los() as usize) % d.len();
                d[i] = los() as u8;
            }
            if los() % 3 == 0 {
                let n = (los() as usize) % 200;
                d = (0..n).map(|_| los() as u8).collect();
            }
            let _ = http::parsuj_naglowki(&d);
            let _ = http::czytaj_naglowki(&mut &d[..]);
            let mut out = Vec::new();
            let _ = http::Chunked::new(&d[..]).read_to_end(&mut out);
            let mut out = Vec::new();
            let m = 1 + (los() as usize) % 64;
            let _ = icy::Icy::new(&d[..], m, Tytul::default()).read_to_end(&mut out);
            let _ = icy::tytul_z_metadanych(&d);
            let _ = playlista::adresy(&d);
            let _ = Adres::parsuj(&String::from_utf8_lossy(&d));
        }
    }
}
