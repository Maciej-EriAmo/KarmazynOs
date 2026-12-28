//! AstraEdit w KarmazynOs — logika edytora bez nośnika (krok A1 planu
//! `Documents/RADIOZAUR_ASTRAEDIT.md` §4).
//!
//! - [`klawisze`] — bajty terminala → [`Key`],
//! - [`bufor`] — linie, kursor, edycje,
//! - [`widok`] — ekran jako siatka komórek (znak, styl) i jej rysowanie ANSI;
//!   szew do grafiki: okno narysuje tę samą siatkę,
//! - [`skladnia`] — kolory Lua, Lisp, `.ksh` i pary nawiasów (A2),
//! - [`edytor`] — [`Editor`]: klawisz → [`Action`], przewijanie, pasek stanu,
//!   numery linii, auto-wcięcie, komentarz linii, szukanie, skok do linii.
//!
//! Terminal (tryb surowy, pętla odczytu) i zapis do bąbla zostają u skóry
//! (`karmazyn_shell::editor`). Bez `unsafe`, bez obcych crate'ów.

pub mod bufor;
pub mod edytor;
pub mod klawisze;
pub mod widok;

pub use edytor::{Action, Editor};
pub use klawisze::{parse_keys, Key};
pub use skladnia::Jezyk;
pub use widok::{Komorka, Siatka, Styl};
pub mod skladnia;
