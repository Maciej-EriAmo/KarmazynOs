//! Playlisty stacji: M3U (`#EXTM3U`, adres w linii) i PLS (`FileN=adres`).
//!
//! Katalogi (Radio-Browser) i strony stacji często podają plik `.pls`
//! albo `.m3u` zamiast samego strumienia. Z playlisty bierzemy adresy
//! `http://` w kolejności (najwyżej [`MAX_ADRESOW`]); HLS (`#EXT-X-…`,
//! kawałki `.ts`/AAC) to inny protokół — czytelna odmowa.

pub const MAX_ADRESOW: usize = 8;
/// Limit pliku playlisty w bajtach.
pub const MAX_PLAYLISTA: usize = 64 * 1024;

/// Czy odpowiedź to playlista: po typie treści albo, gdy typ nic nie mówi,
/// po rozszerzeniu ścieżki.
pub fn czy_playlista(typ: Option<&str>, sciezka: &str) -> bool {
    let t = typ.map(|t| t.split(';').next().unwrap_or("").trim().to_ascii_lowercase());
    match t.as_deref() {
        Some("audio/mpegurl" | "audio/x-mpegurl" | "application/x-mpegurl" | "audio/x-scpls" | "application/pls+xml") => true,
        Some("application/vnd.apple.mpegurl") => true,
        None | Some("" | "text/plain" | "application/octet-stream" | "text/html") => {
            let p = sciezka.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
            p.ends_with(".m3u") || p.ends_with(".m3u8") || p.ends_with(".pls")
        }
        _ => false,
    }
}

/// Adresy `http://` z treści M3U albo PLS.
pub fn adresy(tresc: &[u8]) -> Result<Vec<String>, String> {
    let tekst = String::from_utf8_lossy(tresc);
    let tekst = tekst.trim_start_matches('\u{feff}');
    if tekst.lines().any(|l| l.trim_start().starts_with("#EXT-X-")) {
        return Err("playlista HLS (#EXT-X-…) — nieobsługiwana, potrzebny zwykły strumień".into());
    }
    let pls = tekst.lines().any(|l| l.trim().eq_ignore_ascii_case("[playlist]"));
    let mut out: Vec<String> = Vec::new();
    let mut https = 0;
    for l in tekst.lines().map(str::trim) {
        let kandydat = if pls {
            // FileN=adres (wielkość liter klucza dowolna)
            match l.split_once('=').map(|(k, v)| (k.trim(), v)) {
                Some((k, v)) if k.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("file")) && k.get(4..).is_some_and(|n| n.parse::<u32>().is_ok()) => v.trim(),
                _ => continue,
            }
        } else if l.is_empty() || l.starts_with('#') {
            continue;
        } else {
            l
        };
        if kandydat.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
            https += 1;
            continue;
        }
        if let Ok(a) = crate::Adres::parsuj(kandydat) {
            let a = a.to_string();
            if !out.contains(&a) {
                out.push(a);
            }
        }
        if out.len() >= MAX_ADRESOW {
            break;
        }
    }
    if out.is_empty() {
        return Err(if https > 0 {
            "playlista ma tylko adresy https — TLS jeszcze nie (R3)".into()
        } else {
            "playlista bez adresu http://".into()
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rozpoznanie() {
        assert!(czy_playlista(Some("audio/x-scpls"), "/x"));
        assert!(czy_playlista(Some("Audio/X-MpegURL; charset=utf-8"), "/x"));
        assert!(czy_playlista(None, "/listen.pls?sid=1"));
        assert!(czy_playlista(Some("text/plain"), "/radio.M3U"));
        assert!(!czy_playlista(Some("audio/mpeg"), "/stream.m3u"), "typ audio wygrywa");
        assert!(!czy_playlista(None, "/stream"));
    }

    #[test]
    fn m3u() {
        let t = b"\xef\xbb\xbf#EXTM3U\r\n#EXTINF:-1,Radio\r\nhttps://tls/s\r\nhttp://a.test:8000/s\r\n\r\nhttp://b.test/s\r\nhttp://a.test:8000/s\r\nfile:///etc\r\n";
        assert_eq!(adresy(t).unwrap(), vec!["http://a.test:8000/s", "http://b.test/s"]);
    }

    #[test]
    fn pls() {
        let t = b"[playlist]\nNumberOfEntries=3\nFile1=https://tls/s\nTitle1=x\nfile2=http://c.test:8080/;\nFile3 = http://d.test/\nLength1=-1\nVersion=2\n";
        assert_eq!(adresy(t).unwrap(), vec!["http://c.test:8080/;", "http://d.test/"]);
    }

    #[test]
    fn odmowy() {
        assert!(adresy(b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nhttp://x/a.m3u8\n").unwrap_err().contains("HLS"));
        assert!(adresy(b"#EXTM3U\nhttps://x/s\n").unwrap_err().contains("https"));
        assert!(adresy(b"").is_err());
        assert!(adresy(b"[playlist]\nTitle1=x\n").is_err());
        let duzo: String = (0..100).map(|i| format!("http://h{i}.test/\n")).collect();
        assert_eq!(adresy(duzo.as_bytes()).unwrap().len(), MAX_ADRESOW);
    }
}
