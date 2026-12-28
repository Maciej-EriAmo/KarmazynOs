//! Metadane ICY (SHOUTcast/Icecast): co `metaint` bajtów dźwięku stoi bajt
//! długości `n` i `16·n` bajtów tekstu, np. `StreamTitle='Artysta - Utwór';`.
//!
//! [`Icy`] wycina metadane ze strumienia i oddaje sam dźwięk. Tytuł trafia
//! do wspólnej komórki ([`Tytul`]) i do haka wołającego
//! ([`Tytul::przy_zmianie`]) — na płycie hak zapisuje atom w Store, więc
//! prawdą o tytule jest świat, a komórka to tylko szew crate'u. Tytuł to tekst od
//! obcego serwera: bez znaków sterujących (sekwencje ANSI w konsoli PID 1),
//! najwyżej [`MAX_TYTUL`] znaków.

use std::io::{self, Read};
use std::sync::{Arc, Mutex};

pub const MAX_TYTUL: usize = 200;
/// Największy rozsądny `icy-metaint` (Icecast daje 16000, SHOUTcast 8192).
pub const MAX_METAINT: usize = 256 * 1024;

type Hak = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
struct StanTytulu {
    teraz: Option<String>,
    zmian: u64,
    hak: Option<Hak>,
}

/// Bieżący tytuł strumienia, licznik zmian i hak wołającego.
#[derive(Default, Clone)]
pub struct Tytul(Arc<Mutex<StanTytulu>>);

impl Tytul {
    /// Hak wołany przy każdej zmianie tytułu (z wątku, który czyta strumień).
    /// Jeśli tytuł już jest, hak dostaje go od razu.
    pub fn przy_zmianie(&self, f: impl Fn(&str) + Send + Sync + 'static) {
        let hak: Hak = Arc::new(f);
        let teraz = {
            let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
            g.hak = Some(hak.clone());
            g.teraz.clone()
        };
        if let Some(t) = teraz {
            hak(&t);
        }
    }

    pub fn teraz(&self) -> Option<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).teraz.clone()
    }

    pub fn zmian(&self) -> u64 {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).zmian
    }

    fn ustaw(&self, t: String) {
        let hak = {
            let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if g.teraz.as_deref() == Some(t.as_str()) {
                return;
            }
            g.teraz = Some(t.clone());
            g.zmian += 1;
            g.hak.clone()
        };
        // hak poza zamkiem: może wejść w Store i wołać `teraz`
        if let Some(h) = hak {
            h(&t);
        }
    }
}

/// Tekst od serwera do pokazania: UTF-8 albo Latin-1, bez sterujących, przycięty.
pub fn bezpieczny(b: &[u8]) -> String {
    let s = match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| c as char).collect(),
    };
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_TYTUL)
        .collect()
}

/// `StreamTitle='…';` z bloku metadanych (zera dopełnienia na końcu).
pub fn tytul_z_metadanych(blok: &[u8]) -> Option<String> {
    let koniec = blok.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let blok = &blok[..koniec];
    let klucz = b"StreamTitle='";
    let start = blok.windows(klucz.len()).position(|w| w == klucz)? + klucz.len();
    let reszta = &blok[start..];
    // koniec wartości: `';` (apostrof w tytule jest dozwolony)
    let dl = reszta.windows(2).position(|w| w == b"';").unwrap_or(reszta.len());
    Some(bezpieczny(&reszta[..dl]))
}

pub struct Icy<R: Read> {
    wewn: R,
    metaint: usize,
    do_metadanych: usize,
    tytul: Tytul,
}

impl<R: Read> Icy<R> {
    pub fn new(wewn: R, metaint: usize, tytul: Tytul) -> Self {
        Self { wewn, metaint, do_metadanych: metaint, tytul }
    }

    /// Blok metadanych. `Ok(false)`: strumień skończył się tuż przed nim.
    fn metadane(&mut self) -> io::Result<bool> {
        let mut n = [0u8; 1];
        loop {
            match self.wewn.read(&mut n) {
                Ok(0) => return Ok(false),
                Ok(_) => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        // ucięcie wewnątrz bloku to błąd (read_exact: UnexpectedEof)
        let dl = n[0] as usize * 16;
        if dl > 0 {
            let mut blok = [0u8; 255 * 16];
            self.wewn.read_exact(&mut blok[..dl])?;
            if let Some(t) = tytul_z_metadanych(&blok[..dl]) {
                self.tytul.ustaw(t);
            }
        }
        self.do_metadanych = self.metaint;
        Ok(true)
    }
}

impl<R: Read> Read for Icy<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        // koniec strumienia tuż przed blokiem = koniec dźwięku
        if self.do_metadanych == 0 && !self.metadane()? {
            return Ok(0);
        }
        let ile = buf.len().min(self.do_metadanych);
        let n = self.wewn.read(&mut buf[..ile])?;
        self.do_metadanych -= n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strumień `dzwiek` z metadanymi co `co` bajtów.
    pub fn przeplec(dzwiek: &[u8], co: usize, tytuly: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for (i, kawalek) in dzwiek.chunks(co).enumerate() {
            out.extend_from_slice(kawalek);
            if kawalek.len() == co {
                let t = tytuly.get(i).copied().unwrap_or("");
                if t.is_empty() {
                    out.push(0);
                } else {
                    let mut m = format!("StreamTitle='{t}';StreamUrl='';").into_bytes();
                    m.resize(m.len().div_ceil(16) * 16, 0);
                    out.push((m.len() / 16) as u8);
                    out.extend_from_slice(&m);
                }
            }
        }
        out
    }

    #[test]
    fn wycina_metadane() {
        let dzwiek: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        let s = przeplec(&dzwiek, 1000, &["", "Pierwszy", "", "Rock'n'roll – Ząb", "x\u{1b}[31my"]);
        let t = Tytul::default();
        let mut out = Vec::new();
        let mut r = Icy::new(&s[..], 1000, t.clone());
        // małe odczyty: granica bloku w środku bufora
        let mut b = [0u8; 333];
        loop {
            let n = r.read(&mut b).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&b[..n]);
        }
        assert_eq!(out, dzwiek);
        assert_eq!(t.teraz().as_deref(), Some("x [31my"), "bez ESC");
        assert_eq!(t.zmian(), 3);
        // hak dostaje bieżący tytuł od razu i każdą zmianę
        let widziane = Arc::new(Mutex::new(Vec::new()));
        let w = widziane.clone();
        t.przy_zmianie(move |s| w.lock().unwrap().push(s.to_string()));
        t.ustaw("Nowy".into());
        t.ustaw("Nowy".into());
        assert_eq!(*widziane.lock().unwrap(), vec!["x [31my".to_string(), "Nowy".to_string()]);
    }

    #[test]
    fn tytuly() {
        assert_eq!(tytul_z_metadanych(b"StreamTitle='A - B';\0\0\0").as_deref(), Some("A - B"));
        assert_eq!(tytul_z_metadanych(b"StreamTitle='Don't';").as_deref(), Some("Don't"));
        assert_eq!(tytul_z_metadanych(b"StreamUrl='x';"), None);
        assert_eq!(tytul_z_metadanych(b"StreamTitle='bez ko\xf1ca").as_deref(), Some("bez koñca"));
        assert_eq!(tytul_z_metadanych(&[0u8; 32]), None);
        let dlugi = format!("StreamTitle='{}';", "ą".repeat(500));
        assert_eq!(tytul_z_metadanych(dlugi.as_bytes()).unwrap().chars().count(), MAX_TYTUL);
    }

    #[test]
    fn uciety_blok_to_blad() {
        let mut s = vec![7u8; 100];
        s.push(2); // zapowiada 32 B, jest 5
        s.extend_from_slice(b"Strea");
        let mut out = Vec::new();
        assert!(Icy::new(&s[..], 100, Tytul::default()).read_to_end(&mut out).is_err());
    }
}
