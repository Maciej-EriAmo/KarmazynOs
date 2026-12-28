//! HTTP/1.1 po stronie klienta, tyle ile trzeba dla strumienia radia:
//! zapytanie GET, nagłówki odpowiedzi (także `ICY 200 OK` serwerów
//! SHOUTcast 1), treść `chunked` albo do zamknięcia połączenia.
//!
//! Dane od obcego serwera: każdy rozmiar ma limit, nic nie alokuje się
//! z liczby podanej przez serwer.

use std::io::{self, Read};

/// Najwięcej bajtów nagłówków odpowiedzi.
pub const MAX_NAGLOWKI: usize = 16 * 1024;
/// Najwięcej linii nagłówków.
const MAX_LINII: usize = 100;
/// Najdłuższa linia rozmiaru kawałka `chunked`.
const MAX_LINIA_KAWALKA: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Odpowiedz {
    pub status: u16,
    /// Nazwy małymi literami, wartości bez spacji na brzegach.
    pub naglowki: Vec<(String, String)>,
}

impl Odpowiedz {
    pub fn naglowek(&self, nazwa: &str) -> Option<&str> {
        self.naglowki.iter().find(|(n, _)| n == nazwa).map(|(_, v)| v.as_str())
    }
}

/// GET; `icy` prosi serwer radia o metadane ICY w strumieniu.
pub fn zapytanie(host: &str, sciezka: &str, icy: bool) -> Vec<u8> {
    let icy = if icy { "Icy-MetaData: 1\r\n" } else { "" };
    format!(
        "GET {sciezka} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: KarmazynOs-radio/0.1\r\n\
         Accept: */*\r\n{icy}Connection: close\r\n\r\n"
    )
    .into_bytes()
}

/// Czyta nagłówki bajt po bajcie (bez czytania treści za nimi).
pub fn czytaj_naglowki(r: &mut impl Read) -> Result<Odpowiedz, String> {
    let mut surowe = Vec::with_capacity(512);
    let mut b = [0u8; 1];
    loop {
        match r.read(&mut b) {
            Ok(0) => return Err("serwer zamknął połączenie w nagłówkach".into()),
            Ok(_) => surowe.push(b[0]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("odczyt nagłówków: {e}")),
        }
        if surowe.ends_with(b"\r\n\r\n") || surowe.ends_with(b"\n\n") {
            break;
        }
        if surowe.len() > MAX_NAGLOWKI {
            return Err("nagłówki odpowiedzi za długie".into());
        }
    }
    parsuj_naglowki(&surowe)
}

pub fn parsuj_naglowki(surowe: &[u8]) -> Result<Odpowiedz, String> {
    let tekst = String::from_utf8_lossy(surowe);
    let mut linie = tekst.split('\n').map(|l| l.trim_end_matches('\r'));
    let pierwsza = linie.next().unwrap_or("");
    let mut czesci = pierwsza.split_whitespace();
    let wersja = czesci.next().unwrap_or("");
    if !(wersja.starts_with("HTTP/1.") || wersja == "ICY") {
        return Err(format!("to nie odpowiedź HTTP: {:?}", pierwsza.chars().take(40).collect::<String>()));
    }
    let status = czesci
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|s| (100..600).contains(s))
        .ok_or("zły kod odpowiedzi")?;
    let mut naglowki = Vec::new();
    for l in linie.filter(|l| !l.is_empty()) {
        if naglowki.len() >= MAX_LINII {
            return Err("za dużo nagłówków".into());
        }
        // linia bez dwukropka (np. stare serwery ICY) — pomijana
        if let Some((n, v)) = l.split_once(':') {
            naglowki.push((n.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    Ok(Odpowiedz { status, naglowki })
}

/// Treść `Transfer-Encoding: chunked` jako zwykły strumień bajtów.
pub struct Chunked<R: Read> {
    wewn: R,
    /// Bajtów do końca bieżącego kawałka.
    zostalo: u64,
    koniec: bool,
}

impl<R: Read> Chunked<R> {
    pub fn new(wewn: R) -> Self {
        Self { wewn, zostalo: 0, koniec: false }
    }

    fn bajt(&mut self) -> io::Result<u8> {
        let mut b = [0u8; 1];
        self.wewn.read_exact(&mut b)?;
        Ok(b[0])
    }

    fn linia(&mut self) -> io::Result<String> {
        let mut l = Vec::new();
        loop {
            let b = self.bajt()?;
            if b == b'\n' {
                break;
            }
            l.push(b);
            if l.len() > MAX_LINIA_KAWALKA {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "chunked: linia za długa"));
            }
        }
        Ok(String::from_utf8_lossy(&l).trim_end_matches('\r').to_string())
    }
}

impl<R: Read> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.koniec || buf.is_empty() {
            return Ok(0);
        }
        if self.zostalo == 0 {
            let l = self.linia()?;
            let hex = l.split(';').next().unwrap_or("").trim();
            if hex.is_empty() || hex.len() > 8 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "chunked: zły rozmiar"));
            }
            let n = u64::from_str_radix(hex, 16)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "chunked: zły rozmiar"))?;
            if n == 0 {
                // trailer pomijamy: strumień skończony
                self.koniec = true;
                return Ok(0);
            }
            self.zostalo = n;
        }
        let ile = (buf.len() as u64).min(self.zostalo) as usize;
        let n = self.wewn.read(&mut buf[..ile])?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "chunked: ucięty kawałek"));
        }
        self.zostalo -= n as u64;
        if self.zostalo == 0 {
            // CRLF po danych kawałka
            let l = self.linia()?;
            if !l.is_empty() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "chunked: brak CRLF po kawałku"));
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn naglowki() {
        let s = b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nicy-metaint: 16000\r\nIcy-Name:  Test FM \r\n\r\nDANE";
        let mut r = &s[..];
        let o = czytaj_naglowki(&mut r).unwrap();
        assert_eq!(o.status, 200);
        assert_eq!(o.naglowek("content-type"), Some("audio/mpeg"));
        assert_eq!(o.naglowek("icy-metaint"), Some("16000"));
        assert_eq!(o.naglowek("icy-name"), Some("Test FM"));
        assert_eq!(r, b"DANE", "treść zostaje nietknięta");
        let icy = parsuj_naglowki(b"ICY 200 OK\nicy-br:128\n\n").unwrap();
        assert_eq!((icy.status, icy.naglowek("icy-br")), (200, Some("128")));
    }

    #[test]
    fn naglowki_zle() {
        assert!(parsuj_naglowki(b"SSH-2.0\r\n\r\n").is_err());
        assert!(parsuj_naglowki(b"HTTP/1.1 abc\r\n\r\n").is_err());
        assert!(parsuj_naglowki(b"HTTP/1.1 999\r\n\r\n").is_err());
        let mut za_dlugie = b"HTTP/1.1 200 OK\r\n".to_vec();
        za_dlugie.extend(std::iter::repeat_n(b'a', MAX_NAGLOWKI + 10));
        assert!(czytaj_naglowki(&mut &za_dlugie[..]).is_err());
        assert!(czytaj_naglowki(&mut &b"HTTP/1.1 200 OK\r\n"[..]).is_err(), "ucięte");
        let mut duzo = b"HTTP/1.1 200 OK\r\n".to_vec();
        for i in 0..150 {
            duzo.extend(format!("x{i}: y\r\n").bytes());
        }
        duzo.extend(b"\r\n");
        assert!(parsuj_naglowki(&duzo).is_err());
    }

    #[test]
    fn chunked() {
        let s = b"4\r\nWiki\r\n6;ext=1\r\npedia \r\nE\r\nin \r\n\r\nchunks.\r\n0\r\nX-T: 1\r\n\r\n";
        let mut out = Vec::new();
        Chunked::new(&s[..]).read_to_end(&mut out).unwrap();
        assert_eq!(out, b"Wikipedia in \r\n\r\nchunks.");
    }

    #[test]
    fn chunked_zle() {
        for zle in [&b"zz\r\nab\r\n"[..], b"4\r\nab", b"2\r\nabXY", b"123456789\r\n", b"4\r\nabcd\r\n"] {
            let mut out = Vec::new();
            assert!(Chunked::new(zle).read_to_end(&mut out).is_err(), "{zle:?}");
        }
    }
}
