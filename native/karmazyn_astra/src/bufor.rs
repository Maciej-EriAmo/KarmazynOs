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

    pub fn linie(&self) -> &[Vec<char>] {
        &self.lines
    }

    /// Kursor w (wiersz, kolumna), przycięty do tekstu.
    pub fn ustaw_kursor(&mut self, y: usize, x: usize) {
        self.cy = y.min(self.lines.len() - 1);
        self.cx = x.min(self.lines[self.cy].len());
    }

    /// Wstawia `t` w linii `y` od kolumny `x`; kursor w tej linii za `x` przesuwa się.
    pub fn wstaw_w(&mut self, y: usize, x: usize, t: &str) {
        let n = t.chars().count();
        let l = &mut self.lines[y];
        let x = x.min(l.len());
        l.splice(x..x, t.chars());
        if self.cy == y && self.cx >= x {
            self.cx += n;
        }
        self.dirty = true;
    }

    /// Usuwa `n` znaków z linii `y` od kolumny `x`; kursor zostaje w tekście.
    pub fn usun_w(&mut self, y: usize, x: usize, n: usize) {
        let l = &mut self.lines[y];
        let k = (x + n).min(l.len());
        if x >= k {
            return;
        }
        l.drain(x..k);
        if self.cy == y && self.cx > x {
            self.cx = self.cx.saturating_sub(k - x).max(x);
        }
        self.dirty = true;
    }

    /// Następne wystąpienie `wzor` (bez wielkości liter) za kursorem, z
    /// zawinięciem na początek. Zwraca pozycję i czy zawinięto.
    pub fn szukaj(&self, wzor: &str) -> Option<((usize, usize), bool)> {
        let w: Vec<char> = wzor.to_lowercase().chars().collect();
        if w.is_empty() {
            return None;
        }
        let n = self.lines.len();
        // krok 0: bieżąca linia za kursorem; 1..n-1: kolejne linie (z zawinięciem);
        // krok n: bieżąca linia od początku do kursora włącznie
        for krok in 0..=n {
            let y = (self.cy + krok) % n;
            let l: Vec<char> = self.lines[y].iter().flat_map(|c| c.to_lowercase()).collect();
            if l.len() != self.lines[y].len() {
                // znak, który po zmniejszeniu zmienia długość: kolumny by się rozjechały
                continue;
            }
            let (od, do_) = match krok {
                0 => (self.cx + 1, l.len()),
                k if k == n => (0, (self.cx + 1).min(l.len())),
                _ => (0, l.len()),
            };
            let znalezione = (od..do_).find(|&x| x + w.len() <= l.len() && l[x..x + w.len()] == w[..]);
            if let Some(x) = znalezione {
                return Some(((y, x), self.cy + krok >= n));
            }
        }
        None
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

    /// Enter z auto-wcięciem: nowa linia dostaje wcięcie bieżącej.
    pub fn nowa_linia_z_wcieciem(&mut self) {
        let wciecie: String = self.lines[self.cy][..self.cx].iter().take_while(|c| **c == ' ' || **c == '\t').collect();
        self.nowa_linia();
        let y = self.cy;
        self.wstaw_w(y, 0, &wciecie);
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
    fn szukanie_z_zawinieciem() {
        let mut b = Bufor::new("Ala ma kota\nkot ma Alę\nnic");
        assert_eq!(b.szukaj("KOT"), Some(((0, 7), false)));
        b.ustaw_kursor(0, 7);
        assert_eq!(b.szukaj("kot"), Some(((1, 0), false)));
        b.ustaw_kursor(1, 0);
        assert_eq!(b.szukaj("kota"), Some(((0, 7), true)), "zawinięte na początek");
        assert_eq!(b.szukaj("brak"), None);
        assert_eq!(b.szukaj(""), None);
        // jedyne wystąpienie pod kursorem: znalezione po pełnym obiegu
        b.ustaw_kursor(2, 0);
        assert_eq!(b.szukaj("nic"), Some(((2, 0), true)));
    }

    #[test]
    fn wciecie_i_wstawianie() {
        let mut b = Bufor::new("    if x then");
        b.koniec_linii();
        b.nowa_linia_z_wcieciem();
        assert_eq!(b.kursor(), (1, 4));
        b.wstaw_w(1, 0, "-- ");
        assert_eq!(b.kursor(), (1, 7));
        b.usun_w(1, 0, 3);
        assert_eq!((b.text().as_str(), b.kursor()), ("    if x then\n    ", (1, 4)));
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
