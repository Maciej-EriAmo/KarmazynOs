//! KAFX / KX1 — AES-256-GCM, klucz per świat. Zgodne z `DBase/karmazyn_cipher.py`.
//!
//! ```text
//! KAFX:  "KAFX" | ver=1 | kdf=1 | flags u16=0 | wlen u16 | świat | nonce 12 | AES-GCM(KAFD)
//!        AAD = "KAFX" | ver | kdf | świat
//! KX1:   "KX1\0" | nonce 12 | AES-GCM(atom.data),  AAD = id atomu (UTF-8)
//! klucz świata = HKDF-SHA256(master, salt="karmazyn-kafx-v1", info="world:<nazwa>")
//! ```
//!
//! Master: `CYNOBER_MASTER_KEY` / `KARMAZYN_MASTER_KEY` (64 hex, 32 znaki ASCII
//! albo dowolny napis → SHA-256), plik `CYNOBER_MASTER_KEY_FILE` /
//! `KARMAZYN_MASTER_KEY_FILE`, albo `{data_home}/master.key` (tworzony przy
//! pierwszym zapisie). Stary XOR ze stałym seedem — tylko odczyt.
//!
//! Odczyt świata szyfrowanego ([`Accept::Sealed`], `Crypt::accept`) przyjmuje
//! tylko KAFX: jawny KAFD na dysku to podmiana bez klucza, stary XOR wchodzi
//! jednorazowo z `KARMAZYN_KAFD_LEGACY_XOR=1`. Narzędzia i testy zgodności
//! czytają wszystko ([`Accept::Any`], `open_stored_bytes`, `Reader::from_path`).

use crate::{err, Error, Result, KAFX_MAGIC, KX1_MAGIC, MAGIC};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const KAFX_VERSION: u8 = 1;
pub const KAFX_KDF_HKDF: u8 = 1;
pub const NONCE_LEN: usize = 12;
pub const KEY_LEN: usize = 32;
pub const HKDF_SALT: &[u8] = b"karmazyn-kafx-v1";
const PHI_XOR_SEED: &[u8] = b"KARMAZYN_PHI_ROOT_SPACE_V1_SEED";
const KAFS_MAGIC: &[u8; 4] = b"KAFS";

/// `KARMAZYN_KAFD_PLAIN=1|true|yes|on` — zapis bez koperty (debug).
pub fn plain_requested() -> bool {
    std::env::var("KARMAZYN_KAFD_PLAIN")
        .map(|v| matches!(v.trim().to_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

/// Nazwa świata z nazwy pliku (rdzeń bez rozszerzenia), inaczej `_default`.
pub fn infer_world_from_path(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "_default".into())
}

fn parse_key_material(raw: &str) -> Vec<u8> {
    let s = raw.trim();
    if s.len() == 64 {
        if let Some(b) = from_hex(s) {
            return b;
        }
    }
    if s.chars().count() == 32 && s.is_ascii() {
        return s.as_bytes().to_vec();
    }
    Sha256::digest(s.as_bytes()).to_vec()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    (0..s.len())
        .step_by(2)
        .map(|i| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()))
        .collect()
}

fn env_nonempty(keys: &[&str]) -> Option<String> {
    keys.iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(|v| v.trim().to_string())
        .find(|v| !v.is_empty())
}

/// Katalog danych ustawiony przez host (`set_data_home`), przed środowiskiem.
static DATA_HOME: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Host ustawia katalog danych bez `setenv` — np. PID 1 po zamontowaniu
/// dysku, gdy działają już wątki konsoli (zapis do środowiska przy żywych
/// wątkach to wyścig w libc). Ma pierwszeństwo przed `CYNOBER_DATA_HOME`;
/// host, który chce uszanować zmienną, sprawdza ją sam przed wywołaniem.
pub fn set_data_home(dir: PathBuf) {
    *DATA_HOME.write().unwrap_or_else(|e| e.into_inner()) = Some(dir);
}

/// Jak `cynober_paths.data_home()`: `set_data_home`, `CYNOBER_DATA_HOME`,
/// `LOCALAPPDATA/Cynober`, `HOME/.local/share/cynober`.
pub fn data_home() -> PathBuf {
    if let Some(d) = DATA_HOME.read().unwrap_or_else(|e| e.into_inner()).clone() {
        return d;
    }
    if let Some(d) = env_nonempty(&["CYNOBER_DATA_HOME"]) {
        return PathBuf::from(d);
    }
    if let Some(local) = env_nonempty(&["LOCALAPPDATA"]) {
        return PathBuf::from(local).join("Cynober");
    }
    let home = env_nonempty(&["HOME", "USERPROFILE"]).unwrap_or_else(|| "/".into());
    PathBuf::from(home).join(".local").join("share").join("cynober")
}

fn master_key_path() -> PathBuf {
    match env_nonempty(&["CYNOBER_MASTER_KEY_FILE", "KARMAZYN_MASTER_KEY_FILE"]) {
        Some(p) => PathBuf::from(p),
        None => data_home().join("master.key"),
    }
}

// ── klucz główny pod hasłem (KWK1) ───────────────────────────────────────
//
// ```text
// KWK1: "KWK1" | ver=1 | kdf=1 (Argon2id) | m_kib u32 | t u32 | p u32
//       | sól 16 | nonce 12 | AES-256-GCM(klucz główny 32 B), AAD = nagłówek
// ```
//
// Na płycie `master.key` leży na tym samym dysku co światy, więc goły klucz
// nie chroni niczego przed kimś, kto ma dysk. W trybie hasła (`require_passphrase`)
// plik jest kopertą KWK1, a klucz jest tylko w pamięci procesu po odblokowaniu.
// Host (DBase, Python) dalej używa gołego `master.key`.

pub const KWK_MAGIC: &[u8; 4] = b"KWK1";
const KWK_VERSION: u8 = 1;
const KWK_KDF_ARGON2ID: u8 = 1;
const KWK_SALT_LEN: usize = 16;
const KWK_HEADER_LEN: usize = 4 + 2 + 12 + KWK_SALT_LEN + NONCE_LEN;

/// Koszt Argon2id: pamięć (KiB), przebiegi, wątki.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfCost {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

impl KdfCost {
    /// Minimum OWASP dla Argon2id (19 MiB, 2 przebiegi): płyta ma 256 MB RAM
    /// i bywa emulowana (QEMU TCG). Parametry są w nagłówku pliku.
    pub const DEFAULT: KdfCost = KdfCost { m_kib: 19 * 1024, t: 2, p: 1 };
    /// Górna granica pamięci przy odczycie z dysku (64 MiB, jak sterta Lua).
    pub const MAX_M_KIB: u32 = 64 * 1024;
}

static UNLOCKED: std::sync::Mutex<Option<[u8; KEY_LEN]>> = std::sync::Mutex::new(None);
static REQUIRE_PASSPHRASE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Tryb hasła (płyta): goły klucz nigdy nie trafia na dysk, a koperta KWK1
/// bez odblokowania to błąd.
pub fn require_passphrase(on: bool) {
    REQUIRE_PASSPHRASE.store(on, std::sync::atomic::Ordering::SeqCst);
}

fn passphrase_required() -> bool {
    REQUIRE_PASSPHRASE.load(std::sync::atomic::Ordering::SeqCst)
}

/// Klucz odblokowany hasłem, do końca procesu.
pub fn set_unlocked_master(key: [u8; KEY_LEN]) {
    *UNLOCKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(key);
}

fn unlocked_master() -> Option<[u8; KEY_LEN]> {
    *UNLOCKED.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn is_wrapped_key(data: &[u8]) -> bool {
    data.starts_with(KWK_MAGIC)
}

fn kwk_key(passphrase: &[u8], salt: &[u8], cost: KdfCost) -> Result<[u8; KEY_LEN]> {
    let params = argon2::Params::new(cost.m_kib, cost.t, cost.p, Some(KEY_LEN))
        .map_err(|e| Error(format!("Argon2: parametry: {e}")))?;
    let a2 = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = [0u8; KEY_LEN];
    a2.hash_password_into(passphrase, salt, &mut out)
        .map_err(|e| Error(format!("Argon2: {e}")))?;
    Ok(out)
}

/// Koperta KWK1 klucza głównego pod hasłem.
pub fn wrap_master(master: &[u8; KEY_LEN], passphrase: &[u8], cost: KdfCost) -> Result<Vec<u8>> {
    if passphrase.is_empty() {
        return err("puste hasło");
    }
    let mut salt = [0u8; KWK_SALT_LEN];
    getrandom::getrandom(&mut salt).map_err(|e| Error(format!("losowość: {e}")))?;
    let nonce = random_nonce()?;
    let mut out = KWK_MAGIC.to_vec();
    out.extend([KWK_VERSION, KWK_KDF_ARGON2ID]);
    out.extend(cost.m_kib.to_be_bytes());
    out.extend(cost.t.to_be_bytes());
    out.extend(cost.p.to_be_bytes());
    out.extend(salt);
    out.extend(nonce);
    let key = kwk_key(passphrase, &salt, cost)?;
    let ct = seal(&key, &nonce, master, &out)?;
    out.extend(ct);
    Ok(out)
}

/// Odpakowanie KWK1. Złe hasło i uszkodzony plik dają ten sam błąd.
pub fn unwrap_master(blob: &[u8], passphrase: &[u8]) -> Result<[u8; KEY_LEN]> {
    if !is_wrapped_key(blob) || blob.len() != KWK_HEADER_LEN + KEY_LEN + 16 {
        return err("master.key: to nie jest koperta KWK1");
    }
    if blob[4] != KWK_VERSION || blob[5] != KWK_KDF_ARGON2ID {
        return err(format!("master.key: nieznana wersja/KDF {}/{}", blob[4], blob[5]));
    }
    let u32be = |o: usize| u32::from_be_bytes(blob[o..o + 4].try_into().unwrap());
    let cost = KdfCost { m_kib: u32be(6), t: u32be(10), p: u32be(14) };
    // plik z dysku nie może kazać zjeść pamięci procesu 1: płyta ma 256 MB,
    // a nieudana alokacja w PID 1 to panika jądra zamiast błędu
    if cost.m_kib > KdfCost::MAX_M_KIB || cost.t > 16 || cost.p > 4 {
        return err("master.key: koszt KDF poza zakresem");
    }
    let salt = &blob[18..18 + KWK_SALT_LEN];
    let nonce = &blob[18 + KWK_SALT_LEN..KWK_HEADER_LEN];
    let key = kwk_key(passphrase, salt, cost)?;
    let plain = Aes256Gcm::new((&key).into())
        .decrypt(Nonce::from_slice(nonce), Payload { msg: &blob[KWK_HEADER_LEN..], aad: &blob[..KWK_HEADER_LEN] })
        .map_err(|_| Error("master.key: złe hasło albo uszkodzony plik".into()))?;
    plain
        .as_slice()
        .try_into()
        .map_err(|_| Error("master.key: zła długość klucza".into()))
}

/// Stan pliku klucza na dysku (dla shella przy starcie).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyFile {
    Missing,
    /// Goły klucz (host albo starsza płyta).
    Raw,
    Wrapped(Vec<u8>),
}

pub fn key_file_state() -> Result<KeyFile> {
    let path = master_key_path();
    match std::fs::read(&path) {
        Ok(d) if is_wrapped_key(&d) => Ok(KeyFile::Wrapped(d)),
        Ok(_) => Ok(KeyFile::Raw),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(KeyFile::Missing),
        Err(e) => Err(e.into()),
    }
}

/// Goły klucz z pliku (do zapakowania przy migracji).
pub fn read_raw_master() -> Result<[u8; KEY_LEN]> {
    let data = std::fs::read(master_key_path())?;
    if is_wrapped_key(&data) {
        return err("master.key już jest pod hasłem");
    }
    let k = if data.len() >= KEY_LEN { data[..KEY_LEN].to_vec() } else { Sha256::digest(&data).to_vec() };
    Ok(k.as_slice().try_into().expect("32 B"))
}

/// Zapisuje kopertę KWK1 jako `master.key` (tmp + fsync + rename) i
/// odblokowuje klucz w procesie.
pub fn store_wrapped_master(master: [u8; KEY_LEN], passphrase: &[u8], cost: KdfCost) -> Result<PathBuf> {
    let path = master_key_path();
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    crate::atomic_replace(&path, &wrap_master(&master, passphrase, cost)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    set_unlocked_master(master);
    Ok(path)
}

/// Nowy losowy klucz główny.
pub fn new_master() -> Result<[u8; KEY_LEN]> {
    let mut k = [0u8; KEY_LEN];
    getrandom::getrandom(&mut k).map_err(|e| Error(format!("losowość: {e}")))?;
    Ok(k)
}

/// `resolve_master_key`: zmienna środowiska, plik, albo nowy losowy klucz w pliku.
/// Koperta KWK1 wymaga wcześniejszego odblokowania; w trybie hasła brak
/// pliku to błąd (goły klucz nie powstaje).
pub fn resolve_master_key(create: bool) -> Result<Vec<u8>> {
    if let Some(raw) = env_nonempty(&["CYNOBER_MASTER_KEY", "KARMAZYN_MASTER_KEY"]) {
        return Ok(parse_key_material(&raw));
    }
    if let Some(k) = unlocked_master() {
        return Ok(k.to_vec());
    }
    let path = master_key_path();
    if path.is_file() {
        let data = std::fs::read(&path)?;
        if is_wrapped_key(&data) {
            return err(format!("{}: klucz pod hasłem, nieodblokowany (`odblokuj`)", path.display()));
        }
        if passphrase_required() {
            return err(format!("{}: goły klucz w trybie hasła", path.display()));
        }
        return Ok(if data.len() >= KEY_LEN {
            data[..KEY_LEN].to_vec()
        } else {
            Sha256::digest(&data).to_vec()
        });
    }
    if !create {
        return err(format!("brak master key ({})", path.display()));
    }
    if passphrase_required() {
        return err(format!("brak master key ({}) — klucz tworzy shell z hasłem", path.display()));
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut key = vec![0u8; KEY_LEN];
    getrandom::getrandom(&mut key).map_err(|e| Error(format!("losowość: {e}")))?;
    // klucz musi przeżyć twarde wyłączenie: bez niego świat jest nie do odczytania
    crate::atomic_replace(&path, &key)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(key)
}

/// Klucz główny podany jawnie albo z `resolve_master_key(create=true)`.
fn master_or_default(master: Option<&[u8]>) -> Result<Vec<u8>> {
    match master {
        Some(m) => Ok(m.to_vec()),
        None => resolve_master_key(true),
    }
}

/// `derive_world_key`: HKDF-SHA256(master, salt, "world:" + nazwa).
pub fn derive_world_key(world: &str, master: Option<&[u8]>) -> Result<[u8; KEY_LEN]> {
    let master = master_or_default(master)?;
    let name = if world.is_empty() { "_default" } else { world };
    let mut info = b"world:".to_vec();
    info.extend_from_slice(name.as_bytes());
    let mut okm = [0u8; KEY_LEN];
    Hkdf::<Sha256>::new(Some(HKDF_SALT), &master)
        .expand(&info, &mut okm)
        .map_err(|_| Error("HKDF: zła długość".into()))?;
    Ok(okm)
}

fn random_nonce() -> Result<[u8; NONCE_LEN]> {
    let mut n = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut n).map_err(|e| Error(format!("losowość: {e}")))?;
    Ok(n)
}

fn seal(key: &[u8; KEY_LEN], nonce: &[u8; NONCE_LEN], plain: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    Aes256Gcm::new(key.into())
        .encrypt(Nonce::from_slice(nonce), Payload { msg: plain, aad })
        .map_err(|_| Error("AES-GCM: szyfrowanie".into()))
}

fn open(key: &[u8; KEY_LEN], nonce: &[u8], ct: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    Aes256Gcm::new(key.into())
        .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad })
        .map_err(|_| Error("KAFX: zły klucz, zły świat albo uszkodzony plik".into()))
}

fn kafx_aad(world: &[u8]) -> Vec<u8> {
    let mut aad = KAFX_MAGIC.to_vec();
    aad.extend([KAFX_VERSION, KAFX_KDF_HKDF]);
    aad.extend_from_slice(world);
    aad
}

/// `wrap_kafx`: koperta całego bloba (świat jawnie w nagłówku).
pub fn wrap_kafx(plain: &[u8], world: &str, master: Option<&[u8]>) -> Result<Vec<u8>> {
    wrap_kafx_with_nonce(plain, world, master, &random_nonce()?)
}

/// Jak `wrap_kafx`, z podanym nonce (testy zgodności). Nonce nie może się
/// powtórzyć dla tego samego klucza — w produkcji tylko `wrap_kafx`.
#[doc(hidden)]
pub fn wrap_kafx_with_nonce(
    plain: &[u8],
    world: &str,
    master: Option<&[u8]>,
    nonce: &[u8; NONCE_LEN],
) -> Result<Vec<u8>> {
    let world = if world.is_empty() { "_default" } else { world };
    let w = world.as_bytes();
    if w.len() > 65535 {
        return err("nazwa świata za długa");
    }
    let key = derive_world_key(world, master)?;
    let ct = seal(&key, nonce, plain, &kafx_aad(w))?;
    let mut out = Vec::with_capacity(10 + w.len() + NONCE_LEN + ct.len());
    out.extend_from_slice(KAFX_MAGIC);
    out.extend([KAFX_VERSION, KAFX_KDF_HKDF]);
    out.extend(0u16.to_be_bytes());
    out.extend((w.len() as u16).to_be_bytes());
    out.extend_from_slice(w);
    out.extend_from_slice(nonce);
    out.extend(ct);
    Ok(out)
}

/// `unwrap_kafx`. `world`: gdy podany, musi się zgadzać ze światem w pliku.
pub fn unwrap_kafx(blob: &[u8], world: Option<&str>, master: Option<&[u8]>) -> Result<Vec<u8>> {
    if blob.len() < 10 + NONCE_LEN || !blob.starts_with(KAFX_MAGIC) {
        return err("to nie jest koperta KAFX");
    }
    let (ver, kdf) = (blob[4], blob[5]);
    if ver != KAFX_VERSION {
        return err(format!("KAFX: nieznana wersja {ver}"));
    }
    if kdf != KAFX_KDF_HKDF {
        return err(format!("KAFX: nieznany KDF {kdf}"));
    }
    let wlen = u16::from_be_bytes([blob[8], blob[9]]) as usize;
    let off = 10 + wlen;
    if blob.len() < off + NONCE_LEN + 16 {
        return err("KAFX: za krótki blob");
    }
    let wbytes = &blob[10..off];
    let stored = String::from_utf8_lossy(wbytes).into_owned();
    if let Some(w) = world.filter(|w| !w.is_empty()) {
        if w != stored {
            return err(format!("KAFX: świat w pliku {stored:?} ≠ żądany {w:?}"));
        }
    }
    let key = derive_world_key(&stored, master)?;
    open(&key, &blob[off..off + NONCE_LEN], &blob[off + NONCE_LEN..], &kafx_aad(wbytes))
}

/// `wrap_payload` (KX1): koperta danych atomu, AAD = id atomu.
pub fn wrap_payload(plain: &[u8], world: &str, aad: &[u8], master: Option<&[u8]>) -> Result<Vec<u8>> {
    wrap_payload_with_nonce(plain, world, aad, master, &random_nonce()?)
}

#[doc(hidden)]
pub fn wrap_payload_with_nonce(
    plain: &[u8],
    world: &str,
    aad: &[u8],
    master: Option<&[u8]>,
    nonce: &[u8; NONCE_LEN],
) -> Result<Vec<u8>> {
    let key = derive_world_key(world, master)?;
    let mut out = KX1_MAGIC.to_vec();
    out.extend_from_slice(nonce);
    out.extend(seal(&key, nonce, plain, aad)?);
    Ok(out)
}

pub fn unwrap_payload(blob: &[u8], world: &str, aad: &[u8], master: Option<&[u8]>) -> Result<Vec<u8>> {
    if !blob.starts_with(KX1_MAGIC) || blob.len() < 4 + NONCE_LEN + 16 {
        return err("to nie jest koperta KX1");
    }
    let key = derive_world_key(world, master)?;
    open(&key, &blob[4..4 + NONCE_LEN], &blob[4 + NONCE_LEN..], aad)
}

pub fn is_kafx(data: &[u8]) -> bool {
    data.starts_with(KAFX_MAGIC)
}

pub fn is_kx1(data: &[u8]) -> bool {
    data.starts_with(KX1_MAGIC)
}

/// Historyczny XOR (SHA-256-CTR ze stałym seedem) — tylko odczyt starych plików.
pub fn legacy_phi_xor(data: &[u8]) -> Vec<u8> {
    let key_hash = Sha256::digest(PHI_XOR_SEED);
    let mut out = Vec::with_capacity(data.len());
    for (counter, block) in data.chunks(32).enumerate() {
        let mut h = Sha256::new();
        h.update(key_hash);
        h.update((counter as u64).to_be_bytes());
        let stream = h.finalize();
        out.extend(block.iter().zip(stream.iter()).map(|(b, s)| b ^ s));
    }
    out
}

/// Tryb odczytu przechowanego bloba.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stored {
    Kafx,
    Plain,
    XorLegacy,
}

/// Co wolno przyjąć z dysku jako świat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accept {
    /// Tylko koperta KAFX. Świat zapisywany szyfrowanie nie może wrócić
    /// z dysku jako jawny KAFD (podmiana bez klucza). Stary XOR (stałe
    /// ziarno, brak integralności) tylko z `KARMAZYN_KAFD_LEGACY_XOR=1`.
    Sealed,
    /// KAFX, jawny KAFD/KAFS i stary XOR: narzędzia, testy zgodności,
    /// świat zapisywany jawnie (`KARMAZYN_KAFD_PLAIN`, `Crypt::plain`).
    Any,
}

/// `KARMAZYN_KAFD_LEGACY_XOR=1|true|yes|on`: jednorazowe wczytanie świata
/// w starym XOR do szyfrowanego Store (następny zapis to KAFX).
pub fn legacy_xor_allowed() -> bool {
    std::env::var("KARMAZYN_KAFD_LEGACY_XOR")
        .map(|v| matches!(v.trim().to_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

/// `open_stored_bytes`: KAFX → odszyfruj; KAFD/KAFS → bez zmian; stary XOR.
/// Przyjmuje wszystko ([`Accept::Any`]); świat szyfrowany czyta
/// [`open_stored_bytes_with`] z [`Accept::Sealed`].
pub fn open_stored_bytes(data: &[u8], world: Option<&str>, master: Option<&[u8]>) -> Result<(Vec<u8>, Stored)> {
    open_stored_bytes_with(data, world, master, Accept::Any)
}

/// Jak [`open_stored_bytes`], z zasadą, co wolno przyjąć.
pub fn open_stored_bytes_with(
    data: &[u8],
    world: Option<&str>,
    master: Option<&[u8]>,
    accept: Accept,
) -> Result<(Vec<u8>, Stored)> {
    let sealed = accept == Accept::Sealed;
    if is_kafx(data) {
        return Ok((unwrap_kafx(data, world, master)?, Stored::Kafx));
    }
    if data.starts_with(MAGIC) || data.starts_with(KAFS_MAGIC) {
        if sealed {
            return err(
                "świat szyfrowany, a plik jest jawny (KAFD bez koperty KAFX) — możliwa podmiana; \
                 KARMAZYN_KAFD_PLAIN=1 tylko do debugowania",
            );
        }
        return Ok((data.to_vec(), Stored::Plain));
    }
    let xor = legacy_phi_xor(data);
    if xor.starts_with(MAGIC) || xor.starts_with(KAFS_MAGIC) {
        if sealed && !legacy_xor_allowed() {
            return err(
                "świat w starym XOR (bez klucza i bez integralności) — odmowa; \
                 jednorazowa migracja: KARMAZYN_KAFD_LEGACY_XOR=1",
            );
        }
        return Ok((xor, Stored::XorLegacy));
    }
    err("nierozpoznany blob (ani KAFX, ani KAFD/KAFS, ani stary XOR)")
}

/// `encrypt_for_path`: `encrypt=None` → szyfruj, chyba że KARMAZYN_KAFD_PLAIN.
pub fn encrypt_for_path(
    plain: Vec<u8>,
    path: &Path,
    world: Option<&str>,
    master: Option<&[u8]>,
    encrypt: Option<bool>,
) -> Result<Vec<u8>> {
    if !encrypt.unwrap_or_else(|| !plain_requested()) {
        return Ok(plain);
    }
    let w = world.map(str::to_string).unwrap_or_else(|| infer_world_from_path(path));
    wrap_kafx(&plain, &w, master)
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: &[u8] = &[7u8; 32];

    #[test]
    fn hkdf_rfc5869_case1() {
        // RFC 5869 A.1 (SHA-256), pierwsze 32 B OKM
        let ikm = [0x0bu8; 22];
        let salt: Vec<u8> = (0u8..=0x0c).collect();
        let info: Vec<u8> = (0xf0u8..=0xf9).collect();
        let mut okm = [0u8; 32];
        Hkdf::<Sha256>::new(Some(&salt), &ikm).expand(&info, &mut okm).unwrap();
        assert_eq!(
            okm[..8],
            [0x3c, 0xb2, 0x5f, 0x25, 0xfa, 0xac, 0xd5, 0x7a]
        );
    }

    #[test]
    fn kafx_roundtrip_and_world_check() {
        let blob = wrap_kafx(b"KAFD....", "lore", Some(M)).unwrap();
        assert!(is_kafx(&blob));
        assert_eq!(unwrap_kafx(&blob, None, Some(M)).unwrap(), b"KAFD....");
        assert_eq!(unwrap_kafx(&blob, Some("lore"), Some(M)).unwrap(), b"KAFD....");
        assert!(unwrap_kafx(&blob, Some("inny"), Some(M)).unwrap_err().0.contains("świat"));
        assert!(unwrap_kafx(&blob, None, Some(&[8u8; 32])).unwrap_err().0.contains("zły klucz"));
        let mut bad = blob.clone();
        let n = bad.len();
        bad[n - 1] ^= 1;
        assert!(unwrap_kafx(&bad, None, Some(M)).is_err());
    }

    #[test]
    fn kx1_binds_atom_id() {
        let b = wrap_payload(b"dane", "w", b"atom.1", Some(M)).unwrap();
        assert!(is_kx1(&b));
        assert_eq!(unwrap_payload(&b, "w", b"atom.1", Some(M)).unwrap(), b"dane");
        assert!(unwrap_payload(&b, "w", b"atom.2", Some(M)).is_err());
        assert!(unwrap_payload(&b, "x", b"atom.1", Some(M)).is_err());
    }

    const CHEAP: KdfCost = KdfCost { m_kib: 64, t: 1, p: 1 };

    #[test]
    fn kwk_roundtrip_wrong_passphrase_and_tamper() {
        let master = [0x42u8; KEY_LEN];
        let blob = wrap_master(&master, b"haslo", CHEAP).unwrap();
        assert!(is_wrapped_key(&blob));
        assert!(!blob.windows(KEY_LEN).any(|w| w == master), "klucz nie leży jawnie w kopercie");
        assert_eq!(unwrap_master(&blob, b"haslo").unwrap(), master);
        assert!(unwrap_master(&blob, b"zle").unwrap_err().0.contains("złe hasło"));
        // ta sama treść, inna sól i nonce
        assert_ne!(wrap_master(&master, b"haslo", CHEAP).unwrap(), blob);
        // koszt w nagłówku jest w AAD: zmiana (m_kib 64 → 65) psuje odczyt
        let mut t = blob.clone();
        t[9] += 1;
        assert!(unwrap_master(&t, b"haslo").is_err());
        let mut c = blob.clone();
        let n = c.len();
        c[n - 1] ^= 1;
        assert!(unwrap_master(&c, b"haslo").is_err());
        assert!(wrap_master(&master, b"", CHEAP).is_err());
    }

    #[test]
    fn kwk_refuses_absurd_cost_from_disk() {
        let mut blob = wrap_master(&[1u8; KEY_LEN], b"x", CHEAP).unwrap();
        blob[6..10].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(unwrap_master(&blob, b"x").unwrap_err().0.contains("poza zakresem"));
        // 1 GiB: więcej niż RAM płyty — odmowa przed alokacją
        blob[6..10].copy_from_slice(&(1024u32 * 1024).to_be_bytes());
        assert!(unwrap_master(&blob, b"x").unwrap_err().0.contains("poza zakresem"));
        let blob = wrap_master(&[1u8; KEY_LEN], b"x", KdfCost::DEFAULT).unwrap();
        assert_eq!(unwrap_master(&blob, b"x").unwrap(), [1u8; KEY_LEN]);
    }

    #[test]
    fn sealed_accepts_only_kafx() {
        let plain = b"KAFD jawny swiat ktory ma wiecej niz 32 bajty".to_vec();
        let sealed = wrap_kafx(&plain, "w", Some(M)).unwrap();
        let xor = legacy_phi_xor(&plain);
        let open = |d: &[u8], a| open_stored_bytes_with(d, Some("w"), Some(M), a);
        assert_eq!(open(&sealed, Accept::Sealed).unwrap(), (plain.clone(), Stored::Kafx));
        assert!(open(&plain, Accept::Sealed).unwrap_err().0.contains("jawny"));
        // XOR w trybie Sealed zależy od KARMAZYN_KAFD_LEGACY_XOR, którą test
        // w world.rs ustawia na chwilę równolegle: sprawdza to tamten test
        assert_eq!(open(&plain, Accept::Any).unwrap().1, Stored::Plain);
        assert_eq!(open(&xor, Accept::Any).unwrap().1, Stored::XorLegacy);
    }

    #[test]
    fn key_material_and_xor() {
        assert_eq!(parse_key_material(&"ab".repeat(32)), vec![0xab; 32]);
        assert_eq!(parse_key_material("0123456789abcdef0123456789ABCDEF!"), Sha256::digest(b"0123456789abcdef0123456789ABCDEF!").to_vec());
        assert_eq!(parse_key_material("x".repeat(32).as_str()), vec![b'x'; 32]);
        let x = legacy_phi_xor(b"KAFD stary plik ktory ma wiecej niz 32 bajty");
        assert_eq!(legacy_phi_xor(&x), b"KAFD stary plik ktory ma wiecej niz 32 bajty");
        let (plain, mode) = open_stored_bytes(&x, None, Some(M)).unwrap();
        assert_eq!((plain.starts_with(b"KAFD"), mode), (true, Stored::XorLegacy));
        assert_eq!(infer_world_from_path(Path::new("dir/lore.kafd")), "lore");
    }
}
