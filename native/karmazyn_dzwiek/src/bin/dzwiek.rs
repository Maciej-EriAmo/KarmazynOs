//! `dzwiek`: konsolowa próba ministra dźwięku.
//!
//! ```text
//! dzwiek sinus <Hz> <ms> [--do plik.wav] [--format 44100x2]
//! dzwiek wav <plik.wav> [--do plik.wav]
//! dzwiek mp3 <plik.mp3> [--do plik.wav]
//! ```
//!
//! Bez `--do` gra na urządzeniu nośnika. Po zakończeniu wypisuje, ile ramek
//! zagrano, ile było epok i ile atomów Store zebrał.

use karmazyn_dzwiek::odtwarzacz::{Odtwarzacz, Ustawienia};
use karmazyn_dzwiek::wyjscie::{self, PlikWav, Wyjscie};
use karmazyn_dzwiek::zrodlo::{Mp3, Sinus, Wav, Zrodlo};
use karmazyn_dzwiek::Format;
use karmazyn_substrate::Store;

const POMOC: &str = "\
dzwiek — minister dźwięku KarmazynOS (ramki PCM jako atomy Store)

  dzwiek sinus <Hz> <ms> [--do plik.wav] [--format 44100x2]
  dzwiek wav <plik.wav> [--do plik.wav]
  dzwiek mp3 <plik.mp3> [--do plik.wav]   (własny dekoder MP3: MPEG-1/2/2.5)

Bez --do gra na urządzeniu nośnika.";

fn opcja(args: &mut Vec<String>, nazwa: &str) -> Result<Option<String>, String> {
    let Some(i) = args.iter().position(|a| a == nazwa) else {
        return Ok(None);
    };
    if i + 1 >= args.len() {
        return Err(format!("{nazwa}: brak wartości"));
    }
    let v = args.remove(i + 1);
    args.remove(i);
    Ok(Some(v))
}

fn run() -> Result<(), String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{POMOC}");
        return Ok(());
    }
    let do_pliku = opcja(&mut args, "--do")?;
    let format = match opcja(&mut args, "--format")? {
        Some(s) => Format::z_opisu(&s)?,
        None => Format::CD,
    };
    let zrodlo: Box<dyn Zrodlo> = match args.first().map(String::as_str) {
        Some("sinus") => {
            let hz: f64 = args.get(1).and_then(|s| s.parse().ok()).ok_or("sinus: podaj Hz")?;
            let ms: u64 = args.get(2).and_then(|s| s.parse().ok()).ok_or("sinus: podaj ms")?;
            Box::new(Sinus::new(format, hz, ms)?)
        }
        Some("wav") => {
            let p = args.get(1).ok_or("wav: podaj plik")?;
            let b = std::fs::read(p).map_err(|e| format!("wav: {p}: {e}"))?;
            Box::new(Wav::z_bajtow(&b)?)
        }
        Some("mp3") => {
            let p = args.get(1).ok_or("mp3: podaj plik")?;
            let b = std::fs::read(p).map_err(|e| format!("mp3: {p}: {e}"))?;
            Box::new(Mp3::z_bajtow(b)?)
        }
        _ => return Err(format!("nieznane polecenie\n\n{POMOC}")),
    };
    let f = zrodlo.format();
    let wyj: Box<dyn Wyjscie> = match &do_pliku {
        Some(p) => Box::new(PlikWav::new(p, f)),
        None => wyjscie::systemowe(f)?,
    };
    let store = Store::new(true);
    let o = Odtwarzacz::new(&store, "proba", zrodlo, wyj, Ustawienia::default())?;
    let stan = o.graj()?;
    store.settle(60);
    let st = store.stats();
    println!(
        "dzwiek: {} atomów ({} ms, {}), epok {}, atomów zebranych {}, żywych {}",
        stan.zagrane_atomy,
        stan.zagrane_ms,
        f.opis(),
        stan.epoki,
        st.reaped,
        st.alive
    );
    if let Some(p) = do_pliku {
        println!("dzwiek: zapisano {p}");
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("dzwiek: {e}");
        std::process::exit(1);
    }
}
