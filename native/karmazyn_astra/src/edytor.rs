//! Edytor: bufor + przewijanie + pasek stanu, wynik jako [`Siatka`].
//! Klawisz → [`Action`]; zapis i wyjście obsługuje wołający (skóra).

use crate::bufor::Bufor;
use crate::klawisze::Key;
use crate::widok::{Ansi, Siatka, Styl};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    Save,
    Quit,
}

pub struct Editor {
    bufor: Bufor,
    top: usize,
    left: usize,
    rows: usize,
    cols: usize,
    title: String,
    quit_armed: bool,
    message: String,
    ansi: Ansi,
}

impl Editor {
    pub fn new(title: &str, text: &str, rows: usize, cols: usize) -> Self {
        Editor {
            bufor: Bufor::new(text),
            top: 0,
            left: 0,
            rows: rows.max(3),
            cols: cols.max(10),
            title: title.to_string(),
            quit_armed: false,
            message: "^S zapisz  ^Q wyjdź  ^K usuń linię  ^L odśwież".into(),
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

    pub fn handle(&mut self, key: Key) -> Action {
        if key != Key::Quit {
            self.quit_armed = false;
        }
        let b = &mut self.bufor;
        match key {
            Key::Char(c) => b.wstaw(c),
            Key::Tab => {
                for _ in 0..4 {
                    b.wstaw(' ');
                }
            }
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
            Key::Save => return Action::Save,
            Key::Quit => {
                if !self.bufor.zmieniony() || self.quit_armed {
                    return Action::Quit;
                }
                self.quit_armed = true;
                self.message = "Niezapisane zmiany. ^Q jeszcze raz = wyjdź bez zapisu, ^S = zapisz".into();
            }
            Key::Redraw => self.invalidate(),
            Key::Ignore => {}
        }
        Action::None
    }

    fn scroll(&mut self) {
        let h = self.text_rows();
        let (cy, cx) = self.bufor.kursor();
        if cy < self.top {
            self.top = cy;
        } else if cy >= self.top + h {
            self.top = cy + 1 - h;
        }
        if cx < self.left {
            self.left = cx;
        } else if cx >= self.left + self.cols {
            self.left = cx + 1 - self.cols;
        }
    }

    /// Ekran jako siatka: tekst, pasek stanu (odwrócony), komunikat. Przewija
    /// do kursora. To samo dostaje konsola i (później) okno graficzne.
    pub fn siatka(&mut self) -> Siatka {
        self.scroll();
        let mut wiersze = Vec::with_capacity(self.rows);
        for r in 0..self.text_rows() {
            let w = match self.bufor.linia(self.top + r) {
                Some(line) => Siatka::wiersz(line.iter().copied().skip(self.left).take(self.cols), Styl::Zwykly),
                None => Siatka::wiersz("~".chars(), Styl::Zwykly),
            };
            wiersze.push(w);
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
        wiersze.push(Siatka::wiersz(self.message.chars().take(self.cols), Styl::Zwykly));
        Siatka { wiersze, kursor: (cy - self.top, cx - self.left) }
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
}
