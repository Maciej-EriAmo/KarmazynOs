//! Czytnik bitów (najstarszy bit pierwszy). Czytanie za końcem daje zera
//! i nie panikuje; [`Bity::za_koncem`] mówi, że dane się skończyły.

pub struct Bity<'a> {
    dane: &'a [u8],
    poz: usize,
}

impl<'a> Bity<'a> {
    pub fn new(dane: &'a [u8]) -> Self {
        Self { dane, poz: 0 }
    }

    /// Pozycja w bitach od początku.
    pub fn poz(&self) -> usize {
        self.poz
    }

    pub fn ustaw(&mut self, poz: usize) {
        self.poz = poz;
    }

    pub fn dlugosc(&self) -> usize {
        self.dane.len() * 8
    }

    #[cfg(test)]
    pub fn za_koncem(&self) -> bool {
        self.poz > self.dlugosc()
    }

    pub fn bit(&mut self) -> u32 {
        let bajt = self.poz / 8;
        let b = match self.dane.get(bajt) {
            Some(v) => (v >> (7 - (self.poz % 8))) & 1,
            None => 0,
        };
        self.poz += 1;
        b as u32
    }

    /// Do 32 bitów.
    pub fn czytaj(&mut self, n: u32) -> u32 {
        debug_assert!(n <= 32);
        let mut v: u32 = 0;
        for _ in 0..n {
            v = (v << 1) | self.bit();
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn czyta_od_najstarszego_bitu() {
        let d = [0b1010_0000u8, 0xFF];
        let mut b = Bity::new(&d);
        assert_eq!(b.czytaj(3), 0b101);
        assert_eq!(b.czytaj(5), 0);
        assert_eq!(b.czytaj(8), 0xFF);
        assert!(!b.za_koncem());
        assert_eq!(b.czytaj(4), 0);
        assert!(b.za_koncem());
    }
}
