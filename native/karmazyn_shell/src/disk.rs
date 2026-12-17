//! Trwałość shella: świat DBase (KAFD w kopercie KAFX) jako plik na ext4.
//!
//! Na płycie (PID 1): dysk `KARMAZYN_DISK` (domyślnie `/dev/vda`) montowany
//! jako ext4 pod `/data`. Pusty dysk (same zera na początku) dostaje ext3
//! z dziennikiem JBD2 z [`crate::ext2`]; dysk z nieznanymi danymi czeka na jawne `disk format`.
//! `CYNOBER_DATA_HOME` = `/data/cynober` (klucz węzła `master.key`, sekrety
//! sieci w `client.json`), świat w `worlds/<KARMAZYN_WORLD_NAME albo
//! karmazyn>.kafd` — jak `cynober_worlds`.
//!
//! Na hoście: `KARMAZYN_WORLD=<plik.kafd>` wskazuje świat wprost.
//!
//! Gdy istniejącego świata nie da się wczytać (zły klucz, uszkodzenie),
//! zapis zostaje wstrzymany, żeby go nie nadpisać pustym Store.
//!
//! Zapis jest przyrostowy (`WorldLog`): autosync dopisuje zmienione
//! dokumenty do `<świat>.kafs`, a `sync` i próg rozmiaru dziennika robią
//! pełną migawkę `<świat>.kafd` (z temperaturami) i zerują dziennik.

use karmazyn_kafd::world::{SaveReport, WorldLog};
use karmazyn_kafd::Crypt;
use karmazyn_substrate::Store;
use std::cell::{Cell, RefCell, RefMut};
use std::path::{Path, PathBuf};

pub const DEFAULT_DEVICE: &str = "/dev/vda";
pub const DATA_MOUNT: &str = "/data";
pub const DEFAULT_WORLD: &str = "karmazyn";

fn fs_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('@')
        && !name.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Plik programu na dysku: `<root>/fs/<katalog>/<plik>`. `None`, gdy nazwa wychodzi z katalogu.
pub fn program_path(root: &Path, dir: &str, file: &str) -> Option<PathBuf> {
    (fs_name(dir) && fs_name(file)).then(|| root.join("fs").join(dir).join(file))
}

/// Zapis kopii pliku. Brak katalogu `root` nic nie robi: wirtualny system plików
/// i tak jest w Store.
pub fn project_program(root: &Path, dir: &str, file: &str, data: &[u8]) -> Result<(), String> {
    if !root.is_dir() {
        return Ok(());
    }
    let path = program_path(root, dir, file).ok_or_else(|| "fs: zła ścieżka".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, data).map_err(|e| e.to_string())
}

/// `KARMAZYN_FS_MIRROR=1|true|yes|on`: jawna kopia `karmazyn.fs` w `/data/fs`.
///
/// Domyślnie wyłączona. Świat leży na dysku w kopercie KAFX, a kopia to
/// zwykłe pliki ext4 bez szyfrowania i bez uwierzytelnienia: treść widać
/// z surowego dysku, a podrzucony plik `run` wciągnąłby do Store. Pliki
/// `karmazyn.fs` i bez niej wracają ze światem.
pub fn fs_mirror_enabled() -> bool {
    std::env::var("KARMAZYN_FS_MIRROR")
        .map(|v| matches!(v.trim().to_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

/// Linia startowa o kopii w `<root>/fs`. `None`: kopia wyłączona i nie ma
/// starej. Zawsze ostrzeżenie: jawna treść leży poza KAFX.
pub fn fs_mirror_note(root: &Path, enabled: bool) -> Option<String> {
    let dir = root.join("fs");
    if enabled {
        return Some(format!(
            "KARMAZYN_FS_MIRROR: pliki karmazyn.fs jawnie w {} (poza KAFX)",
            dir.display()
        ));
    }
    dir.is_dir().then(|| {
        format!(
            "{} z poprzedniej wersji: jawne kopie poza KAFX, nieużywane — `disk fs-clean` usuwa",
            dir.display()
        )
    })
}

/// `disk fs-clean`: usuwa `<root>/fs`. Zwraca liczbę usuniętych plików.
/// Bloki ext4 po usuniętych plikach nie są zerowane.
pub fn fs_mirror_clean(root: &Path) -> Result<usize, String> {
    fn count(p: &Path) -> usize {
        std::fs::read_dir(p)
            .map(|rd| {
                rd.flatten()
                    .map(|e| match e.file_type() {
                        Ok(t) if t.is_dir() => count(&e.path()),
                        _ => 1,
                    })
                    .sum()
            })
            .unwrap_or(0)
    }
    let dir = root.join("fs");
    if !dir.is_dir() {
        return Ok(0);
    }
    let n = count(&dir);
    std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(n)
}

/// Odczyt kopii z dysku. Brak pliku albo zła nazwa to `None`.
pub fn read_program(root: &Path, dir: &str, file: &str) -> Option<Vec<u8>> {
    std::fs::read(program_path(root, dir, file)?).ok()
}

/// Świat na dysku.
pub struct Storage {
    pub world: PathBuf,
    pub device: Option<String>,
    crypt: Crypt,
    /// Migawka + dziennik; zakładany przy pierwszym użyciu z `crypt`.
    log: RefCell<Option<WorldLog>>,
    writable: Cell<bool>,
    saves: Cell<u64>,
}

impl Storage {
    pub fn new(world: PathBuf, device: Option<String>) -> Self {
        Storage {
            world,
            device,
            crypt: Crypt::default(),
            log: RefCell::new(None),
            writable: Cell::new(true),
            saves: Cell::new(0),
        }
    }

    fn log(&self) -> RefMut<'_, WorldLog> {
        RefMut::map(self.log.borrow_mut(), |l| {
            l.get_or_insert_with(|| WorldLog::new(&self.world, &self.crypt))
        })
    }

    /// Wczytuje świat, gdy plik istnieje. `Ok(None)` = świata jeszcze nie ma.
    /// Błąd blokuje zapis.
    pub fn load(&self, store: &Store) -> Result<Option<(usize, usize)>, String> {
        match self.log().load(store) {
            Ok(None) => {
                self.writable.set(true);
                Ok(None)
            }
            Ok(Some(r)) => {
                self.writable.set(true);
                Ok(Some((r.atoms, r.bubbles)))
            }
            Err(e) => {
                self.writable.set(false);
                Err(format!("{}: {e} — zapis wstrzymany", self.world.display()))
            }
        }
    }

    /// Wstrzymuje zapis (np. klucz nieodblokowany): plik zostaje nietknięty.
    pub fn hold(&self) {
        self.writable.set(false);
    }

    fn guard(&self) -> Result<(), String> {
        if self.writable.get() {
            Ok(())
        } else {
            Err(format!(
                "{}: świata nie dało się wczytać, zapis wstrzymany (nie nadpisuję)",
                self.world.display()
            ))
        }
    }

    /// Zapis przyrostowy: zmienione dokumenty do dziennika (pełny, gdy
    /// świata jeszcze nie ma albo dziennik przerósł migawkę).
    pub fn save(&self, store: &Store) -> Result<SaveReport, String> {
        self.guard()?;
        let r = self.log().save(store).map_err(|e| e.to_string())?;
        sync_fs(&self.world);
        self.saves.set(self.saves.get() + 1);
        Ok(r)
    }

    /// Pełna migawka (z T) i pusty dziennik — polecenie `sync`.
    pub fn compact(&self, store: &Store) -> Result<SaveReport, String> {
        self.guard()?;
        let r = self.log().compact(store).map_err(|e| e.to_string())?;
        sync_fs(&self.world);
        self.saves.set(self.saves.get() + 1);
        Ok(r)
    }

    /// Bajty dziennika zmian (8 = pusty, 0 = brak pliku).
    pub fn journal_bytes(&self) -> u64 {
        self.log().journal_bytes()
    }

    pub fn writable(&self) -> bool {
        self.writable.get()
    }

    pub fn saves(&self) -> u64 {
        self.saves.get()
    }
}

/// Dysk bez dziennika (ext2 sformatowany przed 2026-11-02, montowany jako
/// ext4): fsync pliku i katalogu nie utrwala bitmap ani deskryptorów grup. Po twardym wyłączeniu
/// następny zapis trafiał na i-węzeł wolny według dysku, a zajęty naprawdę
/// („doubly allocated”). `syncfs` spłukuje cały system plików świata.
#[cfg(target_os = "linux")]
fn sync_fs(world: &Path) {
    use std::os::unix::io::AsRawFd;
    if let Some(dir) = world.parent() {
        if let Ok(d) = std::fs::File::open(dir) {
            unsafe { libc::syncfs(d.as_raw_fd()) };
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn sync_fs(_world: &Path) {}

/// Ścieżka świata w `data_home` (jak `cynober_paths.worlds_home()`).
pub fn world_in_data_home() -> PathBuf {
    let name = std::env::var("KARMAZYN_WORLD_NAME")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_WORLD.into());
    karmazyn_kafd::cipher::data_home()
        .join("worlds")
        .join(format!("{name}.kafd"))
}

/// Czy początek urządzenia (do 1 MiB) to same zera — tylko taki dysk
/// formatujemy bez pytania.
pub fn is_blank(device: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let mut f = std::fs::File::open(device)?;
    let mut buf = vec![0u8; 1 << 20];
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(buf[..n].iter().all(|b| *b == 0))
}

/// Zakłada ext3 z dziennikiem na całym urządzeniu (albo pliku obrazu).
pub fn format(device: &Path) -> Result<crate::ext2::Layout, String> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(device)
        .map_err(|e| format!("{}: {e}", device.display()))?;
    let size = f.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0);
    let mut uuid = [0u8; 16];
    getrandom::getrandom(&mut uuid).map_err(|e| e.to_string())?;
    let layout = crate::ext2::format(&mut f, size, now, uuid).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    Ok(layout)
}

/// devtmpfs na `/dev`, raz na proces (konsola i dysk wołają to oba).
/// `Some` = opis błędu.
#[cfg(target_os = "linux")]
pub fn mount_dev() -> Option<String> {
    use std::ffi::CString;
    use std::sync::OnceLock;
    static DONE: OnceLock<Option<String>> = OnceLock::new();
    DONE.get_or_init(|| {
        let _ = std::fs::create_dir_all("/dev");
        let src = CString::new("devtmpfs").unwrap();
        let dst = CString::new("/dev").unwrap();
        // SAFETY: wskaźniki na żywe CString; data = NULL.
        let rc = unsafe {
            libc::mount(src.as_ptr(), dst.as_ptr(), src.as_ptr(), 0, std::ptr::null())
        };
        if rc == 0 {
            return None;
        }
        let e = std::io::Error::last_os_error();
        (e.raw_os_error() != Some(libc::EBUSY)).then(|| format!("mount /dev: {e}"))
    })
    .clone()
}

/// PID 1 na Linuksie: `/dev` (devtmpfs) i moduły (raz), potem czeka chwilę
/// na urządzenie. Zwraca opis kroków, które się nie udały.
#[cfg(target_os = "linux")]
pub fn prepare(device: &Path) -> Vec<String> {
    use std::time::{Duration, Instant};

    let mut warn = Vec::new();
    if let Some(e) = mount_dev() {
        warn.push(e);
    }
    warn.extend(load_modules().iter().cloned());

    let end = Instant::now() + Duration::from_secs(3);
    while !device.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    warn
}

/// Moduły z `/lib/modules` w kolejności nazw (prefiks `NN-` ustala
/// zależności), raz na proces — dysk i sieć wołają to oba.
#[cfg(target_os = "linux")]
pub fn load_modules() -> &'static [String] {
    use std::sync::OnceLock;
    static DONE: OnceLock<Vec<String>> = OnceLock::new();
    DONE.get_or_init(load_modules_once)
}

#[cfg(not(target_os = "linux"))]
pub fn load_modules() -> &'static [String] {
    &[]
}

#[cfg(target_os = "linux")]
fn load_modules_once() -> Vec<String> {
    use std::ffi::CString;
    let mut warn = Vec::new();
    if let Ok(dir) = std::fs::read_dir("/lib/modules") {
        let mut mods: Vec<PathBuf> = dir
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "ko"))
            .collect();
        mods.sort();
        for m in mods {
            let Ok(image) = std::fs::read(&m) else {
                warn.push(format!("read {}", m.display()));
                continue;
            };
            let params = CString::new("").unwrap();
            // SAFETY: obraz modułu żyje do końca wywołania.
            let rc = unsafe {
                libc::syscall(
                    libc::SYS_init_module,
                    image.as_ptr(),
                    image.len() as libc::c_ulong,
                    params.as_ptr(),
                )
            };
            if rc != 0 {
                let e = std::io::Error::last_os_error();
                if e.raw_os_error() != Some(libc::EEXIST) {
                    warn.push(format!("insmod {}: {e}", m.display()));
                }
            }
        }
    }
    warn
}

#[cfg(not(target_os = "linux"))]
pub fn prepare(_device: &Path) -> Vec<String> {
    Vec::new()
}

/// `mount -t ext4 device target`.
#[cfg(target_os = "linux")]
pub fn mount_ext4(device: &Path, target: &Path) -> Result<(), String> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    std::fs::create_dir_all(target).map_err(|e| format!("{}: {e}", target.display()))?;
    let src = CString::new(device.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    let dst = CString::new(target.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    let fs = CString::new("ext4").unwrap();
    // zapisy i metadane od razu na dysk (MS_SYNCHRONOUS) — dziennik chroni nowe
    // dyski, a ext2 sprzed dziennika nie ma innej ochrony; bez czasu odczytu (MS_NOATIME)
    let flags = libc::MS_SYNCHRONOUS | libc::MS_NOATIME;
    // SAFETY: wskaźniki na żywe CString; data = NULL.
    let rc = unsafe { libc::mount(src.as_ptr(), dst.as_ptr(), fs.as_ptr(), flags, std::ptr::null()) };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("mount {}: {}", device.display(), std::io::Error::last_os_error()))
    }
}

#[cfg(not(target_os = "linux"))]
pub fn mount_ext4(_device: &Path, _target: &Path) -> Result<(), String> {
    Err("mount ext4 tylko na Linuksie (płyta)".into())
}

/// PID 1: dysk → ext4 pod `/data` → świat w `data_home`. Zwraca magazyn
/// (gdy dysk jest gotowy) i opis do linii startowej.
pub fn attach_device(device: &str, allow_format: bool) -> (Option<Storage>, Result<String, String>) {
    let dev = Path::new(device);
    let warn = prepare(dev);
    if !dev.exists() {
        let extra = if warn.is_empty() { String::new() } else { format!(" ({})", warn.join("; ")) };
        return (None, Err(format!("{device}: brak urządzenia{extra}")));
    }
    let target = Path::new(DATA_MOUNT);
    let mut note = String::new();
    if mount_ext4(dev, target).is_err() {
        let blank = is_blank(dev).unwrap_or(false);
        if !blank && !allow_format {
            return (
                None,
                Err(format!("{device}: nie ext4 i nie pusty — `disk format` wyczyści go i założy ext3 z dziennikiem")),
            );
        }
        if let Err(e) = format(dev) {
            return (None, Err(format!("{device}: format: {e}")));
        }
        if let Err(e) = mount_ext4(dev, target) {
            return (None, Err(e));
        }
        note = ", sformatowano".into();
    }
    // jawne CYNOBER_DATA_HOME wygrywa; inaczej katalog na dysku — przez
    // nadpisanie w procesie, nie `setenv` (wątki konsoli już działają)
    if std::env::var_os("CYNOBER_DATA_HOME").is_none() {
        karmazyn_kafd::cipher::set_data_home(target.join("cynober"));
    }
    let storage = Storage::new(world_in_data_home(), Some(device.to_string()));
    (Some(storage), Ok(format!("{device} ext4 → {DATA_MOUNT}{note}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_roundtrip_and_refuses_unreadable_world() {
        let dir = std::env::temp_dir().join(format!("shell_world_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("swiat.kafd");
        let mut st = Storage::new(path.clone(), None);
        st.crypt = Crypt::with_master(&[5u8; 32]);
        let s = Store::new(true);
        assert_eq!(st.load(&s).unwrap(), None);
        let a = s.atom_new("var", "x", 60.0);
        let b = s.bubble_new("r", None);
        s.set_root(b);
        s.bind(b, "x", a).unwrap();
        st.save(&s).unwrap();

        let t = Store::new(true);
        assert_eq!(st.load(&t).unwrap(), Some((1, 1)));
        assert_eq!(t.lookup(b, "x"), Some(a));

        // zły klucz: odczyt zawodzi, zapis wstrzymany, plik nietknięty
        let before = std::fs::read(&path).unwrap();
        let mut bad = Storage::new(path.clone(), None);
        bad.crypt = Crypt::with_master(&[6u8; 32]);
        assert!(bad.load(&Store::new(true)).is_err());
        assert!(!bad.writable());
        assert!(bad.save(&Store::new(true)).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blank_detection_and_format_file() {
        let dir = std::env::temp_dir().join(format!("shell_blank_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join("disk.img");
        std::fs::File::create(&img).unwrap().set_len(8 << 20).unwrap();
        assert!(is_blank(&img).unwrap());
        format(&img).unwrap();
        assert!(!is_blank(&img).unwrap());
        let head = std::fs::read(&img).unwrap();
        assert!(crate::ext2::has_ext_superblock(&head[..2048]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn program_file_lands_on_disk_and_refuses_escape() {
        let dir = std::env::temp_dir().join(format!("shell_fs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        project_program(&dir, "prog", "hej.lua", b"return 6*7").unwrap();
        assert_eq!(
            read_program(&dir, "prog", "hej.lua").as_deref(),
            Some(&b"return 6*7"[..])
        );
        assert!(program_path(&dir, "..", "x").is_none());
        assert!(read_program(&dir, "..", "hej.lua").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mirror_note_and_clean() {
        let dir = std::env::temp_dir().join(format!("shell_fs_mirror_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // wyłączona i bez starej kopii: nic do powiedzenia
        assert_eq!(fs_mirror_note(&dir, false), None);
        assert!(fs_mirror_note(&dir, true).unwrap().contains("jawnie"));
        assert_eq!(fs_mirror_clean(&dir).unwrap(), 0);

        project_program(&dir, "prog", "a.lua", b"return 1").unwrap();
        project_program(&dir, "notatki", "b", b"tajne").unwrap();
        assert!(fs_mirror_note(&dir, false).unwrap().contains("disk fs-clean"));
        assert_eq!(fs_mirror_clean(&dir).unwrap(), 2);
        assert!(!dir.join("fs").exists());
        assert_eq!(fs_mirror_note(&dir, false), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
