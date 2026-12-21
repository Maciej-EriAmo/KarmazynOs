//! Wyjścia próbek. Wyjście to szczegół nośnika: rdzeń zna tylko [`Wyjscie`].
//!
//! - [`Pamiec`]: do testów,
//! - [`PlikWav`]: zapis do pliku WAV (próba bez głośnika),
//! - [`systemowe`]: urządzenie nośnika. Na Windows hosta: winmm `waveOut`.
//!   Na płycie (Linux jako nośnik): surowe ioctl ALSA na `/dev/snd/pcmC*D*p`
//!   bez libasound ([`crate::alsa`]).

use crate::format::{do_bajtow, Format};

/// `Send`: odtwarzacz gra w osobnym wątku ([`crate::Odtwarzacz::graj_w_tle`]).
pub trait Wyjscie: Send {
    /// Przyjmuje porcję próbek. Urządzenie może blokować, aż zwolni się
    /// miejsce: to wyznacza tempo odtwarzania.
    fn zapisz(&mut self, pcm: &[i16]) -> Result<(), String>;
    /// Czeka, aż wszystko wybrzmi, i zamyka wyjście.
    fn dokoncz(&mut self) -> Result<(), String>;
    /// Stop: porzuca to, co czeka w urządzeniu, i zamyka wyjście.
    fn przerwij(&mut self) -> Result<(), String> {
        self.dokoncz()
    }
}

/// Zbiera próbki w pamięci.
#[derive(Default)]
pub struct Pamiec {
    pub probki: Vec<i16>,
}

impl Wyjscie for Pamiec {
    fn zapisz(&mut self, pcm: &[i16]) -> Result<(), String> {
        self.probki.extend_from_slice(pcm);
        Ok(())
    }
    fn dokoncz(&mut self) -> Result<(), String> {
        Ok(())
    }
}

/// Kompletny plik WAV (PCM 16 bit) z próbek.
pub fn wav_bajty(format: Format, pcm: &[i16]) -> Vec<u8> {
    let dane = do_bajtow(pcm);
    let mut b = Vec::with_capacity(44 + dane.len());
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + dane.len() as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&format.kanaly.to_le_bytes());
    b.extend_from_slice(&format.czestotliwosc.to_le_bytes());
    b.extend_from_slice(&format.bajty_na_sekunde().to_le_bytes());
    b.extend_from_slice(&(format.kanaly * 2).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(dane.len() as u32).to_le_bytes());
    b.extend_from_slice(&dane);
    b
}

/// Zapis do pliku WAV przy [`Wyjscie::dokoncz`].
pub struct PlikWav {
    sciezka: std::path::PathBuf,
    format: Format,
    probki: Vec<i16>,
}

impl PlikWav {
    pub fn new(sciezka: impl Into<std::path::PathBuf>, format: Format) -> Self {
        Self { sciezka: sciezka.into(), format, probki: Vec::new() }
    }
}

impl Wyjscie for PlikWav {
    fn zapisz(&mut self, pcm: &[i16]) -> Result<(), String> {
        self.probki.extend_from_slice(pcm);
        Ok(())
    }
    fn dokoncz(&mut self) -> Result<(), String> {
        std::fs::write(&self.sciezka, wav_bajty(self.format, &self.probki))
            .map_err(|e| format!("wav: zapis {}: {e}", self.sciezka.display()))
    }
}

/// Urządzenie dźwięku nośnika.
pub fn systemowe(format: Format) -> Result<Box<dyn Wyjscie>, String> {
    #[cfg(windows)]
    {
        Ok(Box::new(winmm::WaveOut::otworz(format)?))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(crate::alsa::Alsa::otworz(format)?))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = format;
        Err("dzwiek: brak wyjścia nośnika na tym hoście; użyj --do plik.wav".into())
    }
}

#[cfg(windows)]
mod winmm {
    //! Windows `waveOut` bez obcych crate'ów. Kilka ramek w locie; `zapisz`
    //! czeka, gdy urządzenie ma ich za dużo, więc tempo daje karta dźwiękowa.

    use std::collections::VecDeque;
    use std::ffi::c_void;

    use super::Wyjscie;
    use crate::format::Format;

    /// Pola mają naturalne przesunięcia także przy pakowaniu 1 (mmsystem.h).
    #[repr(C)]
    struct WaveFormatEx {
        w_format_tag: u16,
        n_channels: u16,
        n_samples_per_sec: u32,
        n_avg_bytes_per_sec: u32,
        n_block_align: u16,
        w_bits_per_sample: u16,
        cb_size: u16,
    }

    #[repr(C)]
    struct WaveHdr {
        lp_data: *mut u8,
        dw_buffer_length: u32,
        dw_bytes_recorded: u32,
        dw_user: usize,
        dw_flags: u32,
        dw_loops: u32,
        lp_next: *mut WaveHdr,
        reserved: usize,
    }

    const WAVE_MAPPER: u32 = 0xFFFF_FFFF;
    const CALLBACK_NULL: u32 = 0;
    const WHDR_DONE: u32 = 0x1;
    const MMSYSERR_NOERROR: u32 = 0;

    #[link(name = "winmm")]
    extern "system" {
        fn waveOutOpen(ph: *mut *mut c_void, dev: u32, fmt: *const WaveFormatEx, cb: usize, inst: usize, flags: u32) -> u32;
        fn waveOutPrepareHeader(h: *mut c_void, hdr: *mut WaveHdr, cb: u32) -> u32;
        fn waveOutWrite(h: *mut c_void, hdr: *mut WaveHdr, cb: u32) -> u32;
        fn waveOutUnprepareHeader(h: *mut c_void, hdr: *mut WaveHdr, cb: u32) -> u32;
        fn waveOutReset(h: *mut c_void) -> u32;
        fn waveOutClose(h: *mut c_void) -> u32;
    }

    /// Bufor w locie: nagłówek i dane muszą żyć pod stałym adresem, aż
    /// urządzenie ustawi `WHDR_DONE`.
    struct WLocie {
        hdr: Box<WaveHdr>,
        _dane: Box<[u8]>,
    }

    pub struct WaveOut {
        h: *mut c_void,
        w_locie: VecDeque<WLocie>,
        max_w_locie: usize,
        zamkniete: bool,
    }

    // SAFETY: uchwyt waveOut i bufory w locie należą do jednego właściciela;
    // winmm pozwala wołać waveOut* z dowolnego wątku.
    unsafe impl Send for WaveOut {}

    impl WaveOut {
        pub fn otworz(f: Format) -> Result<Self, String> {
            let wf = WaveFormatEx {
                w_format_tag: 1,
                n_channels: f.kanaly,
                n_samples_per_sec: f.czestotliwosc,
                n_avg_bytes_per_sec: f.bajty_na_sekunde(),
                n_block_align: f.kanaly * 2,
                w_bits_per_sample: 16,
                cb_size: 0,
            };
            let mut h = std::ptr::null_mut();
            let r = unsafe { waveOutOpen(&mut h, WAVE_MAPPER, &wf, 0, 0, CALLBACK_NULL) };
            if r != MMSYSERR_NOERROR {
                return Err(format!("dzwiek: waveOutOpen {} błąd {r}", f.opis()));
            }
            Ok(Self { h, w_locie: VecDeque::new(), max_w_locie: 6, zamkniete: false })
        }

        fn zwolnij_gotowe(&mut self) {
            while let Some(front) = self.w_locie.front_mut() {
                // urządzenie pisze dwFlags z innego wątku: czytamy ulotnie
                let flags = unsafe { std::ptr::read_volatile(&front.hdr.dw_flags) };
                if flags & WHDR_DONE == 0 {
                    break;
                }
                let mut b = self.w_locie.pop_front().unwrap();
                unsafe {
                    waveOutUnprepareHeader(self.h, &mut *b.hdr, std::mem::size_of::<WaveHdr>() as u32);
                }
            }
        }

        fn czekaj_az(&mut self, max: usize) {
            loop {
                self.zwolnij_gotowe();
                if self.w_locie.len() <= max {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(3));
            }
        }
    }

    impl Wyjscie for WaveOut {
        fn zapisz(&mut self, pcm: &[i16]) -> Result<(), String> {
            if self.zamkniete {
                return Err("dzwiek: wyjście zamknięte".into());
            }
            self.czekaj_az(self.max_w_locie - 1);
            let mut dane = crate::format::do_bajtow(pcm).into_boxed_slice();
            let mut hdr = Box::new(WaveHdr {
                lp_data: dane.as_mut_ptr(),
                dw_buffer_length: dane.len() as u32,
                dw_bytes_recorded: 0,
                dw_user: 0,
                dw_flags: 0,
                dw_loops: 0,
                lp_next: std::ptr::null_mut(),
                reserved: 0,
            });
            let cb = std::mem::size_of::<WaveHdr>() as u32;
            unsafe {
                let r = waveOutPrepareHeader(self.h, &mut *hdr, cb);
                if r != MMSYSERR_NOERROR {
                    return Err(format!("dzwiek: waveOutPrepareHeader błąd {r}"));
                }
                let r = waveOutWrite(self.h, &mut *hdr, cb);
                if r != MMSYSERR_NOERROR {
                    waveOutUnprepareHeader(self.h, &mut *hdr, cb);
                    return Err(format!("dzwiek: waveOutWrite błąd {r}"));
                }
            }
            self.w_locie.push_back(WLocie { hdr, _dane: dane });
            Ok(())
        }

        fn dokoncz(&mut self) -> Result<(), String> {
            if self.zamkniete {
                return Ok(());
            }
            self.czekaj_az(0);
            self.zamkniete = true;
            unsafe { waveOutClose(self.h) };
            Ok(())
        }

        fn przerwij(&mut self) -> Result<(), String> {
            if self.zamkniete {
                return Ok(());
            }
            // urządzenie oddaje wszystkie bufory od razu
            unsafe { waveOutReset(self.h) };
            self.dokoncz()
        }
    }

    impl Drop for WaveOut {
        fn drop(&mut self) {
            if self.zamkniete {
                return;
            }
            // przerwanie: urządzenie oddaje wszystkie bufory od razu
            unsafe { waveOutReset(self.h) };
            self.czekaj_az(0);
            unsafe { waveOutClose(self.h) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plik_wav_zapisuje() {
        let dir = std::env::temp_dir().join(format!("dzwiek_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.wav");
        let mut w = PlikWav::new(&p, Format::CD);
        w.zapisz(&[1, 2, 3, 4]).unwrap();
        w.dokoncz().unwrap();
        let b = std::fs::read(&p).unwrap();
        assert_eq!(b.len(), 44 + 8);
        assert_eq!(&b[0..4], b"RIFF");
        std::fs::remove_dir_all(&dir).ok();
    }
}
