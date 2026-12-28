//! Adres strumienia: `http://host[:port][/ścieżka]`.
//!
//! Tylko `http`. `https` wymaga TLS (krok R3 planu) — dziś czytelna odmowa.
//! Bez użytkownika w adresie i bez literałów IPv6.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adres {
    pub host: String,
    pub port: u16,
    /// Ścieżka z zapytaniem, zawsze od `/`.
    pub sciezka: String,
}

const MAX_DLUGOSC: usize = 2048;

impl Adres {
    pub fn parsuj(s: &str) -> Result<Adres, String> {
        let s = s.trim();
        if s.len() > MAX_DLUGOSC {
            return Err("adres za długi".into());
        }
        if s.bytes().any(|b| b <= b' ' || b == 0x7F) {
            return Err(format!("{s:?}: spacja albo znak sterujący w adresie"));
        }
        let (schemat, reszta) = s.split_once("://").ok_or_else(|| format!("{s}: brak http://"))?;
        match schemat.to_ascii_lowercase().as_str() {
            "http" => {}
            "https" => return Err(format!("{s}: https wymaga TLS — jeszcze nie (R3); spróbuj http://")),
            inny => return Err(format!("{s}: schemat {inny} nieobsługiwany")),
        }
        let (gospodarz, sciezka) = match reszta.find(['/', '?']) {
            Some(i) if reszta.as_bytes()[i] == b'/' => (&reszta[..i], reszta[i..].to_string()),
            Some(i) => (&reszta[..i], format!("/{}", &reszta[i..])),
            None => (reszta, "/".to_string()),
        };
        let sciezka = match sciezka.split_once('#') {
            Some((p, _)) => p.to_string(),
            None => sciezka,
        };
        if gospodarz.contains('@') {
            return Err(format!("{s}: użytkownik w adresie nieobsługiwany"));
        }
        if gospodarz.starts_with('[') {
            return Err(format!("{s}: IPv6 nieobsługiwane"));
        }
        let (host, port) = match gospodarz.rsplit_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().map_err(|_| format!("{s}: zły port"))?),
            None => (gospodarz, 80),
        };
        if host.is_empty() || port == 0 {
            return Err(format!("{s}: brak hosta albo port 0"));
        }
        Ok(Adres { host: host.to_ascii_lowercase(), port, sciezka })
    }

    /// Wartość nagłówka `Host`.
    pub fn naglowek_host(&self) -> String {
        if self.port == 80 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// `Location` z przekierowania: pełny adres albo ścieżka na tym samym hoście.
    pub fn dalej(&self, location: &str) -> Result<Adres, String> {
        let l = location.trim();
        if l.starts_with('/') && !l.starts_with("//") {
            let mut a = self.clone();
            a.sciezka = l.to_string();
            return Ok(a);
        }
        Adres::parsuj(l)
    }
}

impl std::fmt::Display for Adres {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "http://{}{}", self.naglowek_host(), self.sciezka)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poprawne() {
        let a = Adres::parsuj("http://Radio.Test:8000/strumien?x=1#frag").unwrap();
        assert_eq!(a, Adres { host: "radio.test".into(), port: 8000, sciezka: "/strumien?x=1".into() });
        assert_eq!(a.naglowek_host(), "radio.test:8000");
        let b = Adres::parsuj("http://10.0.2.2").unwrap();
        assert_eq!((b.port, b.sciezka.as_str(), b.naglowek_host().as_str()), (80, "/", "10.0.2.2"));
        assert_eq!(Adres::parsuj("http://h?q").unwrap().sciezka, "/?q");
        assert_eq!(b.to_string(), "http://10.0.2.2/");
    }

    #[test]
    fn odmowy() {
        assert!(Adres::parsuj("https://h/").unwrap_err().contains("TLS"));
        assert!(Adres::parsuj("ftp://h/").is_err());
        assert!(Adres::parsuj("h/x").is_err());
        assert!(Adres::parsuj("http://u:p@h/").is_err());
        assert!(Adres::parsuj("http://[::1]/").is_err());
        assert!(Adres::parsuj("http://h:0/").is_err());
        assert!(Adres::parsuj("http://h:99999/").is_err());
        assert!(Adres::parsuj("http:///x").is_err());
        assert!(Adres::parsuj("http://h/a b").is_err());
        assert!(Adres::parsuj("http://h/\r\nX: y").is_err());
    }

    #[test]
    fn przekierowania() {
        let a = Adres::parsuj("http://h:81/a").unwrap();
        assert_eq!(a.dalej("/b").unwrap().to_string(), "http://h:81/b");
        assert_eq!(a.dalej("http://inny/c").unwrap().to_string(), "http://inny/c");
        assert!(a.dalej("https://inny/").is_err());
        assert!(a.dalej("//inny/").is_err());
    }
}
