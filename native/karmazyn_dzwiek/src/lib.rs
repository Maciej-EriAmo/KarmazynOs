//! Minister dźwięku KarmazynOS: odtwarzanie na atomach Store.
//!
//! Strumień dźwięku to bąbel-korzeń w Store, a każdy kawałek PCM (domyślnie
//! 1 s, na urządzenie w porcjach po 20 ms) to atom z próbkami w ładunku. Nie ma osobnego bufora pierścieniowego:
//!
//! - **reach = czy.** Ramka czekająca na odtworzenie jest związana w bąblu
//!   strumienia, więc żyje. Po odtworzeniu wiązanie znika.
//! - **T = kiedy.** Odczyt przy odtwarzaniu grzeje atom (`HEAT_READ`). Zagrana
//!   ramka stygnie w kolejnych epokach i znika z prawa Store (vacuum), gdy
//!   spadnie do TOMB. Dopóki jest ciepła, `cofnij` może ją związać jeszcze raz.
//!
//! Rdzeń nie rysuje i nie zna terminala. Skóra (konsola, Lua, później grafika)
//! woła [`Odtwarzacz`] i [`Strumien`] przez ten sam interfejs.
//!
//! Moduły:
//! - [`format`]: częstotliwość, kanały, długość ramki,
//! - [`strumien`]: ramki jako atomy (prawo T×reach),
//! - [`zrodlo`]: skąd biorą się próbki (sinus, WAV; dalej MP3),
//! - [`wyjscie`]: dokąd idą próbki (pamięć, plik WAV, urządzenie nośnika),
//! - [`alsa`]: urządzenie nośnika na płycie (ioctl ALSA, bez libasound),
//! - [`odtwarzacz`]: pętla źródło → atomy → wyjście w epokach Store.

pub mod alsa;
pub mod format;
pub mod odtwarzacz;
pub mod strumien;
pub mod wyjscie;
pub mod zrodlo;

pub use format::Format;
pub use odtwarzacz::{Odtwarzacz, Ustawienia};
pub use strumien::Strumien;
pub use wyjscie::Wyjscie;
pub use zrodlo::Zrodlo;
