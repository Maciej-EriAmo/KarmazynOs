//! Cała droga przez prawdziwe gniazdo: serwer w wątku (przekierowanie,
//! `chunked`, ICY) → [`karmazyn_radio::polacz`] → dekoder MP3. Bajty dźwięku
//! i PCM muszą być takie same jak z pliku.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

const TON: &[u8] = include_bytes!("dane/ton440.mp3");

fn przeplec(dzwiek: &[u8], co: usize, tytul: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, k) in dzwiek.chunks(co).enumerate() {
        out.extend_from_slice(k);
        if k.len() == co {
            if i == 2 {
                let mut m = format!("StreamTitle='{tytul}';").into_bytes();
                m.resize(m.len().div_ceil(16) * 16, 0);
                out.push((m.len() / 16) as u8);
                out.extend_from_slice(&m);
            } else {
                out.push(0);
            }
        }
    }
    out
}

fn chunked(dane: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for k in dane.chunks(777) {
        out.extend(format!("{:x}\r\n", k.len()).bytes());
        out.extend_from_slice(k);
        out.extend(b"\r\n");
    }
    out.extend(b"0\r\n\r\n");
    out
}

fn czytaj_zapytanie(s: &mut TcpStream) -> String {
    let mut z = Vec::new();
    let mut b = [0u8; 1];
    while !z.ends_with(b"\r\n\r\n") {
        if s.read(&mut b).unwrap() == 0 {
            break;
        }
        z.push(b[0]);
    }
    String::from_utf8_lossy(&z).into_owned()
}

/// Serwer: `/stacja` → 302 na `/strumien`; `/strumien` → MP3 z ICY co 1000 B,
/// chunked; `/lista.m3u` → playlista; reszta → 404 albo pętla przekierowań.
fn serwer() -> (u16, std::thread::JoinHandle<Vec<String>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        let mut zapytania = Vec::new();
        for s in l.incoming().take(20) {
            let mut s = s.unwrap();
            let z = czytaj_zapytanie(&mut s);
            let sciezka = z.split_whitespace().nth(1).unwrap_or("").to_string();
            zapytania.push(z);
            let odp: Vec<u8> = match sciezka.as_str() {
                "/stacja" => b"HTTP/1.1 302 Found\r\nLocation: /strumien\r\nContent-Length: 0\r\n\r\n".to_vec(),
                "/strumien" => {
                    let mut o = b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nTransfer-Encoding: chunked\r\n\
                        icy-metaint: 1000\r\nicy-name: Atrapa \x1b[1mFM\r\nicy-br: 64\r\n\r\n"
                        .to_vec();
                    o.extend(chunked(&przeplec(TON, 1000, "Ton 440 Hz")));
                    o
                }
                "/lista.m3u" => format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/x-mpegurl\r\n\r\n#EXTM3U\nhttps://tls/s\nhttp://radio.test:{port}/brak\nhttp://radio.test:{port}/strumien\n"
                )
                .into_bytes(),
                "/lista.pls" => format!("HTTP/1.1 200 OK\r\n\r\n[playlist]\nFile1=http://radio.test:{port}/lista.m3u\n").into_bytes(),
                "/petla" => b"HTTP/1.1 301 Moved\r\nLocation: /petla\r\n\r\n".to_vec(),
                "/json" => {
                    let mut o = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
                    o.extend(chunked(br#"[{"name":"de1.api.radio-browser.info"}]"#));
                    o
                }
                "/koniec" => break,
                _ => b"HTTP/1.1 404 Not Found\r\n\r\n".to_vec(),
            };
            let _ = s.write_all(&odp);
        }
        zapytania
    });
    (port, h)
}

#[test]
fn strumien_z_przekierowaniem_chunked_i_icy() {
    let (port, h) = serwer();
    let rozwiaz = move |host: &str, p: u16| -> Result<SocketAddr, String> {
        assert_eq!((host, p), ("radio.test", port));
        Ok(SocketAddr::from(([127, 0, 0, 1], p)))
    };
    let czekanie = Duration::from_secs(5);
    let adres = format!("http://radio.test:{port}");

    let mut s = karmazyn_radio::polacz(&format!("{adres}/stacja"), &rozwiaz, czekanie).unwrap();
    assert_eq!(s.info.adres, format!("{adres}/strumien"));
    assert_eq!(s.info.nazwa.as_deref(), Some("Atrapa  [1mFM"), "bez ESC");
    assert_eq!((s.info.bitrate, s.info.metaint, s.info.chunked), (Some(64), 1000, true));
    let mut dzwiek = Vec::new();
    s.read_to_end(&mut dzwiek).unwrap();
    assert_eq!(dzwiek, TON, "bajty dźwięku bez metadanych i ramek chunked");
    assert_eq!(s.tytul.teraz().as_deref(), Some("Ton 440 Hz"));

    // PCM ze strumienia = PCM z pliku
    let z_pliku = karmazyn_mp3::dekoduj_wszystko(TON).unwrap();
    let ze_strumienia = karmazyn_mp3::dekoduj_wszystko(&dzwiek).unwrap();
    assert_eq!(z_pliku.probki, ze_strumienia.probki);
    assert!(z_pliku.probki.len() > 44_100 * 5, "ok. 6 s mono");

    // M3U: https pominięty, 404 próbowany, potem strumień
    let mut s = karmazyn_radio::polacz(&format!("{adres}/lista.m3u"), &rozwiaz, czekanie).unwrap();
    assert_eq!(s.info.playlista.as_deref(), Some(format!("{adres}/lista.m3u").as_str()));
    assert_eq!(s.info.adres, format!("{adres}/strumien"));
    let mut poczatek = [0u8; 4096];
    s.read_exact(&mut poczatek).unwrap();
    assert_eq!(&poczatek[..], &TON[..4096]);
    drop(s);
    // PLS bez typu treści, wskazujący na playlistę: jeden poziom, nie pętla
    let e = karmazyn_radio::polacz(&format!("{adres}/lista.pls"), &rozwiaz, czekanie).err().unwrap();
    assert!(e.contains("playlista w playliście"), "{e}");
    let e = karmazyn_radio::polacz(&format!("{adres}/brak"), &rozwiaz, czekanie).err().unwrap();
    assert!(e.ends_with("HTTP 404"), "{e}");
    let e = karmazyn_radio::polacz(&format!("{adres}/petla"), &rozwiaz, czekanie).err().unwrap();
    assert!(e.contains("za dużo przekierowań"), "{e}");
    // cała treść (katalog stacji): chunked złożony, limit pilnowany
    let j = karmazyn_radio::pobierz(&format!("{adres}/json"), &rozwiaz, czekanie, 1024).unwrap();
    assert_eq!(j, br#"[{"name":"de1.api.radio-browser.info"}]"#);
    let e = karmazyn_radio::pobierz(&format!("{adres}/json"), &rozwiaz, czekanie, 10).err().unwrap();
    assert!(e.contains("dłuższa niż 10 B"), "{e}");
    let _ = TcpStream::connect(("127.0.0.1", port)).and_then(|mut k| k.write_all(b"GET /koniec HTTP/1.1\r\n\r\n"));

    let zapytania = h.join().unwrap();
    let pierwsze = &zapytania[0];
    assert!(pierwsze.starts_with("GET /stacja HTTP/1.1\r\n"));
    assert!(pierwsze.contains(&format!("Host: radio.test:{port}\r\n")));
    assert!(pierwsze.contains("Icy-MetaData: 1\r\n"));
    let json = zapytania.iter().find(|z| z.starts_with("GET /json ")).unwrap();
    assert!(!json.contains("Icy-MetaData"), "katalog bez ICY");
}
