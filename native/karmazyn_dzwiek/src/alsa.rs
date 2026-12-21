//! Wyjście na płycie: surowe ioctl ALSA na `/dev/snd/pcmC*D*p`, bez libasound.
//!
//! Jądro Linuksa jest tu tylko nośnikiem sterownika (`virtio_snd`,
//! `snd-hda-intel`). Kolejność: `open` → `HW_PARAMS` (dostęp przeplatany,
//! S16_LE, kanały i częstotliwość dokładnie, okres i bufor w zakresie) →
//! `PREPARE` → `WRITEI_FRAMES` (blokuje, gdy bufor pełny) → `DRAIN`
//! (koniec) albo `DROP` (stop: bez dogrywania).
//! Niedobór (`EPIPE`) = `PREPARE` i ponowny zapis.
//!
//! Układ struktur jest z `include/uapi/sound/asound.h` dla x86_64; testy
//! sprawdzają rozmiary i numery ioctl na każdym hoście.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use crate::format::Format;

const MASK_ACCESS: usize = 0;
const MASK_FORMAT: usize = 1;
const MASK_SUBFORMAT: usize = 2;
// indeksy przedziałów = parametr - SNDRV_PCM_HW_PARAM_FIRST_INTERVAL (8)
const IV_CHANNELS: usize = 10 - 8;
const IV_RATE: usize = 11 - 8;
const IV_PERIOD_SIZE: usize = 13 - 8;
const IV_BUFFER_SIZE: usize = 17 - 8;

const ACCESS_RW_INTERLEAVED: u32 = 3;
const FORMAT_S16_LE: u32 = 2;
const SUBFORMAT_STD: u32 = 0;

/// Bit `integer` w polu bitowym `snd_interval` (openmin:1 openmax:1 integer:1 empty:1).
const IV_INTEGER: u32 = 1 << 2;

#[repr(C)]
#[derive(Clone, Copy)]
struct Mask {
    bits: [u32; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Interval {
    min: u32,
    max: u32,
    flags: u32,
}

#[repr(C)]
pub(crate) struct HwParams {
    flags: u32,
    masks: [Mask; 3],
    mres: [Mask; 5],
    intervals: [Interval; 12],
    ires: [Interval; 9],
    rmask: u32,
    cmask: u32,
    info: u32,
    msbits: u32,
    rate_num: u32,
    rate_den: u32,
    fifo_size: u64,
    sync: [u8; 16],
    reserved: [u8; 48],
}

/// `struct snd_xferi`: wynik (sframes), wskaźnik, liczba ramek.
#[repr(C)]
struct XferI {
    result: i64,
    buf: *const u8,
    frames: u64,
}

const fn ioc(dir: u32, nr: u32, size: usize) -> u32 {
    (dir << 30) | ((size as u32) << 16) | ((b'A' as u32) << 8) | nr
}
const IOC_WRITE: u32 = 1;
const IOC_RW: u32 = 3;
pub(crate) const IOCTL_HW_PARAMS: u32 = ioc(IOC_RW, 0x11, std::mem::size_of::<HwParams>());
pub(crate) const IOCTL_PREPARE: u32 = ioc(0, 0x40, 0);
pub(crate) const IOCTL_DROP: u32 = ioc(0, 0x43, 0);
pub(crate) const IOCTL_DRAIN: u32 = ioc(0, 0x44, 0);
pub(crate) const IOCTL_WRITEI_FRAMES: u32 = ioc(IOC_WRITE, 0x50, std::mem::size_of::<XferI>());

impl HwParams {
    /// Wszystko dozwolone, potem zawężone do `f`. Okres 10–40 ms, bufor do
    /// 0,5 s; resztę wybiera jądro (okres najmniejszy, bufor największy).
    pub(crate) fn dla(f: Format) -> Box<Self> {
        let any = Interval { min: 0, max: u32::MAX, flags: 0 };
        let mut p = Box::new(HwParams {
            flags: 0,
            masks: [Mask { bits: [u32::MAX; 8] }; 3],
            mres: [Mask { bits: [0; 8] }; 5],
            intervals: [any; 12],
            ires: [Interval { min: 0, max: 0, flags: 0 }; 9],
            rmask: u32::MAX,
            cmask: 0,
            info: u32::MAX,
            msbits: 0,
            rate_num: 0,
            rate_den: 0,
            fifo_size: 0,
            sync: [0; 16],
            reserved: [0; 48],
        });
        let tylko = |bit: u32| {
            let mut m = Mask { bits: [0; 8] };
            m.bits[(bit / 32) as usize] = 1 << (bit % 32);
            m
        };
        p.masks[MASK_ACCESS] = tylko(ACCESS_RW_INTERLEAVED);
        p.masks[MASK_FORMAT] = tylko(FORMAT_S16_LE);
        p.masks[MASK_SUBFORMAT] = tylko(SUBFORMAT_STD);
        let dokladnie = |v: u32| Interval { min: v, max: v, flags: IV_INTEGER };
        p.intervals[IV_CHANNELS] = dokladnie(f.kanaly as u32);
        p.intervals[IV_RATE] = dokladnie(f.czestotliwosc);
        let r = f.czestotliwosc;
        p.intervals[IV_PERIOD_SIZE] = Interval { min: (r / 100).max(16), max: (r / 25).max(64), flags: IV_INTEGER };
        p.intervals[IV_BUFFER_SIZE] = Interval { min: (r / 50).max(64), max: (r / 2).max(256), flags: IV_INTEGER };
        p
    }

    pub(crate) fn kanaly(&self) -> u32 {
        self.intervals[IV_CHANNELS].min
    }
    pub(crate) fn czestotliwosc(&self) -> u32 {
        self.intervals[IV_RATE].min
    }
    pub(crate) fn okres(&self) -> u32 {
        self.intervals[IV_PERIOD_SIZE].min
    }
    pub(crate) fn bufor(&self) -> u32 {
        self.intervals[IV_BUFFER_SIZE].min
    }
}

/// Pierwsze urządzenie odtwarzania `pcmC<k>D<d>p` w `/dev/snd`, po nazwie.
pub fn znajdz_urzadzenie(dev_snd: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dev_snd)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("pcmC") && n.ends_with('p'))
        })
        .collect();
    v.sort();
    v.into_iter().next()
}

#[cfg(target_os = "linux")]
pub use dev::Alsa;

#[cfg(target_os = "linux")]
mod dev {
    use std::os::fd::AsRawFd;

    use super::*;
    use crate::wyjscie::Wyjscie;

    pub struct Alsa {
        plik: std::fs::File,
        kanaly: usize,
        pub opis: String,
        zamkniete: bool,
    }

    fn ioctl(fd: i32, req: u32, arg: *mut libc::c_void) -> Result<(), std::io::Error> {
        // SAFETY: arg wskazuje na żywą strukturę o rozmiarze zakodowanym w req.
        let rc = unsafe { libc::ioctl(fd, req as _, arg) };
        if rc < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    impl Alsa {
        pub fn otworz(f: Format) -> Result<Self, String> {
            let dev = znajdz_urzadzenie(std::path::Path::new("/dev/snd"))
                .ok_or("dzwiek: brak urządzenia odtwarzania w /dev/snd")?;
            let plik = std::fs::OpenOptions::new()
                .write(true)
                .open(&dev)
                .map_err(|e| format!("dzwiek: {}: {e}", dev.display()))?;
            let fd = plik.as_raw_fd();
            let mut p = HwParams::dla(f);
            ioctl(fd, IOCTL_HW_PARAMS, &mut *p as *mut HwParams as *mut _)
                .map_err(|e| format!("dzwiek: {} nie przyjmuje {} S16_LE: {e}", dev.display(), f.opis()))?;
            if p.czestotliwosc() != f.czestotliwosc || p.kanaly() != f.kanaly as u32 {
                return Err(format!(
                    "dzwiek: urządzenie dało {}x{} zamiast {}",
                    p.czestotliwosc(),
                    p.kanaly(),
                    f.opis()
                ));
            }
            ioctl(fd, IOCTL_PREPARE, std::ptr::null_mut()).map_err(|e| format!("dzwiek: PREPARE: {e}"))?;
            let opis = format!(
                "{} {} okres {} bufor {} ramek",
                dev.display(),
                f.opis(),
                p.okres(),
                p.bufor()
            );
            Ok(Self { plik, kanaly: f.kanaly as usize, opis, zamkniete: false })
        }
    }

    impl Wyjscie for Alsa {
        fn zapisz(&mut self, pcm: &[i16]) -> Result<(), String> {
            let fd = self.plik.as_raw_fd();
            let ramki = pcm.len() / self.kanaly;
            let mut zrobione = 0usize;
            let mut niedobory = 0;
            while zrobione < ramki {
                let reszta = &pcm[zrobione * self.kanaly..ramki * self.kanaly];
                let mut x = XferI { result: 0, buf: reszta.as_ptr() as *const u8, frames: (ramki - zrobione) as u64 };
                match ioctl(fd, IOCTL_WRITEI_FRAMES, &mut x as *mut XferI as *mut _) {
                    Ok(()) => zrobione += x.result.max(0) as usize,
                    Err(e) if e.raw_os_error() == Some(libc::EPIPE) && niedobory < 3 => {
                        // niedobór: urządzenie zjadło bufor, zaczynamy od nowa
                        niedobory += 1;
                        ioctl(fd, IOCTL_PREPARE, std::ptr::null_mut())
                            .map_err(|e| format!("dzwiek: PREPARE po niedoborze: {e}"))?;
                    }
                    Err(e) if e.raw_os_error() == Some(libc::EINTR) => {}
                    Err(e) => return Err(format!("dzwiek: zapis: {e}")),
                }
            }
            Ok(())
        }

        fn dokoncz(&mut self) -> Result<(), String> {
            if self.zamkniete {
                return Ok(());
            }
            self.zamkniete = true;
            let fd = self.plik.as_raw_fd();
            match ioctl(fd, IOCTL_DRAIN, std::ptr::null_mut()) {
                Ok(()) => Ok(()),
                // nic nie zagrano albo stan bez odtwarzania: nie ma czego czekać
                Err(e) if e.raw_os_error() == Some(libc::EBADFD) => Ok(()),
                Err(e) => Err(format!("dzwiek: DRAIN: {e}")),
            }
        }

        fn przerwij(&mut self) -> Result<(), String> {
            if self.zamkniete {
                return Ok(());
            }
            self.zamkniete = true;
            ioctl(self.plik.as_raw_fd(), IOCTL_DROP, std::ptr::null_mut())
                .map_err(|e| format!("dzwiek: DROP: {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uklad_struktur_x86_64() {
        assert_eq!(std::mem::size_of::<HwParams>(), 608);
        assert_eq!(std::mem::size_of::<XferI>(), 24);
        assert_eq!(IOCTL_HW_PARAMS, 0xC260_4111);
        assert_eq!(IOCTL_PREPARE, 0x4140);
        assert_eq!(IOCTL_DROP, 0x4143);
        assert_eq!(IOCTL_DRAIN, 0x4144);
        assert_eq!(IOCTL_WRITEI_FRAMES, 0x4018_4150);
    }

    #[test]
    fn parametry_dla_formatu() {
        let p = HwParams::dla(Format::CD);
        assert_eq!(p.masks[MASK_ACCESS].bits[0], 1 << 3);
        assert_eq!(p.masks[MASK_FORMAT].bits[0], 1 << 2);
        assert_eq!(p.masks[MASK_SUBFORMAT].bits[0], 1);
        assert_eq!((p.kanaly(), p.czestotliwosc()), (2, 44_100));
        assert_eq!(p.intervals[IV_RATE].max, 44_100);
        assert_eq!(p.intervals[IV_PERIOD_SIZE].min, 441);
        assert_eq!(p.intervals[IV_BUFFER_SIZE].max, 22_050);
    }

    #[test]
    fn urzadzenie_po_nazwie() {
        let dir = std::env::temp_dir().join(format!("dzwiek_snd_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(znajdz_urzadzenie(&dir), None);
        for n in ["controlC0", "pcmC0D0c", "pcmC1D0p", "pcmC0D0p"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        assert_eq!(znajdz_urzadzenie(&dir), Some(dir.join("pcmC0D0p")));
        assert_eq!(znajdz_urzadzenie(&dir.join("brak")), None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
