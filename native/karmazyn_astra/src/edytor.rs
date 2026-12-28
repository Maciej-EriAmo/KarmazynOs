//! Edytor: bufor + przewijanie + pasek stanu, wynik jako [`Siatka`].
//! Klawisz → [`Action`]; zapis i wyjście obsługuje wołający (skóra).
//!
//! Dla kodu ([`Editor::z_jezykiem`]: Lua, Lisp, `.ksh`): numery linii,
//! kolory składni, para nawiasu pod kursorem, auto-wcięcie, komentarz linii
//! (^_ / Ctrl+/). Zawsze: ^F szukaj, ^N / F3 następne, ^G idź do linii;
//! pytanie w dolnym wierszu kończy Enter, anuluje ^C (albo ^Q).

use crate::bufor::Bufor;
use crate::klawisze::Key;
use crate::skladnia::{dopasuj, koloruj, Jezyk};
use crate::widok::{Ansi, Komorka, Siatka, Styl};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    Save,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pytanie {
    Szukaj,
    Linia,
}

const POMOC: &str = "^S zapisz  ^Q wyjdź  ^F szukaj  ^G linia  ^K usuń linię  ^L odśwież";

pub struct Editor {
    bufor: Bufor,
    jezyk: Jezyk,
    top: usize,
    left: usize,
    rows: usize,
    cols: usize,
    title: String,
    quit_armed: bool,
    message: String,
    /// Pytanie w dolnym wierszu i wpisywana odpowiedź.
    pytanie: Option<(Pytanie, String)>,
    szukane: String,
    ansi: Ansi,
}

impl Editor {
    /// Zwykły tekst: bez marginesu i kolorów.
    pub fn new(title: &str, text: &str, rows: usize, cols: usize) -> Self {
        Self::z_jezykiem(title, text, rows, cols, Jezyk::Tekst)
    }

    pub fn z_jezykiem(title: &str, text: &str, rows: usize, cols: usize, jezyk: Jezyk) -> Self {
        Editor {
            bufor: Bufor::new(text),
            jezyk,
            top: 0,
            left: 0,
            rows: rows.max(3),
            cols: cols.max(10),
            title: title.to_string(),
            quit_armed: false,
            message: if jezyk == Jezyk::Tekst {
                "^S zapisz  ^Q wyjdź  ^K usuń linię  ^L odśwież".into()
            } else {
                format!("{POMOC}  ^_ komentarz")
            },
            pytanie: None,
            szukane: String::new(),
            ansi: Ansi::default(),
        }
    }

    pub fn text(&self) -> String {
        self.bufor.text()
    }

    /// (wiersz, kolumna) kursora w tekście, od 0.
    pub fn cursor(&self) -> (usize, usize) {
        self.bufor.kursor()
    }

    pub fn is_dirty(&self) -> bool {
        self.bufor.zmieniony()
    }

    /// Po zapisie: czysty bufor i komunikat w pasku.
    pub fn saved(&mut self, message: &str) {
        self.bufor.zapisany();
        self.message = message.to_string();
    }

    pub fn set_message(&mut self, message: &str) {
        self.message = message.to_string();
    }

    fn text_rows(&self) -> usize {
        self.rows - 2
    }

    /// Szerokość marginesu z numerami (0 dla zwykłego tekstu).
    fn margines(&self) -> usize {
        if self.jezyk == Jezyk::Tekst {
            0
        } else {
            self.bufor.liczba_linii().to_string().len() + 1
        }
    }

    fn tekst_cols(&self) -> usize {
        self.cols.saturating_sub(self.margines()).max(1)
    }

    fn znajdz(&mut self) {
        match self.bufor.szukaj(&self.szukane) {
            Some(((y, x), zawiniete)) => {
                self.bufor.ustaw_kursor(y, x);
                self.message = if zawiniete {
                    format!("„{}” — od początku", self.szukane)
                } else {
                    format!("„{}”", self.szukane)
                };
            }
            None => self.message = format!("Nie znaleziono: {}", self.szukane),
        }
    }

    fn komentuj(&mut self) {
        let Some(znak) = self.jezyk.komentarz() else {
            self.message = "Zwykły tekst nie ma komentarzy".into();
            return;
        };
        let (y, _) = self.bufor.kursor();
        let l: Vec<char> = self.bufor.linia(y).unwrap_or_default().to_vec();
        let wciecie = l.iter().take_while(|c| c.is_whitespace()).count();
        let reszta: String = l[wciecie..].iter().collect();
        let goly = znak.trim_end();
        if reszta.starts_with(znak) {
            self.bufor.usun_w(y, wciecie, znak.chars().count());
        } else if reszta.starts_with(goly) {
            self.bufor.usun_w(y, wciecie, goly.chars().count());
        } else {
            self.bufor.wstaw_w(y, wciecie, znak);
        }
    }

    /// Klawisz, gdy w dolnym wierszu jest pytanie.
    fn odpowiedz(&mut self, key: Key) {
        let Some((rodzaj, mut t)) = self.pytanie.take() else {
            return;
        };
        match key {
            Key::Char(c) if t.chars().count() < 200 => t.push(c),
            Key::Backspace => {
                t.pop();
            }
            Key::Enter => {
                match rodzaj {
                    Pytanie::Szukaj => {
                        if !t.is_empty() {
                            self.szukane = t;
                        }
                        self.znajdz();
                    }
                    Pytanie::Linia => match t.trim().parse::<usize>() {
                        Ok(n) if n >= 1 => {
                            self.bufor.ustaw_kursor(n - 1, 0);
                            self.message = format!("Linia {}", self.bufor.kursor().0 + 1);
                        }
                        _ => self.message = format!("Zły numer linii: {t}"),
                    },
                }
                return;
            }
            Key::Cancel | Key::Quit => {
                self.message = "Anulowano".into();
                return;
            }
            _ => {}
        }
        self.pytanie = Some((rodzaj, t));
    }

    pub fn handle(&mut self, key: Key) -> Action {
        if key != Key::Quit {
            self.quit_armed = false;
        }
        if self.pytanie.is_some() {
            self.odpowiedz(key);
            return Action::None;
        }
        let kod = self.jezyk != Jezyk::Tekst;
        let b = &mut self.bufor;
        match key {
            Key::Char(c) => b.wstaw(c),
            Key::Tab => {
                for _ in 0..4 {
                    b.wstaw(' ');
                }
            }
            Key::Enter if kod => b.nowa_linia_z_wcieciem(),
            Key::Enter => b.nowa_linia(),
            Key::Backspace => b.usun_wstecz(),
            Key::Delete => b.usun_naprzod(),
            Key::KillLine => b.usun_linie(),
            Key::Left => b.w_lewo(),
            Key::Right => b.w_prawo(),
            Key::Up => b.w_gore(1),
            Key::Down => b.w_dol(1),
            Key::Home => b.poczatek_linii(),
            Key::End => b.koniec_linii(),
            Key::PageUp => {
                let h = self.rows - 2;
                self.bufor.w_gore(h);
            }
            Key::PageDown => {
                let h = self.rows - 2;
                self.bufor.w_dol(h);
            }
            Key::Find => self.pytanie = Some((Pytanie::Szukaj, String::new())),
            Key::FindNext if self.szukane.is_empty() => self.pytanie = Some((Pytanie::Szukaj, String::new())),
            Key::FindNext => self.znajdz(),
            Key::GotoLine => self.pytanie = Some((Pytanie::Linia, String::new())),
            Key::Comment => self.komentuj(),
            Key::Save => return Action::Save,
            Key::Quit => {
                if !self.bufor.zmieniony() || self.quit_armed {
                    return Action::Quit;
                }
                self.quit_armed = true;
                self.message = "Niezapisane zmiany. ^Q jeszcze raz = wyjdź bez zapisu, ^S = zapisz".into();
            }
            Key::Redraw => self.invalidate(),
            Key::Cancel | Key::Ignore => {}
        }
        Action::None
    }

    fn scroll(&mut self) {
        let h = self.text_rows();
        let w = self.tekst_cols();
        let (cy, cx) = self.bufor.kursor();
        if cy < self.top {
            self.top = cy;
        } else if cy >= self.top + h {
            self.top = cy + 1 - h;
        }
        if cx < self.left {
            self.left = cx;
        } else if cx >= self.left + w {
            self.left = cx + 1 - w;
        }
    }

    /// Ekran jako siatka: margines z numerami (kod), tekst w kolorach
    /// składni, pasek stanu (odwrócony), komunikat albo pytanie. Przewija do
    /// kursora. To samo dostaje konsola i (później) okno graficzne.
    pub fn siatka(&mut self) -> Siatka {
        self.scroll();
        let m = self.margines();
        let w = self.tekst_cols();
        let style = koloruj(self.bufor.linie(), self.jezyk);
        let mut style = style;
        if self.jezyk != Jezyk::Tekst {
            if let Some(para) = dopasuj(self.bufor.linie(), &style, self.bufor.kursor()) {
                for (y, x) in para {
                    style[y][x] = Styl::Para;
                }
            }
        }
        let mut wiersze = Vec::with_capacity(self.rows);
        for r in 0..self.text_rows() {
            let n = self.top + r;
            let wiersz = match self.bufor.linia(n) {
                Some(line) => {
                    let mut wiersz = if m > 0 { Siatka::wiersz(format!("{:>1$} ", n + 1, m - 1).chars(), Styl::Numer) } else { Vec::new() };
                    wiersz.extend(
                        line.iter()
                            .zip(style[n].iter())
                            .skip(self.left)
                            .take(w)
                            .map(|(&znak, &styl)| Komorka { znak, styl }),
                    );
                    wiersz
                }
                None => Siatka::wiersz("~".chars(), Styl::Zwykly),
            };
            wiersze.push(wiersz);
        }
        let (cy, cx) = self.bufor.kursor();
        let status = format!(
            " {}{}  L{}:{}  ({} linii)",
            self.title,
            if self.bufor.zmieniony() { " [+]" } else { "" },
            cy + 1,
            cx + 1,
            self.bufor.liczba_linii()
        );
        let status: String = status.chars().take(self.cols).collect();
        let pad = self.cols.saturating_sub(status.chars().count());
        wiersze.push(Siatka::wiersz(status.chars().chain(std::iter::repeat_n(' ', pad)), Styl::Odwrocony));
        let kursor = match &self.pytanie {
            Some((rodzaj, t)) => {
                let p = match rodzaj {
                    Pytanie::Szukaj => format!("Szukaj (^C anuluj): {t}"),
                    Pytanie::Linia => format!("Idź do linii: {t}"),
                };
                let p: String = p.chars().take(self.cols).collect();
                let k = p.chars().count().min(self.cols - 1);
                wiersze.push(Siatka::wiersz(p.chars(), Styl::Zwykly));
                (self.rows - 1, k)
            }
            None => {
                wiersze.push(Siatka::wiersz(self.message.chars().take(self.cols), Styl::Zwykly));
                (cy - self.top, m + cx - self.left)
            }
        };
        Siatka { wiersze, kursor }
    }

    /// Siatka jako ANSI, tylko zmienione wiersze (patrz [`Ansi`]).
    pub fn render(&mut self) -> String {
        let s = self.siatka();
        self.ansi.rysuj(&s)
    }

    /// Następny `render` rysuje cały ekran (np. po wyczyszczeniu terminala).
    pub fn invalidate(&mut self) {
        self.ansi.uniewaznij();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::klawisze::parse_keys;
    use crate::skladnia::Jezyk;

    fn feed(ed: &mut Editor, bytes: &[u8]) -> Vec<Action> {
        let mut pending = Vec::new();
        parse_keys(bytes, &mut pending)
            .into_iter()
            .map(|k| ed.handle(k))
            .collect()
    }

    #[test]
    fn edits_with_cursor() {
        let mut ed = Editor::new("bin/x", "return 1\n", 10, 40);
        assert_eq!(ed.text(), "return 1");
        // koniec linii, Backspace, wpisz 2, Enter z podziałem w środku
        feed(&mut ed, b"\x1b[F\x7f2");
        assert_eq!(ed.text(), "return 2");
        feed(&mut ed, b"\x1b[H\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\r");
        assert_eq!(ed.text(), "return\n 2");
        assert_eq!(ed.cursor(), (1, 0));
        // Backspace na początku linii skleja z poprzednią
        feed(&mut ed, b"\x7f");
        assert_eq!(ed.text(), "return 2");
        assert_eq!(ed.cursor(), (0, 6));
        // nowa linia nad: Home, Enter, w górę, wpisz
        feed(&mut ed, b"\x1b[H\r\x1b[Alocal a = ...");
        assert_eq!(ed.text(), "local a = ...\nreturn 2");
        // Delete na końcu linii skleja z następną, ^K usuwa linię
        feed(&mut ed, b"\x1b[F\x1b[3~");
        assert_eq!(ed.text(), "local a = ...return 2");
        feed(&mut ed, b"\x0b");
        assert_eq!(ed.text(), "");
        assert!(ed.is_dirty());
    }

    #[test]
    fn quit_asks_twice_when_dirty() {
        let mut ed = Editor::new("lib/m", "", 10, 40);
        assert_eq!(feed(&mut ed, b"\x11"), vec![Action::Quit]);
        let mut ed = Editor::new("lib/m", "", 10, 40);
        feed(&mut ed, b"x");
        assert_eq!(feed(&mut ed, b"\x11"), vec![Action::None]);
        assert_eq!(feed(&mut ed, b"\x11"), vec![Action::Quit]);
        // inny klawisz rozbraja drugie ^Q
        feed(&mut ed, b"\x11y\x11");
        assert!(ed.is_dirty());
        assert_eq!(feed(&mut ed, b"\x13"), vec![Action::Save]);
        ed.saved("ok");
        assert_eq!(feed(&mut ed, b"\x11"), vec![Action::Quit]);
    }

    #[test]
    fn render_scrolls_to_cursor() {
        let text: Vec<String> = (1..=30).map(|n| format!("linia {n}")).collect();
        let mut ed = Editor::new("bin/d", &text.join("\n"), 6, 40);
        let first = ed.render();
        assert!(first.contains("linia 1\x1b[K"), "{first}");
        assert!(first.contains("bin/d  L1:1  (30 linii)"), "{first}");
        feed(&mut ed, b"\x1b[6~\x1b[6~");
        let after = ed.render();
        assert_eq!(ed.cursor(), (8, 0));
        assert!(after.contains("linia 9\x1b[K"), "{after}");
        assert!(!after.contains("linia 1\x1b[K"), "{after}");
        // kursor na ekranie: 4 wiersze tekstu, linia 9 na dole → wiersz 4
        assert!(after.ends_with("\x1b[4;1H\x1b[?25h"), "{after}");
    }

    #[test]
    fn render_sends_only_changed_rows() {
        let text: Vec<String> = (1..=30).map(|n| format!("linia numer {n}")).collect();
        let mut ed = Editor::new("bin/d", &text.join("\n"), 24, 80);
        let full = ed.render();
        assert!(full.len() > 600, "pierwszy rysunek: {}", full.len());

        // bez zmian: żaden wiersz, tylko kursor
        let idle = ed.render();
        assert_eq!(idle, "\x1b[?25l\x1b[1;1H\x1b[?25h");

        // znak w linii 1: linia 1 i pasek stanu (wiersz 23), komunikat bez zmian
        feed(&mut ed, b"X");
        let typed = ed.render();
        assert!(typed.contains("\x1b[1;1HXlinia numer 1\x1b[K"), "{typed}");
        assert!(typed.contains("\x1b[23;1H"), "{typed}");
        assert!(!typed.contains("\x1b[2;1H"), "{typed}");
        assert!(!typed.contains("\x1b[24;1H"), "{typed}");
        assert!(typed.len() < 200, "po znaku: {} B", typed.len());

        // sama strzałka: tylko pasek stanu (pozycja kursora)
        feed(&mut ed, b"\x1b[B");
        let moved = ed.render();
        assert!(!moved.contains("linia"), "{moved}");
        assert!(moved.contains("L2:2"), "{moved}");

        // ^L: znowu cały ekran
        assert_eq!(feed(&mut ed, b"\x0c"), vec![Action::None]);
        assert!(ed.render().len() > 600);
    }

    #[test]
    fn kod_margines_kolory_para() {
        let mut ed = Editor::z_jezykiem("bin/x", "local t = f(1)\nreturn t", 6, 40, Jezyk::Lua);
        let r = ed.render();
        // margines z numerem, słowo kluczowe, liczba
        assert!(r.contains("\x1b[1;1H\x1b[34m1 \x1b[0m\x1b[1;33mlocal\x1b[0m t = f(\x1b[35m1\x1b[0m)\x1b[K"), "{r:?}");
        assert!(r.ends_with("\x1b[1;3H\x1b[?25h"), "kursor za marginesem: {r:?}");
        // kursor na `(`: oba nawiasy podświetlone
        feed(&mut ed, b"\x1b[F\x1b[D\x1b[D\x1b[D");
        let r = ed.render();
        assert!(r.contains("f\x1b[1;7m(\x1b[0m\x1b[35m1\x1b[0m\x1b[1;7m)\x1b[0m"), "{r:?}");
    }

    #[test]
    fn komentarz_i_wciecie() {
        let mut ed = Editor::z_jezykiem("bin/x", "  if x then", 6, 40, Jezyk::Lua);
        feed(&mut ed, b"\x1f");
        assert_eq!(ed.text(), "  -- if x then");
        feed(&mut ed, b"\x1f");
        assert_eq!(ed.text(), "  if x then");
        // Enter na końcu: wcięcie poprzedniej linii
        feed(&mut ed, b"\x1b[Fy = 1");
        assert_eq!(ed.text(), "  if x theny = 1");
        feed(&mut ed, b"\x1b[F\rz");
        assert_eq!(ed.text(), "  if x theny = 1\n  z");
        // zwykły tekst: bez wcięcia i bez komentarzy
        let mut t = Editor::new("n", "  a", 6, 40);
        feed(&mut t, b"\x1b[F\rb\x1f");
        assert_eq!(t.text(), "  a\nb");
    }

    #[test]
    fn szukaj_i_linia_w_pytaniu() {
        let tekst: Vec<String> = (1..=20).map(|n| format!("wiersz {n}")).collect();
        let mut ed = Editor::new("n", &tekst.join("\n"), 8, 40);
        // ^F, wpisz, Enter: kursor na trafieniu
        feed(&mut ed, b"\x06rsz 1");
        let r = ed.render();
        assert!(r.contains("Szukaj (^C anuluj): rsz 1"), "{r:?}");
        feed(&mut ed, b"\r");
        assert_eq!(ed.cursor(), (0, 3), "wiersz 1 (za kursorem)");
        // ^N: następne (wiersz 10, 11), potem zawinięcie
        feed(&mut ed, b"\x0e");
        assert_eq!(ed.cursor(), (9, 3));
        feed(&mut ed, b"\x0e");
        assert_eq!(ed.cursor(), (10, 3));
        for _ in 0..9 {
            feed(&mut ed, b"\x0e");
        }
        assert_eq!(ed.cursor(), (0, 3), "zawinięte: wiersz 1");
        // ^G 15 Enter
        feed(&mut ed, b"\x0715\r");
        assert_eq!(ed.cursor(), (14, 0));
        // ^C anuluje, tekst bez zmian
        feed(&mut ed, b"\x07ab\x03");
        assert_eq!(ed.cursor(), (14, 0));
        assert!(!ed.is_dirty());
        // ^F bez trafienia
        feed(&mut ed, b"\x06zzz\r");
        assert!(ed.render().contains("Nie znaleziono: zzz"));
    }
}

