//! `mp3 <wejście.mp3> <wyjście.wav>`: dekoduje plik do WAV (narzędzie hosta,
//! do porównań z dekoderem wzorcowym).

use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        eprintln!("usage: mp3 <wejście.mp3> <wyjście.wav>");
        std::process::exit(2);
    }
    let dane = match std::fs::read(&args[0]) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("mp3: {}: {e}", args[0]);
            std::process::exit(1);
        }
    };
    let t0 = std::time::Instant::now();
    let w = match karmazyn_mp3::dekoduj_wszystko(&dane) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let czas = t0.elapsed();
    let (f, k, p) = (w.czestotliwosc, w.kanaly, &w.probki);
    let mut wav = Vec::with_capacity(44 + p.len() * 2);
    let dl = (p.len() * 2) as u32;
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + dl).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&k.to_le_bytes());
    wav.extend_from_slice(&f.to_le_bytes());
    wav.extend_from_slice(&(f * k as u32 * 2).to_le_bytes());
    wav.extend_from_slice(&(k * 2).to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&dl.to_le_bytes());
    for s in p {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    if let Err(e) = std::fs::File::create(&args[1]).and_then(|mut fl| fl.write_all(&wav)) {
        eprintln!("mp3: {}: {e}", args[1]);
        std::process::exit(1);
    }
    let sek = p.len() as f64 / k as f64 / f as f64;
    println!(
        "mp3: {} Hz x{}, ramek {} (pominięte bajty {}, uszkodzone {}), {:.2} s dźwięku w {:.0} ms ({:.0}x czasu rzeczywistego)",
        f,
        k,
        w.ramki,
        w.pominiete_bajty,
        w.uszkodzone_ramki,
        sek,
        czas.as_secs_f64() * 1000.0,
        sek / czas.as_secs_f64().max(1e-9)
    );
}
