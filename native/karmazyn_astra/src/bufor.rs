//! Bufor tekstu z kursorem: linie znaków, pozycja (wiersz, kolumna w znakach),
//! znacznik zmian. Bez ekranu — przewijanie i rysowanie są w [`crate::Editor`].

pub struct Bufor {
    lines: Vec<Vec<char>>,
    cy: usize,
    cx: usize,
    dirty: bool,
}

impl Bufor {
    /// `\r` znika; końcowy `\n` nie robi pustej linii; pusty tekst = jedna pusta linia.
    pub fn new(text: &str) -> Self {
        let mut lines: Vec<Vec<char>> = text
            .replace('\r', "")
            .split('\n')
            .map(|l| l.chars().collect())
            .collect();
        if lines.len() > 1 && lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        Self { lines, cy: 0, cx: 0, dirty: false }
    }

    /// Tekst bez pustych linii na końcu, linie łączone `\n`.
    pub fn text(&self) -> String {
        let mut out: Vec<String> = self.lines.iter().map(|l| l.iter().collect()).collect();
        while out.len() > 1 && out.last().is_some_and(|l| l.is_empty()) {
            out.pop();
        }
        out.join("\n")
    }

    pub fn kursor(&self) -> (usize, usize) {
        (self.cy, self.cx)
    }

    pub fn zmieniony(&self) -> bool {
        self.dirty
    }

    pub fn zapisany(&mut self) {
        self.dirty = false;
    }

    pub fn liczba_linii(&self) -> usize {
        self.lines.len()
    }

    pub fn linia(&self, n: usize) -> Option<&[char]> {
        self.lines.get(n).map(Vec::as_slice)
    }

    fn clamp_cx(&mut self) {
        self.cx = self.cx.min(self.lines[self.cy].len());
    }

    pub fn wstaw(&mut self, c: char) {
        self.lines[self.cy].insert(self.cx, c);
        self.cx += 1;
        self.dirty = true;
    }

    pub fn nowa_linia(&mut self) {
        let rest = self.lines[self.cy].split_off(self.cx);
        self.lines.insert(self.cy + 1, rest);
        self.cy += 1;
        self.cx = 0;
        self.dirty = true;
    }

    /// Backspace: znak przed kursorem albo sklejenie z poprzednią linią.
    pub fn usun_wstecz(&mut self) {
        if self.cx > 0 {
            self.cx -= 1;
            self.lines[self.cy].remove(self.cx);
            self.dirty = true;
        } else if self.cy > 0 {
            let line = self.lines.remove(self.cy);
            self.cy -= 1;
            self.cx = self.lines[self.cy].len();
            self.lines[self.cy].extend(line);
            self.dirty = true;
        }
    }

    /// Delete: znak pod kursorem albo sklejenie z następną linią.
    pub fn usun_naprzod(&mut self) {
        if self.cx < self.lines[self.cy].len() {
            self.lines[self.cy].remove(self.cx);
            self.dirty = true;
        } else if self.cy + 1 < self.lines.len() {
            let next = self.lines.remove(self.cy + 1);
            self.lines[self.cy].extend(next);
            self.dirty = true;
        }
    }

    /// ^K: usuwa bieżącą linię (ostatnią tylko czyści).
    pub fn usun_linie(&mut self) {
        if self.lines.len() > 1 {
            self.lines.remove(self.cy);
            if self.cy >= self.lines.len() {
                self.cy = self.lines.len() - 1;
            }
        } else {
            self.lines[0].clear();
        }
        self.clamp_cx();
        self.dirty = true;
    }

    pub fn w_lewo(&mut self) {
        if self.cx > 0 {
            self.cx -= 1;
        } else if self.cy > 0 {
            self.cy -= 1;
            self.cx = self.lines[self.cy].len();
        }
    }

    pub fn w_prawo(&mut self) {
        if self.cx < self.lines[self.cy].len() {
            self.cx += 1;
        } else if self.cy + 1 < self.lines.len() {
            self.cy += 1;
            self.cx = 0;
        }
    }

    pub fn w_gore(&mut self, o: usize) {
        if o > 0 && self.cy > 0 {
            self.cy = self.cy.saturating_sub(o);
            self.clamp_cx();
        }
    }

    pub fn w_dol(&mut self, o: usize) {
        if o > 0 && self.cy + 1 < self.lines.len() {
            self.cy = (self.cy + o).min(self.lines.len() - 1);
            self.clamp_cx();
        }
    }

    pub fn poczatek_linii(&mut self) {
        self.cx = 0;
    }

    pub fn koniec_linii(&mut self) {
        self.cx = self.lines[self.cy].len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tekst_w_obie_strony() {
        assert_eq!(Bufor::new("a\r\nb\n").text(), "a\nb");
        assert_eq!(Bufor::new("").liczba_linii(), 1);
        assert_eq!(Bufor::new("x\n\n\n").text(), "x");
    }

    #[test]
    fn ruch_przycina_kolumne() {
        let mut b = Bufor::new("długa linia\nkr");
        b.koniec_linii();
        b.w_dol(1);
        assert_eq!(b.kursor(), (1, 2));
        b.w_gore(5);
        assert_eq!(b.kursor(), (0, 2));
        b.w_dol(9);
        assert_eq!(b.kursor(), (1, 2));
        assert!(!b.zmieniony());
    }
}
