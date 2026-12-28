//! Katalog stacji Radio-Browser (radio-browser.info), jak w Radiozaurze.
//!
//! Lustra API zmieniają się w czasie: listę daje `/json/servers` na
//! [`ODKRYWANIE`], a gdy to zawiedzie — [`LUSTRA_AWARYJNE`]. Płyta nie ma
//! jeszcze TLS (R3), więc pyta po `http://` i prosi tylko o strumienie
//! `http` w MP3 (jedyny dekoder). Tu są adresy zapytań; JSON czyta shell.

pub const ODKRYWANIE: &str = "all.api.radio-browser.info";
pub const LUSTRA_AWARYJNE: [&str; 4] = [
    "de1.api.radio-browser.info",
    "nl1.api.radio-browser.info",
    "at1.api.radio-browser.info",
    "de2.api.radio-browser.info",
];
/// Ile luster próbować w jednym wyszukiwaniu.
pub const MAX_LUSTER: usize = 4;
/// Najwięcej wyników jednego wyszukiwania.
pub const MAX_WYNIKOW: usize = 50;
/// Limit odpowiedzi katalogu (JSON) w bajtach.
pub const MAX_ODPOWIEDZ: usize = 512 * 1024;

/// Kodowanie procentowe wartości parametru (RFC 3986, znaki niezastrzeżone zostają).
pub fn koduj(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn adres_luster() -> String {
    format!("http://{ODKRYWANIE}/json/servers")
}

/// Wyszukiwanie po nazwie, jak `search_stations_by_name` w Radiozaurze
/// (sortowanie po głosach, bez zepsutych), zawężone do MP3 po `http`.
pub fn adres_szukaj(lustro: &str, tekst: &str, limit: usize) -> String {
    format!(
        "http://{lustro}/json/stations/search?name={}&limit={}&hidebroken=true&order=votes&reverse=true\
         &codec=MP3&is_https=false",
        koduj(tekst.trim()),
        limit.clamp(1, MAX_WYNIKOW)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kodowanie() {
        assert_eq!(koduj("Radio Zet"), "Radio%20Zet");
        assert_eq!(koduj("ąę&=?/#"), "%C4%85%C4%99%26%3D%3F%2F%23");
        assert_eq!(koduj("a-b_c.d~"), "a-b_c.d~");
    }

    #[test]
    fn adresy() {
        let a = adres_szukaj("de1.api.radio-browser.info", " jazz fm ", 500);
        assert!(a.starts_with("http://de1.api.radio-browser.info/json/stations/search?name=jazz%20fm&limit=50&"));
        assert!(a.contains("codec=MP3") && a.contains("is_https=false"));
        // adres przechodzi przez parser klienta
        let p = crate::Adres::parsuj(&a).unwrap();
        assert_eq!((p.host.as_str(), p.port), ("de1.api.radio-browser.info", 80));
        assert!(crate::Adres::parsuj(&adres_luster()).is_ok());
    }
}
