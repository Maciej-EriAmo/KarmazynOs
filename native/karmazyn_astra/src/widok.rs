//! Widok: ekran jako siatka komórek (znak + styl). To szew do grafiki —
//! konsola rysuje siatkę sekwencjami ANSI ([`Ansi`]), a okno graficzne
//! (krok G planu) narysuje tę samą siatkę bez zmian w logice edytora.

/// Wygląd komórki. Kolory składni dojdą w A2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Styl {
    #[default]
    Zwykly,
    /// Odwrócone kolory (pasek stanu).
    Odwrocony,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Komorka {
    pub znak: char,
    pub styl: Styl,
}

/// Wiersze ekranu i pozycja kursora (wiersz, kolumna od 0).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Siatka {
    pub wiersze: Vec<Vec<Komorka>>,
    pub kursor: (usize, usize),
}

impl Siatka {
    /// Wiersz z tekstu w jednym stylu.
    pub fn wiersz(tekst: impl IntoIterator<Item = char>, styl: Styl) -> Vec<Komorka> {
        tekst.into_iter().map(|znak| Komorka { znak, styl }).collect()
    }
}

/// Rysowanie siatki na terminalu ANSI. Pamięta ostatnio narysowane wiersze
/// i wysyła tylko zmienione (po serialu 115200 cały ekran 80×24 to do
/// ~2 KB, linia z paskiem stanu ~150 B). Pierwszy rysunek i
/// [`Ansi::uniewaznij`] rysują wszystko.
#[derive(Default)]
pub struct Ansi {
    narysowane: Vec<Option<String>>,
}

/// Wiersz siatki jako tekst ANSI (styl włączany i wyłączany przy zmianie).
fn wiersz_ansi(w: &[Komorka]) -> String {
    let mut out = String::new();
    let mut styl = Styl::Zwykly;
    for k in w {
        if k.styl != styl {
            out.push_str(match k.styl {
                Styl::Odwrocony => "\x1b[7m",
                Styl::Zwykly => "\x1b[0m",
            });
            styl = k.styl;
        }
        out.push(k.znak);
    }
    if styl != Styl::Zwykly {
        out.push_str("\x1b[0m");
    }
    out
}

impl Ansi {
    pub fn rysuj(&mut self, s: &Siatka) -> String {
        if self.narysowane.len() != s.wiersze.len() {
            self.narysowane = vec![None; s.wiersze.len()];
        }
        let mut out = String::from("\x1b[?25l");
        for (r, w) in s.wiersze.iter().enumerate() {
            let tekst = wiersz_ansi(w);
            if self.narysowane[r].as_deref() == Some(tekst.as_str()) {
                continue;
            }
            out.push_str(&format!("\x1b[{};1H{tekst}\x1b[K", r + 1));
            self.narysowane[r] = Some(tekst);
        }
        out.push_str(&format!("\x1b[{};{}H\x1b[?25h", s.kursor.0 + 1, s.kursor.1 + 1));
        out
    }

    /// Następne [`Ansi::rysuj`] rysuje cały ekran.
    pub fn uniewaznij(&mut self) {
        self.narysowane.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_w_ansi() {
        let mut w = Siatka::wiersz("ab".chars(), Styl::Zwykly);
        w.extend(Siatka::wiersz("CD".chars(), Styl::Odwrocony));
        w.extend(Siatka::wiersz("e".chars(), Styl::Zwykly));
        assert_eq!(wiersz_ansi(&w), "ab\x1b[7mCD\x1b[0me");
        assert_eq!(wiersz_ansi(&Siatka::wiersz("X".chars(), Styl::Odwrocony)), "\x1b[7mX\x1b[0m");
    }
}
