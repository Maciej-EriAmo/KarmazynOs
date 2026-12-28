//! Składnia: styl każdego znaku tekstu dla Lua, Lisp i `.ksh` (bez
//! Pygments, jak w AstraEdit 4.7) oraz dopasowanie nawiasów.
//!
//! Kolorowanie idzie od początku tekstu, bo długie napisy i komentarze Lua
//! (`[[ … ]]`, `--[==[ … ]==]`) przechodzą przez linie. Nawiasy liczą się
//! tylko w kodzie — nie w napisach i komentarzach.

use crate::widok::Styl;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Jezyk {
    Lua,
    Lisp,
    Ksh,
    /// Zwykły tekst: bez kolorów i bez znaku komentarza.
    Tekst,
}

const LUA_SLOWA: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in",
    "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];
const LISP_SLOWA: &[&str] = &[
    "define", "lambda", "let", "let*", "if", "cond", "else", "quote", "begin", "set!", "and", "or",
    "defun", "defmacro", "progn", "setq", "nil", "t",
];

impl Jezyk {
    /// Z rodzaju pliku w `fs` albo bąbla kodu (`lua`, `lisp`, `ksh`, …) lub z nazwy.
    pub fn z_rodzaju(rodzaj: &str) -> Jezyk {
        let r = rodzaj.to_ascii_lowercase();
        let r = r.rsplit('.').next().unwrap_or(&r);
        match r {
            "lua" => Jezyk::Lua,
            "lisp" | "lsp" | "scm" | "el" => Jezyk::Lisp,
            "ksh" | "sh" => Jezyk::Ksh,
            _ => Jezyk::Tekst,
        }
    }

    /// Znacznik komentarza linii (z odstępem) albo brak.
    pub fn komentarz(self) -> Option<&'static str> {
        match self {
            Jezyk::Lua => Some("-- "),
            Jezyk::Lisp => Some(";; "),
            Jezyk::Ksh => Some("# "),
            Jezyk::Tekst => None,
        }
    }
}

/// Stan między liniami: wewnątrz długiego napisu/komentarza Lua o poziomie `=`.
#[derive(Clone, Copy, PartialEq)]
enum Dlugi {
    Nie,
    Napis(usize),
    Komentarz(usize),
}

/// `[` `=`* `[` od `i`: zwraca poziom i długość otwarcia.
fn otwarcie_dlugie(l: &[char], i: usize) -> Option<(usize, usize)> {
    if l.get(i) != Some(&'[') {
        return None;
    }
    let mut j = i + 1;
    while l.get(j) == Some(&'=') {
        j += 1;
    }
    (l.get(j) == Some(&'[')).then_some((j - i - 1, j - i + 1))
}

/// Szuka `]` `=`*poziom `]` od `i`; zwraca indeks za zamknięciem.
fn zamkniecie_dlugie(l: &[char], i: usize, poziom: usize) -> Option<usize> {
    let mut k = i;
    while k < l.len() {
        if l[k] == ']' {
            let mut j = k + 1;
            while j < l.len() && l[j] == '=' {
                j += 1;
            }
            if j - k - 1 == poziom && l.get(j) == Some(&']') {
                return Some(j + 1);
            }
        }
        k += 1;
    }
    None
}

fn slowo(c: char, jezyk: Jezyk) -> bool {
    c.is_alphanumeric() || c == '_' || (jezyk == Jezyk::Lisp && "-*!?<>=/+".contains(c))
}

/// Style znaków wszystkich linii.
pub fn koloruj(linie: &[Vec<char>], jezyk: Jezyk) -> Vec<Vec<Styl>> {
    let mut stan = Dlugi::Nie;
    linie.iter().map(|l| koloruj_linie(l, jezyk, &mut stan)).collect()
}

fn koloruj_linie(l: &[char], jezyk: Jezyk, stan: &mut Dlugi) -> Vec<Styl> {
    let mut s = vec![Styl::Zwykly; l.len()];
    if jezyk == Jezyk::Tekst {
        return s;
    }
    let mut i = 0;
    // kontynuacja długiego napisu/komentarza z poprzedniej linii
    if let Dlugi::Napis(p) | Dlugi::Komentarz(p) = *stan {
        let styl = if matches!(*stan, Dlugi::Napis(_)) { Styl::Tekst } else { Styl::Komentarz };
        let koniec = zamkniecie_dlugie(l, 0, p);
        let k = koniec.unwrap_or(l.len());
        s[..k].iter_mut().for_each(|x| *x = styl);
        if koniec.is_none() {
            return s;
        }
        *stan = Dlugi::Nie;
        i = k;
    }
    let mut pierwsze_slowo = true;
    while i < l.len() {
        let c = l[i];
        let komentarz_linii = match jezyk {
            Jezyk::Lua => c == '-' && l.get(i + 1) == Some(&'-'),
            Jezyk::Lisp => c == ';',
            Jezyk::Ksh => c == '#',
            Jezyk::Tekst => false,
        };
        if komentarz_linii {
            if jezyk == Jezyk::Lua {
                if let Some((p, d)) = otwarcie_dlugie(l, i + 2) {
                    let start = i + 2 + d;
                    match zamkniecie_dlugie(l, start, p) {
                        Some(k) => {
                            s[i..k].iter_mut().for_each(|x| *x = Styl::Komentarz);
                            i = k;
                            continue;
                        }
                        None => {
                            *stan = Dlugi::Komentarz(p);
                        }
                    }
                }
            }
            s[i..].iter_mut().for_each(|x| *x = Styl::Komentarz);
            return s;
        }
        if jezyk == Jezyk::Lua {
            if let Some((p, d)) = otwarcie_dlugie(l, i) {
                match zamkniecie_dlugie(l, i + d, p) {
                    Some(k) => {
                        s[i..k].iter_mut().for_each(|x| *x = Styl::Tekst);
                        i = k;
                    }
                    None => {
                        s[i..].iter_mut().for_each(|x| *x = Styl::Tekst);
                        *stan = Dlugi::Napis(p);
                        return s;
                    }
                }
                continue;
            }
        }
        if c == '"' || (c == '\'' && jezyk != Jezyk::Lisp) {
            let mut k = i + 1;
            while k < l.len() && l[k] != c {
                k += if l[k] == '\\' { 2 } else { 1 };
            }
            let k = (k + 1).min(l.len());
            s[i..k].iter_mut().for_each(|x| *x = Styl::Tekst);
            i = k;
            pierwsze_slowo = false;
            continue;
        }
        if c.is_ascii_digit() && (i == 0 || !slowo(l[i - 1], jezyk)) {
            let mut k = i;
            while k < l.len() && (l[k].is_ascii_alphanumeric() || l[k] == '.') {
                k += 1;
            }
            s[i..k].iter_mut().for_each(|x| *x = Styl::Liczba);
            i = k;
            pierwsze_slowo = false;
            continue;
        }
        if slowo(c, jezyk) {
            let mut k = i;
            while k < l.len() && slowo(l[k], jezyk) {
                k += 1;
            }
            let w: String = l[i..k].iter().collect();
            let kluczowe = match jezyk {
                Jezyk::Lua => LUA_SLOWA.contains(&w.as_str()),
                Jezyk::Lisp => LISP_SLOWA.contains(&w.as_str()),
                // w .ksh pierwsze słowo linii to polecenie shella
                Jezyk::Ksh => pierwsze_slowo,
                Jezyk::Tekst => false,
            };
            if kluczowe {
                s[i..k].iter_mut().for_each(|x| *x = Styl::Slowo);
            }
            i = k;
            pierwsze_slowo = false;
            continue;
        }
        if !c.is_whitespace() {
            pierwsze_slowo = false;
        }
        i += 1;
    }
    s
}

fn para(c: char) -> Option<(char, bool)> {
    match c {
        '(' => Some((')', true)),
        '[' => Some((']', true)),
        '{' => Some(('}', true)),
        ')' => Some(('(', false)),
        ']' => Some(('[', false)),
        '}' => Some(('{', false)),
        _ => None,
    }
}

/// Para nawiasu pod kursorem (albo tuż przed nim): pozycje obu nawiasów.
/// Liczy tylko nawiasy w kodzie (styl `Zwykly`), najwyżej 20 000 znaków.
pub fn dopasuj(linie: &[Vec<char>], style: &[Vec<Styl>], kursor: (usize, usize)) -> Option<[(usize, usize); 2]> {
    let (cy, cx) = kursor;
    let kod = |y: usize, x: usize| style.get(y).and_then(|s| s.get(x)) == Some(&Styl::Zwykly);
    let start = [cx, cx.wrapping_sub(1)]
        .into_iter()
        .find(|&x| linie.get(cy).and_then(|l| l.get(x)).is_some_and(|&c| para(c).is_some()) && kod(cy, x))?;
    let c = linie[cy][start];
    let (cel, naprzod) = para(c)?;
    let (mut y, mut x) = (cy, start);
    let mut glebokosc = 0usize;
    for _ in 0..20_000 {
        let z = linie[y].get(x).copied();
        if let Some(z) = z {
            if kod(y, x) {
                if z == c {
                    glebokosc += 1;
                } else if z == cel {
                    glebokosc -= 1;
                    if glebokosc == 0 {
                        return Some([(cy, start), (y, x)]);
                    }
                }
            }
        }
        // krok
        if naprzod {
            if x + 1 < linie[y].len() {
                x += 1;
            } else {
                y += 1;
                while y < linie.len() && linie[y].is_empty() {
                    y += 1;
                }
                if y >= linie.len() {
                    return None;
                }
                x = 0;
            }
        } else if x > 0 {
            x -= 1;
        } else {
            loop {
                if y == 0 {
                    return None;
                }
                y -= 1;
                if !linie[y].is_empty() {
                    break;
                }
            }
            x = linie[y].len() - 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use Styl::*;

    fn linie(t: &str) -> Vec<Vec<char>> {
        t.split('\n').map(|l| l.chars().collect()).collect()
    }

    /// Styl jako litery: . zwykły, K słowo, S napis, C komentarz, N liczba.
    fn mapa(t: &str, j: Jezyk) -> Vec<String> {
        koloruj(&linie(t), j)
            .into_iter()
            .map(|w| {
                w.into_iter()
                    .map(|s| match s {
                        Slowo => 'K',
                        Tekst => 'S',
                        Komentarz => 'C',
                        Liczba => 'N',
                        _ => '.',
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn lua() {
        assert_eq!(mapa(r#"local x = "a\"b" -- uwaga"#, Jezyk::Lua), vec!["KKKKK.....SSSSSS.CCCCCCCC"]);
        assert_eq!(mapa("return x1 + 0x1F", Jezyk::Lua), vec!["KKKKKK......NNNN"]);
        // długi napis i komentarz przez linie
        assert_eq!(
            mapa("a = [[x\ny]] b\n--[==[ k\n]] ]==] end", Jezyk::Lua),
            vec!["....SSS", "SSS..", "CCCCCCCC", "CCCCCCC.KKK"]
        );
    }

    #[test]
    fn lisp_ksh_tekst() {
        assert_eq!(mapa(r#"(define x "s") ; k"#, Jezyk::Lisp), vec![".KKKKKK...SSS..CCC"]);
        assert_eq!(mapa("echo $x 42 # k\n  tick 3", Jezyk::Ksh), vec!["KKKK....NN.CCC", "..KKKK.N"]);
        assert_eq!(mapa("if 1 -- x", Jezyk::Tekst), vec!["........."]);
    }

    #[test]
    fn rodzaje() {
        assert_eq!(Jezyk::z_rodzaju("lua"), Jezyk::Lua);
        assert_eq!(Jezyk::z_rodzaju("bin/x.LUA"), Jezyk::Lua);
        assert_eq!(Jezyk::z_rodzaju("lisp"), Jezyk::Lisp);
        assert_eq!(Jezyk::z_rodzaju("examples/smoke.ksh"), Jezyk::Ksh);
        assert_eq!(Jezyk::z_rodzaju("txt"), Jezyk::Tekst);
    }

    #[test]
    fn nawiasy() {
        let l = linie("f(a[1], \")\", {\n  b }) -- (");
        let s = koloruj(&l, Jezyk::Lua);
        // kursor na `(` → `)` w linii 2, z pominięciem `)` w napisie
        assert_eq!(dopasuj(&l, &s, (0, 1)), Some([(0, 1), (1, 5)]));
        // kursor na `}` → `{`; tuż za `)` → `(`
        assert_eq!(dopasuj(&l, &s, (1, 4)), Some([(1, 4), (0, 13)]));
        assert_eq!(dopasuj(&l, &s, (1, 6)), Some([(1, 5), (0, 1)]));
        // nawias w komentarzu się nie liczy
        assert_eq!(dopasuj(&l, &s, (1, 10)), None);
        // bez pary
        let l = linie("((");
        assert_eq!(dopasuj(&l, &koloruj(&l, Jezyk::Lua), (0, 0)), None);
    }
}
