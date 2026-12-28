//! Klient Cynober-Secure-1.3 — natywny odpowiednik `DBase/cynober_client.py`.
//!
//! ```text
//! TCP (L0) → caps (JSON, sort_keys) → anty-replay (ts ±300 s, session_id)
//!          → KEM: HSS (Ring-LWE, proto|standard|production) albo ECDH (X25519)
//!          → auth 1.3: podpisy Ed25519 nad transkryptem fazy 0–1, pinning serwera
//!            klucz = HKDF(sól z KARM_PSK, KEM, transkrypt)  — `identity.rs`,
//!            `DBase/docs/CYNOBER_IDENTITY.md`
//!            [1.2 tylko przy CYNOBER_ALLOW_UNAUTH=1: key = SHA-256(key ‖ psk)]
//!            PSK i profil HSS: środowisko, a gdy puste — aktywny profil
//!            w `{data_home}/client.json` (na płycie `/data/cynober/client.json`,
//!            obok `master.key`). Brak pliku = ECDH.
//!          → HSL-1.1: hsl_link / hsl_cap jako "HSL1" ‖ AES-GCM (AAD stałe)
//!            s_target = HKDF(link_seed ‖ sorted(commits) ‖ epoch ‖ ctx, "hsl-prism")
//!          → RPC: zlib(JSON {query, cap, epoch}) w AES-GCM kluczem ramki
//!            HKDF(s_target ‖ AAD, "hsl-frame"), AAD = kierunek klient→serwer
//! ```
//!
//! Ramka TCP: u32 BE długość + dane (≤ 64 MiB). Szyfrogram: nonce 12 B ‖ AES-GCM.
//! Media (`features: kafs-stream, media:put, media:stream`): ramka KAFS to
//! `0x02 ‖ [typ:1][xfer_id:16][seq:4][total:8][len:4][dane]` (BE) tym samym
//! kluczem co RPC. `put_media`: `MEDIA PUT START` (RPC), ramki DATA bez
//! odpowiedzi, `MEDIA PUT END`. `get_media`: `MEDIA GET` (RPC z `stream`),
//! potem DATA aż do END albo ERR. Tryb `simple` (PBKDF2 + XOR) nie jest
//! obsługiwany: klient nie ogłasza go w caps.

pub mod hss;
pub mod identity;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const PROTO_VERSION: &str = "Cynober-Secure-1.3";
/// 1.0 (legacy, bez HSL i anty-replay) klient natywny odrzuca.
pub const SUPPORTED_VERSIONS: [&str; 3] =
    ["Cynober-Secure-1.3", "Cynober-Secure-1.2", "Cynober-Secure-1.1"];
const HSL_PROTO_VERSIONS: [&str; 2] = ["Cynober-Secure-1.3", "Cynober-Secure-1.2"];
pub const HSL_VERSION: &str = "HSL-1.1";
pub const HSL_TASK: &str = "cynober-rpc";
pub const HSL_PRISMS: [&str; 1] = ["karminql"];
pub const CAP_RPC_QUERY: &str = "rpc:query";
/// `DEFAULT_FEATURES` z `cynober_rpc.py`: KAFS i media.
pub const FEATURES: [&str; 3] = ["kafs-stream", "media:put", "media:stream"];
pub const FEATURE_KAFS: &str = "kafs-stream";
/// `KAFS_CHUNK_MAX`: 1 MiB na ramkę DATA.
pub const KAFS_CHUNK_MAX: usize = 1024 * 1024;
const FRAME_RPC: u8 = 0x01;
const FRAME_KAFS: u8 = 0x02;
const KAFS_DATA: u8 = 1;
const KAFS_END: u8 = 2;
const KAFS_ERR: u8 = 3;
const KAFS_XFER_ID_BYTES: usize = 16;
pub const FRAME_MAX: usize = 64 * 1024 * 1024;
pub const REPLAY_WINDOW_SEC: f64 = 300.0;
pub const DEFAULT_PORT: u16 = 8080;
const HSL_MAGIC: &[u8] = b"HSL1";
const AAD_LINK: &[u8] = b"cynober-hsl-link-v1";
const AAD_CAP: &[u8] = b"cynober-hsl-cap-v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn err<T>(m: impl Into<String>) -> Result<T> {
    Err(Error(m.into()))
}

// ── ramki ────────────────────────────────────────────────────────────────

fn send_frame<W: Write>(w: &mut W, data: &[u8]) -> Result<()> {
    if data.len() > FRAME_MAX {
        return err(format!("Payload za duży: {}", data.len()));
    }
    let mut buf = (data.len() as u32).to_be_bytes().to_vec();
    buf.extend_from_slice(data);
    w.write_all(&buf)?;
    w.flush()?;
    Ok(())
}

fn recv_frame<R: Read>(r: &mut R) -> Result<Vec<u8>> {
    recv_frame_max(r, FRAME_MAX)
}

/// Ramki handshake (caps, KEM, auth, HSL) przychodzą, zanim serwer jest
/// uwierzytelniony: nieznany peer nie może kazać zarezerwować 64 MiB.
/// Największa prawdziwa to `ack` HSS (n×8 B w hex) — dziesiątki KB.
pub const HANDSHAKE_FRAME_MAX: usize = 1024 * 1024;

fn recv_frame_max<R: Read>(r: &mut R, max: usize) -> Result<Vec<u8>> {
    let mut h = [0u8; 4];
    r.read_exact(&mut h)
        .map_err(|e| Error(format!("Połączenie zamknięte przed odebraniem danych ({e})")))?;
    let n = u32::from_be_bytes(h) as usize;
    if n > max {
        return err(format!("Ramka za duża: {n}"));
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b)?;
    Ok(b)
}

/// `_send_json`: klucze posortowane (BTreeMap), separatory jak w Pythonie
/// nie mają znaczenia dla parsera po drugiej stronie.
pub(crate) fn to_sorted_json(v: &Value) -> Vec<u8> {
    fn sort(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                let b: BTreeMap<String, Value> =
                    m.iter().map(|(k, v)| (k.clone(), sort(v))).collect();
                serde_json::to_value(b).expect("mapa")
            }
            Value::Array(a) => Value::Array(a.iter().map(sort).collect()),
            x => x.clone(),
        }
    }
    let sorted = sort(v);
    let mut out = Vec::new();
    write_sorted(&sorted, &mut out);
    out
}

/// Zapis z kluczami w kolejności alfabetycznej niezależnie od cechy
/// `preserve_order` w serde_json (inne crate'y w tej samej kompilacji).
fn write_sorted(v: &Value, out: &mut Vec<u8>) {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push(b'{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.extend_from_slice(b", ");
                }
                out.extend(serde_json::to_vec(k).expect("klucz"));
                out.extend_from_slice(b": ");
                write_sorted(&m[*k], out);
            }
            out.push(b'}');
        }
        Value::Array(a) => {
            out.push(b'[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.extend_from_slice(b", ");
                }
                write_sorted(x, out);
            }
            out.push(b']');
        }
        x => out.extend(serde_json::to_vec(x).expect("wartość")),
    }
}

fn log_frame(log: &mut Vec<u8>, body: &[u8]) {
    log.extend_from_slice(&(body.len() as u32).to_be_bytes());
    log.extend_from_slice(body);
}

/// Wysyła ramkę i dopisuje ją do transkryptu.
fn send_logged(s: &mut TcpStream, log: &mut Vec<u8>, body: &[u8]) -> Result<()> {
    send_frame(s, body)?;
    log_frame(log, body);
    Ok(())
}

/// Odbiera ramkę JSON i dopisuje surowe bajty do transkryptu.
fn recv_logged(s: &mut TcpStream, log: &mut Vec<u8>) -> Result<Value> {
    let raw = recv_frame_max(s, HANDSHAKE_FRAME_MAX)?;
    log_frame(log, &raw);
    serde_json::from_slice(&raw).map_err(|e| Error(format!("JSON: {e}")))
}

fn allow_unauth() -> bool {
    matches!(
        env_nonempty("CYNOBER_ALLOW_UNAUTH").map(|v| v.to_lowercase()).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

// ── kryptografia ─────────────────────────────────────────────────────────

pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).map_err(|e| Error(format!("losowość: {e}")))?;
    Ok(b)
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub(crate) fn unhex(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return err("hex: nieparzysta długość");
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| Error(format!("hex: {e}"))))
        .collect()
}

/// `_CryptoLayer.encrypt` w trybach hss/ecdh: nonce 12 ‖ AES-256-GCM.
fn seal(key: &[u8; 32], data: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    let nonce: [u8; 12] = random()?;
    let ct = Aes256Gcm::new(key.into())
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: data, aad })
        .map_err(|_| Error("AES-GCM: szyfrowanie".into()))?;
    let mut out = nonce.to_vec();
    out.extend(ct);
    Ok(out)
}

fn open(key: &[u8; 32], data: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 12 + 16 {
        return err("ramka za krótka");
    }
    Aes256Gcm::new(key.into())
        .decrypt(Nonce::from_slice(&data[..12]), Payload { msg: &data[12..], aad })
        .map_err(|_| Error("AES-GCM: zły klucz albo uszkodzona ramka (InvalidTag)".into()))
}

pub(crate) fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC dowolny klucz");
    m.update(msg);
    m.finalize().into_bytes().into()
}

/// `karmazyn_hsl._hkdf`: HKDF-SHA256 z solą "karmazyn-hsl-v1".
fn hsl_hkdf(ikm: &[u8], info: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    Hkdf::<Sha256>::new(Some(b"karmazyn-hsl-v1"), ikm)
        .expand(info, &mut out)
        .expect("32 B");
    out
}

/// Klucz sesji ECDH: HKDF(shared, salt="karmazyn-phi-sync", info="handshake-v1").
fn ecdh_key(shared: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    Hkdf::<Sha256>::new(Some(b"karmazyn-phi-sync"), shared)
        .expand(b"handshake-v1", &mut out)
        .expect("32 B");
    out
}

pub(crate) fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

// ── tożsamość węzła ──────────────────────────────────────────────────────

pub(crate) fn env_nonempty(k: &str) -> Option<String> {
    std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// `cynober_paths.data_home()` — ta sama reguła co klucz główny i świat
/// (`karmazyn_kafd::cipher::data_home`, z nadpisaniem hosta `set_data_home`).
pub fn data_home() -> PathBuf {
    karmazyn_kafd::cipher::data_home()
}

/// PSK i profil HSS z aktywnego profilu `client.json` (jak
/// `cynober_client_config.apply_profile_secrets`). Sekcja `server` nie jest
/// sekretem klienta. Brak pliku, zły JSON albo brak klucza = puste.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct ClientSecrets {
    psk: Option<String>,
    hss_profile: Option<String>,
    /// Przypięty klucz serwera (pk hex albo node_id) — Cynober-Secure-1.3.
    server_pk: Option<String>,
}

fn text_field(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn client_secrets_from_value(v: &Value) -> ClientSecrets {
    let Some(profiles) = v.get("profiles").and_then(Value::as_object) else {
        return ClientSecrets::default();
    };
    let active = v.get("active").and_then(Value::as_str).unwrap_or("lokalny");
    let Some(profile) = profiles.get(active) else {
        return ClientSecrets::default();
    };
    ClientSecrets {
        psk: text_field(profile, "psk"),
        hss_profile: text_field(profile, "hss_profile").map(|s| s.to_lowercase()),
        server_pk: text_field(profile, "server_pk").map(|s| s.to_lowercase()),
    }
}

/// Zapieczętowany `client.json` (płyta): KAFX kluczem głównym, świat
/// [`CLIENT_WORLD`]. Leży obok `master.key`, więc PSK nie jest jawny na dysku.
pub const CLIENT_SEALED: &str = "client.kafx";
const CLIENT_PLAIN: &str = "client.json";
const CLIENT_WORLD: &str = "cynober-client";

fn secrets_from_bytes(raw: &[u8]) -> ClientSecrets {
    std::str::from_utf8(raw)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .map(|v| client_secrets_from_value(&v))
        .unwrap_or_default()
}

/// `client.kafx` (gdy jest) albo jawny `client.json` (host, DBase). Brak
/// pliku, zły JSON albo brak klucza = puste. Zapieczętowany plik, którego nie
/// da się otworzyć, to błąd: cichy brak PSK obniżyłby uwierzytelnienie.
fn load_client_secrets(home: &Path) -> Result<ClientSecrets> {
    load_client_secrets_with(home, None)
}

fn load_client_secrets_with(home: &Path, master: Option<&[u8]>) -> Result<ClientSecrets> {
    match std::fs::read(home.join(CLIENT_SEALED)) {
        Ok(blob) => {
            let plain = karmazyn_kafd::cipher::unwrap_kafx(&blob, Some(CLIENT_WORLD), master)
                .map_err(|e| Error(format!("{CLIENT_SEALED}: {}", e.0)))?;
            return Ok(secrets_from_bytes(&plain));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(std::fs::read(home.join(CLIENT_PLAIN))
        .map(|raw| secrets_from_bytes(&raw))
        .unwrap_or_default())
}

/// Płyta: jawny `client.json` → `client.kafx` (KAFX kluczem głównym), jawny
/// plik usunięty. `Ok(false)` = nie było czego pieczętować. Wymaga dostępnego
/// klucza głównego (na płycie: po odblokowaniu hasłem).
pub fn seal_client_config(home: &Path) -> Result<bool> {
    seal_client_config_with(home, None)
}

fn seal_client_config_with(home: &Path, master: Option<&[u8]>) -> Result<bool> {
    let plain_path = home.join(CLIENT_PLAIN);
    let raw = match std::fs::read(&plain_path) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let blob = karmazyn_kafd::cipher::wrap_kafx(&raw, CLIENT_WORLD, master).map_err(|e| Error(e.0))?;
    let sealed = home.join(CLIENT_SEALED);
    karmazyn_kafd::atomic_replace(&sealed, &blob).map_err(|e| Error(e.0))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::remove_file(&plain_path)?;
    Ok(true)
}

fn nonempty(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

/// Środowisko wygrywa z plikiem. Puste (albo same białe znaki) = brak wartości.
fn pick<'a>(from_env: Option<&'a str>, from_file: Option<&'a str>) -> Option<&'a str> {
    nonempty(from_env).or(nonempty(from_file))
}

/// `load_or_create_node_id`: `node_` + 12 hex w `data_home/node_id`.
pub fn node_id() -> String {
    let path = data_home().join("node_id");
    if let Ok(s) = std::fs::read_to_string(&path) {
        let s = s.trim();
        if s.starts_with("node_") && s.len() == 17 {
            return s.to_string();
        }
    }
    let nid = format!("node_{}", hex(&random::<6>().unwrap_or([0; 6])));
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&path, &nid);
    nid
}

/// `load_phi2`: Φ² = SHA-256(KARM_PHI2 albo plik `data_home/phi2`, ≥ 32 B).
pub fn load_phi2() -> [u8; 32] {
    if let Some(env) = env_nonempty("KARM_PHI2") {
        let raw = if env.len() >= 64 { unhex(&env).unwrap_or_else(|_| env.clone().into_bytes()) } else { env.into_bytes() };
        return sha256(&[&raw]);
    }
    let path = data_home().join("phi2");
    if let Ok(d) = std::fs::read(&path) {
        if d.len() >= 32 {
            return sha256(&[&d]);
        }
    }
    let seed: [u8; 32] = random().unwrap_or([0; 32]);
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&path, seed);
    sha256(&[&seed])
}

/// `karmazyn_qkd.load_qkd_bytes`: KARM_QKD_SEED (hex ≥ 64 zn. albo SHA-256
/// tekstu), KARM_QKD_PATH / KARM_QKD_PIPE (hex ≥ 64 zn. albo SHA-256 bajtów).
pub fn load_qkd_seed() -> Result<Option<Vec<u8>>> {
    if let Some(t) = env_nonempty("KARM_QKD_SEED") {
        if t.len() >= 64 && t.chars().all(|c| c.is_ascii_hexdigit()) {
            return unhex(&t).map(Some);
        }
        return Ok(Some(sha256(&[t.as_bytes()]).to_vec()));
    }
    for k in ["KARM_QKD_PATH", "KARM_QKD_PIPE"] {
        if let Some(p) = env_nonempty(k) {
            let data = std::fs::read(&p)?;
            if data.is_empty() {
                return err(format!("pusty {k}"));
            }
            if k == "KARM_QKD_PATH" {
                if let Ok(text) = std::str::from_utf8(&data) {
                    let t = text.trim();
                    if t.len() >= 64 && t.chars().all(|c| c.is_ascii_hexdigit() || c.is_whitespace()) {
                        let h: String = t.split_whitespace().collect();
                        if h.len() >= 64 {
                            return unhex(&h[..64]).map(Some);
                        }
                    }
                }
            }
            return Ok(Some(sha256(&[&data]).to_vec()));
        }
    }
    Ok(None)
}

fn now_f64() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn epoch_sec() -> u64 {
    env_nonempty("KARM_HSL_EPOCH_SEC").and_then(|v| v.parse().ok()).filter(|v| *v > 0).unwrap_or(3600)
}

pub fn current_epoch() -> u64 {
    (now_f64() as u64) / epoch_sec()
}

// ── HSL ──────────────────────────────────────────────────────────────────

fn hybrid_link_seed(shared: &[u8], qkd: Option<&[u8]>) -> Vec<u8> {
    match qkd {
        Some(q) if !q.is_empty() => {
            let mut ikm = q.to_vec();
            ikm.extend_from_slice(shared);
            hsl_hkdf(&ikm, b"hsl-hybrid-qkd-v1").to_vec()
        }
        _ => shared.to_vec(),
    }
}

/// `prism_target` z domyślnym zadaniem i pryzmatami.
fn prism_target(shared: &[u8], ca: &[u8; 32], cb: &[u8; 32], epoch: u64, qkd: Option<&[u8]>) -> [u8; 32] {
    // json.dumps({"task", "prisms"}, sort_keys=True, separators=(",", ":"))
    let prisms: Vec<String> = HSL_PRISMS.iter().map(|p| format!("{:?}", p)).collect();
    let ctx = format!("{{\"prisms\":[{}],\"task\":{:?}}}", prisms.join(","), HSL_TASK);
    let (lo, hi) = if ca <= cb { (ca, cb) } else { (cb, ca) };
    let mut m = hybrid_link_seed(shared, qkd);
    m.extend_from_slice(lo);
    m.extend_from_slice(hi);
    m.extend_from_slice(&epoch.to_be_bytes());
    m.extend_from_slice(ctx.as_bytes());
    hsl_hkdf(&m, b"hsl-prism")
}

fn build_aad(source: &str, target: &str, epoch: u64, direction: &str) -> [u8; 32] {
    let payload = format!("{source}\0{target}\0{HSL_TASK}\0{epoch}\0{direction}");
    sha256(&[b"hsl-aad-v1", payload.as_bytes()])
}

fn capability_token(s_target: &[u8; 32], label: &str) -> String {
    hex(&hmac_sha256(s_target, label.as_bytes()))
}

/// Łącze HSL po stronie klienta.
#[derive(Clone)]
pub struct HslLink {
    pub epoch: u64,
    s_target: [u8; 32],
    pub local_id: String,
    pub remote_id: String,
    pub qkd_hybrid: bool,
    shared: Vec<u8>,
    commit_local: [u8; 32],
    commit_remote: [u8; 32],
    qkd: Option<Vec<u8>>,
}

impl HslLink {
    /// Rotacja epoki jak `ensure_epoch` (KPC to lokalna kontrola w Pythonie,
    /// nie wpływa na klucze).
    fn ensure_epoch(&mut self) {
        let e = current_epoch();
        if e != self.epoch {
            self.epoch = e;
            self.s_target = prism_target(&self.shared, &self.commit_local, &self.commit_remote, e, self.qkd.as_deref());
        }
    }

    /// Klient: żądanie (klient→serwer), odpowiedź (serwer→klient) — DBase 4eca597.
    fn aad_request(&self) -> [u8; 32] {
        build_aad(&self.local_id, &self.remote_id, self.epoch, "req")
    }

    fn aad_response(&self) -> [u8; 32] {
        build_aad(&self.remote_id, &self.local_id, self.epoch, "resp")
    }

    fn frame_key(&self, aad: &[u8; 32]) -> [u8; 32] {
        let mut ikm = self.s_target.to_vec();
        ikm.extend_from_slice(aad);
        hsl_hkdf(&ikm, b"hsl-frame")
    }
}

/// Wynik handshake (do `session_info`).
#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub crypto_mode: String,
    pub hss_profile: Option<String>,
    pub psk: bool,
    pub hsl: bool,
    pub qkd_hybrid: bool,
    pub epoch: Option<u64>,
    pub node_local: String,
    pub node_remote: String,
    pub remote_version: String,
    /// Serwer uwierzytelniony podpisem (1.3); `None` = sesja 1.2 bez tożsamości.
    pub server: Option<PeerIdentity>,
}

/// Kim jest serwer po fazie auth 1.3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerIdentity {
    pub node_id: String,
    /// `k1:xxxx-…` — do pokazania człowiekowi.
    pub fingerprint: String,
    /// self | profil | znany | tofu
    pub source: String,
}

/// Sesja RPC przez tunel HSS/ECDH + HSL.
pub struct Client {
    sock: TcpStream,
    key: [u8; 32],
    hsl: Option<HslLink>,
    /// Obie strony ogłosiły `kafs-stream`: wolno wysyłać ramki KAFS.
    kafs: bool,
    pub info: SessionInfo,
}

/// Ramka odpowiedzi: JSON RPC albo ciało KAFS.
enum Frame {
    Rpc(Value),
    Kafs(Vec<u8>),
}

/// Ciało KAFS po `decode_kafs_body`.
#[derive(Debug, Clone, PartialEq)]
struct KafsMsg {
    kind: u8,
    xfer_id: String,
    data: Vec<u8>,
}

/// `kafs_wire_id`: id do 16 B UTF-8 bez NUL idzie wprost, dłuższe jako
/// pierwsze 16 znaków hex SHA-256 (serwer indeksuje obie postacie).
pub fn kafs_wire_id(atom_id: &str) -> String {
    let s = atom_id.trim();
    if s.len() <= KAFS_XFER_ID_BYTES && !s.contains('\0') {
        return s.to_string();
    }
    hex(&sha256(&[s.as_bytes()]))[..KAFS_XFER_ID_BYTES].to_string()
}

fn pack_xfer_id(id: &str) -> [u8; KAFS_XFER_ID_BYTES] {
    let mut out = [0u8; KAFS_XFER_ID_BYTES];
    let wid = kafs_wire_id(id);
    let b = wid.as_bytes();
    let n = b.len().min(KAFS_XFER_ID_BYTES);
    out[..n].copy_from_slice(&b[..n]);
    out
}

/// `encode_kafs_data`.
fn kafs_data(id: &str, seq: u32, total: u64, chunk: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(33 + chunk.len());
    b.push(KAFS_DATA);
    b.extend_from_slice(&pack_xfer_id(id));
    b.extend(seq.to_be_bytes());
    b.extend(total.to_be_bytes());
    b.extend((chunk.len() as u32).to_be_bytes());
    b.extend_from_slice(chunk);
    b
}

/// `decode_kafs_body`.
fn decode_kafs(b: &[u8]) -> Result<KafsMsg> {
    if b.len() < 33 {
        return err("KAFS: za krótka ramka");
    }
    let id = &b[1..17];
    let id = &id[..id.iter().position(|&x| x == 0).unwrap_or(16)];
    let clen = u32::from_be_bytes(b[29..33].try_into().unwrap()) as usize;
    let data = b.get(33..33 + clen).ok_or_else(|| Error("KAFS: niepełny chunk".into()))?;
    Ok(KafsMsg { kind: b[0], xfer_id: String::from_utf8_lossy(id).into_owned(), data: data.to_vec() })
}

/// Base64 (RFC 4648) dla `data_b64` z `MEDIA GET` bez strumienia.
fn b64decode(s: &str) -> Result<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let clean: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=').collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        let mut acc = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            acc |= val(*c).ok_or_else(|| Error("data_b64: zły znak".into()))? << (18 - 6 * i);
        }
        let bytes = acc.to_be_bytes();
        out.extend_from_slice(&bytes[1..chunk.len()]);
    }
    Ok(out)
}

fn caps_crypto(hss: Option<hss::Profile>) -> Vec<&'static str> {
    let mut c = vec!["ecdh"];
    if hss.is_some() {
        c.push("hss");
    }
    if let Some(force) = env_nonempty("CYNOBER_FORCE_CRYPTO") {
        match force.to_lowercase().as_str() {
            "ecdh" => return vec!["ecdh"],
            // wymuszony HSS tylko z obsługiwanym profilem; inaczej brak wspólnego trybu
            "hss" => return if hss.is_some() { vec!["hss"] } else { vec![] },
            _ => {}
        }
    }
    c
}

/// `select_crypto_mode` od strony klienta (bez trybu simple).
fn select_mode(local: &[&str], remote: &Value) -> Result<&'static str> {
    let remote: Vec<String> = remote
        .get("crypto")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let min = env_nonempty("CYNOBER_MIN_CRYPTO").unwrap_or_default().to_lowercase();
    let order: &[&'static str] = if min == "hss" { &["hss"] } else { &["hss", "ecdh"] };
    for m in order {
        if local.contains(m) && remote.iter().any(|r| r == m) {
            return Ok(m);
        }
    }
    err(format!(
        "Brak wspólnego trybu krypto: lokalny={local:?} zdalny={remote:?} (simple nieobsługiwany; HSS natywnie: KARM_HSS_PROFILE=proto|standard|production)"
    ))
}

fn validate_remote(local_ts: f64, remote: &Value) -> Result<()> {
    let ts = remote.get("ts").and_then(Value::as_f64).unwrap_or(0.0);
    if ts <= 0.0 {
        return err("Anty-replay: brak znacznika czasu w caps zdalnych");
    }
    if (local_ts - ts).abs() > REPLAY_WINDOW_SEC {
        return err(format!("Anty-replay: różnica zegarów {:.0}s > {REPLAY_WINDOW_SEC:.0}s", (local_ts - ts).abs()));
    }
    if remote.get("session_id").and_then(Value::as_str).unwrap_or("").is_empty() {
        return err("Anty-replay: brak session_id w caps zdalnych");
    }
    Ok(())
}

fn send_hsl(s: &mut TcpStream, key: &[u8; 32], v: &Value, aad: &[u8]) -> Result<()> {
    let enc = seal(key, &to_sorted_json(v), aad)?;
    let mut f = HSL_MAGIC.to_vec();
    f.extend(enc);
    send_frame(s, &f)
}

/// `allow_plain`: jawny JSON od starego peera (sesja 1.2 bez podpisu). W 1.3
/// ramka HSL musi być w kopercie — jawna to ktoś wpięty w uwierzytelniony tunel.
fn recv_hsl<R: Read>(s: &mut R, key: &[u8; 32], aad: &[u8], allow_plain: bool) -> Result<Value> {
    let raw = recv_frame_max(s, HANDSHAKE_FRAME_MAX)?;
    let plain = match raw.strip_prefix(HSL_MAGIC) {
        Some(enc) => open(key, enc, aad)?,
        None if allow_plain => raw,
        None => return err("HSL: jawna ramka w sesji 1.3 — odrzucona"),
    };
    serde_json::from_slice(&plain).map_err(|e| Error(format!("HSL JSON: {e}")))
}

impl Client {
    /// Połączenie + handshake + HSL. `timeout` dotyczy odczytów i zapisów.
    /// Serwer musi się podpisać (1.3); nieznany serwer bez pinu = odmowa,
    /// chyba że `CYNOBER_TOFU=accept`. Interaktywnie: [`Client::connect_with`].
    pub fn connect(host: &str, port: u16, timeout: Duration) -> Result<Client> {
        Self::connect_with(host, port, timeout, &identity::Trust::default())
    }

    /// Jak [`Client::connect`], z zasadami zaufania do serwera (pin, pytanie TOFU).
    pub fn connect_with(host: &str, port: u16, timeout: Duration, trust: &identity::Trust<'_>) -> Result<Client> {
        let addr = (host, port)
            .to_socket_addrs()
            .map_err(|e| Error(format!("{host}:{port}: {e}")))?
            .next()
            .ok_or_else(|| Error(format!("{host}:{port}: brak adresu")))?;
        Self::connect_resolved(host, port, addr, timeout, trust)
    }

    /// Jak [`Client::connect_with`], gdy nazwę rozwiązał już wołający (np. PID 1
    /// bez resolvera libc). Pin i komunikaty używają `host:port`, nie `addr`.
    pub fn connect_resolved(
        host: &str,
        port: u16,
        addr: std::net::SocketAddr,
        timeout: Duration,
        trust: &identity::Trust<'_>,
    ) -> Result<Client> {
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(10))
            .map_err(|e| Error(format!("Nie można połączyć z {host}:{port}: {e}")))?;
        s.set_read_timeout(Some(timeout))?;
        s.set_write_timeout(Some(timeout))?;
        s.set_nodelay(true)?;
        let address = format!("{host}:{port}");

        // Plik obok master.key wypełnia puste KARM_PSK / KARM_HSS_PROFILE / CYNOBER_SERVER_PK.
        // Brak pliku i puste środowisko zostawiają ECDH (`proto` nie jest HSS).
        let env_psk = std::env::var("KARM_PSK").ok();
        let env_hss = std::env::var("KARM_HSS_PROFILE").ok();
        let env_pk = std::env::var("CYNOBER_SERVER_PK").ok();
        let file = load_client_secrets(&data_home())?;
        let psk = pick(env_psk.as_deref(), file.psk.as_deref())
            .unwrap_or("")
            .to_string();
        let hss_profile = hss::profile_from_name(
            pick(env_hss.as_deref(), file.hss_profile.as_deref()).unwrap_or(""),
        );
        let trust = identity::Trust {
            expected: trust
                .expected
                .clone()
                .or_else(|| pick(env_pk.as_deref(), file.server_pk.as_deref()).map(str::to_string)),
            prompt: trust.prompt,
        };
        let crypto = caps_crypto(hss_profile);
        let local_ts = now_f64();
        let session_id = hex(&random::<8>()?);
        // Transkrypt 1.3: ramki fazy 0–1 z nagłówkiem długości, w kolejności protokołu.
        let mut log: Vec<u8> = Vec::new();

        // Faza 0: serwer mówi pierwszy — klient zna jego wersję, zanim wyśle swoje caps.
        let raw = recv_frame_max(&mut s, HANDSHAKE_FRAME_MAX)?;
        log_frame(&mut log, &raw);
        let mut remote_caps: Value = serde_json::from_slice(&raw).map_err(|e| Error(format!("JSON: {e}")))?;
        if let Some(e) = remote_caps.get("error") {
            return err(format!("Serwer: {e}"));
        }
        let remote_ver = remote_caps.get("version").and_then(Value::as_str).unwrap_or("").to_string();
        if !SUPPORTED_VERSIONS.contains(&remote_ver.as_str()) {
            return err(format!("Niezgodna wersja protokołu: {remote_ver:?}"));
        }
        let authed = remote_ver == PROTO_VERSION;
        if !authed {
            if identity::KnownNodes::load()?.by_address(&address).is_some() {
                return err(format!(
                    "Serwer {address} był już uwierzytelniony, a teraz mówi {remote_ver} bez podpisu — możliwy downgrade. Połączenie odrzucone."
                ));
            }
            if !allow_unauth() {
                return err(format!(
                    "Serwer {remote_ver} nie uwierzytelnia węzła (wymagane {PROTO_VERSION}). CYNOBER_ALLOW_UNAUTH=1 tylko w labie."
                ));
            }
        }
        let mut local_caps = json!({
            "version": if authed { PROTO_VERSION } else { remote_ver.as_str() },
            "crypto": crypto,
            "hsl": HSL_VERSION,
            "ts": local_ts,
            "session_id": session_id,
            "features": FEATURES,
        });
        if authed {
            local_caps["auth"] = json!(identity::SUPPORTED_ALGS);
        } else {
            local_caps["node_id"] = Value::from(node_id());
        }
        send_logged(&mut s, &mut log, &to_sorted_json(&local_caps))?;
        validate_remote(local_ts, &remote_caps)?;

        // Faza 1: klucz KEM
        let mode = select_mode(&crypto, &remote_caps)?;
        let kem_key = match mode {
            "hss" => {
                let p = hss_profile.expect("hss ogłoszony tylko z profilem");
                let (init, pk) = hss::Initiator::new(p).map_err(Error)?;
                let msg = json!({"mode": "hss", "pubkey": hex(&pk), "hss_profile": p.name});
                send_logged(&mut s, &mut log, &to_sorted_json(&msg))?;
                let resp = recv_logged(&mut s, &mut log)?;
                if let Some(e) = resp.get("error") {
                    return err(format!("Serwer: {e}"));
                }
                let ack = unhex(resp.get("ack").and_then(Value::as_str).unwrap_or(""))?;
                init.finalize(&ack).map_err(Error)?
            }
            _ => {
                let secret = x25519_dalek::StaticSecret::from(random::<32>()?);
                let public = x25519_dalek::PublicKey::from(&secret);
                let msg = json!({"mode": "ecdh", "pubkey": hex(public.as_bytes())});
                send_logged(&mut s, &mut log, &to_sorted_json(&msg))?;
                let resp = recv_logged(&mut s, &mut log)?;
                if let Some(e) = resp.get("error") {
                    return err(format!("Serwer: {e}"));
                }
                let pb: [u8; 32] = unhex(resp.get("pubkey").and_then(Value::as_str).unwrap_or(""))?
                    .try_into()
                    .map_err(|_| Error("ECDH: zły klucz publiczny serwera".into()))?;
                let shared = secret.diffie_hellman(&x25519_dalek::PublicKey::from(pb));
                ecdh_key(shared.as_bytes())
            }
        };

        // Faza auth (1.3): serwer podpisuje się pierwszy, klient sprawdza i odpowiada.
        let (key, local_id, remote_id, peer) = if authed {
            let th = identity::transcript_hash(&log);
            let (prk, k_auth) = identity::derive_keys(&kem_key, &th, psk.as_bytes());
            let own = identity::load_or_create_identity()?;
            let raw = recv_frame_max(&mut s, HANDSHAKE_FRAME_MAX)?;
            let enc = raw
                .strip_prefix(identity::AUTH_MAGIC)
                .ok_or_else(|| Error("Auth: oczekiwano ramki uwierzytelnienia".into()))?;
            let a_s = open(&k_auth, enc, &identity::auth_aad("server")).map_err(|_| {
                Error("Auth: nie da się odszyfrować ramki — PSK albo transkrypt niezgodny".into())
            })?;
            let remote_algs: Vec<String> = remote_caps
                .get("auth")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let algs: Vec<&str> = identity::SUPPORTED_ALGS
                .iter()
                .copied()
                .filter(|a| remote_algs.iter().any(|r| r == a))
                .collect();
            if algs.is_empty() {
                return err(format!("Brak wspólnego algorytmu podpisu (serwer: {remote_algs:?})"));
            }
            let peer_pk = identity::check_auth(&a_s, "server", &th, &algs)?;
            let mut known = identity::KnownNodes::load()?;
            let source = identity::check_server(&peer_pk, &address, &own, &trust, &mut known)?;
            let a_c = identity::build_auth(&own, "client", &th);
            let mut f = identity::AUTH_MAGIC.to_vec();
            f.extend(seal(&k_auth, &a_c, &identity::auth_aad("client"))?);
            send_frame(&mut s, &f)?;
            let peer = PeerIdentity {
                node_id: identity::node_id_of(&peer_pk),
                fingerprint: identity::fingerprint(&peer_pk),
                source: source.to_string(),
            };
            (identity::session_key(&prk, &th, &a_s, &a_c), own.node_id(), peer.node_id.clone(), Some(peer))
        } else {
            let mut k = kem_key;
            if !psk.is_empty() {
                k = sha256(&[&k, psk.as_bytes()]);
            }
            let remote_id = remote_caps.get("node_id").and_then(Value::as_str).unwrap_or("unknown").to_string();
            let local_id = local_caps["node_id"].as_str().unwrap_or("").to_string();
            (k, local_id, remote_id, None)
        };
        // HSL bierze node_id z caps — w 1.3 to node_id z kluczy, uwierzytelnione.
        local_caps["node_id"] = Value::from(local_id.clone());
        remote_caps["node_id"] = Value::from(remote_id.clone());

        // Faza 2: HSL (1.2+ po obu stronach i flaga hsl)
        let hsl = if HSL_PROTO_VERSIONS.contains(&remote_ver.as_str())
            && remote_caps.get("hsl").is_some_and(|h| !h.is_null() && h != false)
        {
            Some(Self::hsl_link(&mut s, &key, &local_caps, &remote_caps, &local_id, &remote_id, authed)?)
        } else {
            None
        };

        let info = SessionInfo {
            crypto_mode: mode.to_string(),
            hss_profile: (mode == "hss").then(|| hss_profile.unwrap().name.to_string()),
            psk: !psk.is_empty(),
            hsl: hsl.is_some(),
            qkd_hybrid: hsl.as_ref().is_some_and(|h| h.qkd_hybrid),
            epoch: hsl.as_ref().map(|h| h.epoch),
            node_local: local_id,
            node_remote: remote_id,
            remote_version: remote_ver,
            server: peer,
        };
        let kafs = remote_caps
            .get("features")
            .and_then(Value::as_array)
            .is_some_and(|f| f.iter().any(|x| x.as_str() == Some(FEATURE_KAFS)));
        Ok(Client { sock: s, key, hsl, kafs, info })
    }

    fn hsl_link(
        s: &mut TcpStream,
        key: &[u8; 32],
        local_caps: &Value,
        remote_caps: &Value,
        local_id: &str,
        remote_id: &str,
        authed: bool,
    ) -> Result<HslLink> {
        let phi2 = load_phi2();
        let qkd = load_qkd_seed()?;
        let epoch = current_epoch();
        let mut parts: Vec<String> = [
            local_caps.get("session_id"),
            remote_caps.get("session_id"),
            local_caps.get("node_id"),
            remote_caps.get("node_id"),
        ]
        .iter()
        .map(|v| v.and_then(Value::as_str).unwrap_or("").to_string())
        .collect();
        parts.sort();
        let nonce = sha256(&[parts.join("|").as_bytes()]);
        let commit_local = sha256(&[b"hsl-commit-v1", &phi2, &nonce]);
        let fp_local = qkd.as_ref().map(|q| hex(&sha256(&[b"qkd-fp-v1", q]))[..16].to_string());

        let mut msg = json!({
            "type": "hsl_link",
            "version": HSL_VERSION,
            "epoch": epoch,
            "node_id": local_id,
            "commit": hex(&commit_local),
        });
        if let Some(fp) = &fp_local {
            msg["qkd_fp"] = Value::from(fp.clone());
        }
        send_hsl(s, key, &msg, AAD_LINK)?;
        let remote = recv_hsl(s, key, AAD_LINK, !authed)?;
        if remote.get("type").and_then(Value::as_str) != Some("hsl_link") {
            return err("HSL: oczekiwano hsl_link, otrzymano inny typ ramki");
        }
        if remote.get("version").and_then(Value::as_str) != Some(HSL_VERSION) {
            return err(format!("HSL: niezgodna wersja {:?}", remote.get("version")));
        }
        let remote_epoch = remote.get("epoch").and_then(Value::as_i64).unwrap_or(-1);
        if remote_epoch != epoch as i64 {
            return err(format!("HSL: rozjazd epok {epoch} vs {remote_epoch} — brak rezonansu sesji"));
        }
        if remote.get("node_id").and_then(Value::as_str) != Some(remote_id) {
            return err("HSL: node_id w linku nie zgadza się z caps");
        }
        let commit_remote: [u8; 32] = unhex(remote.get("commit").and_then(Value::as_str).unwrap_or(""))?
            .try_into()
            .map_err(|_| Error("HSL: niepoprawny commit zdalny".into()))?;
        let fp_remote = remote.get("qkd_fp").and_then(Value::as_str);
        match (&fp_local, fp_remote) {
            (None, None) => {}
            (Some(a), Some(b)) if a == b => {}
            (Some(_), Some(_)) => return err("HSL: rozjazd seeda QKD — fingerprint nie zgadza się"),
            _ => return err("HSL: rozjazd trybu QKD — jedna strona ma KARM_QKD_SEED, druga nie"),
        }

        let s_target = prism_target(key, &commit_local, &commit_remote, epoch, qkd.as_deref());
        send_hsl(s, key, &json!({"type": "hsl_cap", "cap": capability_token(&s_target, "establish")}), AAD_CAP)?;
        let cap = recv_hsl(s, key, AAD_CAP, !authed)?;
        if cap.get("type").and_then(Value::as_str) != Some("hsl_cap") {
            return err("HSL: oczekiwano hsl_cap");
        }
        let expected = capability_token(&s_target, "establish");
        let got = cap.get("cap").and_then(Value::as_str).unwrap_or("");
        // porównanie w stałym czasie
        let same = expected.len() == got.len()
            && expected.bytes().zip(got.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0;
        if !same {
            return err("HSL: brak rezonansu — zdalny link_cap nieprawidłowy");
        }
        Ok(HslLink {
            epoch,
            s_target,
            local_id: local_id.to_string(),
            remote_id: remote_id.to_string(),
            qkd_hybrid: qkd.is_some(),
            shared: key.to_vec(),
            commit_local,
            commit_remote,
            qkd,
        })
    }

    /// Szyfrowanie w stronę serwera (klucz ramki HSL albo klucz sesji).
    fn seal_request(&mut self, clear: &[u8]) -> Result<Vec<u8>> {
        match self.hsl.as_mut() {
            Some(h) => {
                h.ensure_epoch();
                let aad = h.aad_request();
                seal(&h.frame_key(&aad), clear, &aad)
            }
            None => seal(&self.key, clear, b""),
        }
    }

    /// Następna ramka od serwera: RPC (zlib JSON) albo KAFS (`0x02 ‖ ciało`).
    fn recv_any(&mut self) -> Result<Frame> {
        let resp = recv_frame(&mut self.sock)?;
        if resp.is_empty() {
            return err("Pusta odpowiedź — serwer zamknął tunel");
        }
        let raw = match self.hsl.as_mut() {
            Some(h) => {
                h.ensure_epoch();
                let aad = h.aad_response();
                open(&h.frame_key(&aad), &resp, &aad)?
            }
            None => open(&self.key, &resp, b"")?,
        };
        let payload = match raw.first() {
            Some(&FRAME_KAFS) => return Ok(Frame::Kafs(raw[1..].to_vec())),
            Some(&FRAME_RPC) => &raw[1..],
            _ => &raw[..],
        };
        let mut out = Vec::new();
        flate2::read::ZlibDecoder::new(payload)
            .read_to_end(&mut out)
            .map_err(|e| Error(format!("Uszkodzona odpowiedź RPC: {e}")))?;
        serde_json::from_slice(&out)
            .map(Frame::Rpc)
            .map_err(|e| Error(format!("Uszkodzona odpowiedź RPC: {e}")))
    }

    /// Jedno zapytanie KarminQL. Zwraca JSON odpowiedzi (`{"results": [...]}`
    /// albo `{"error": ...}`).
    pub fn query(&mut self, text: &str) -> Result<Value> {
        let mut req = json!({"query": text});
        if let Some(h) = self.hsl.as_mut() {
            h.ensure_epoch();
            req["cap"] = Value::from(capability_token(&h.s_target, CAP_RPC_QUERY));
            req["epoch"] = Value::from(h.epoch);
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
        z.write_all(&serde_json::to_vec(&req).expect("JSON"))?;
        let clear = z.finish()?;
        let enc = self.seal_request(&clear)?;
        send_frame(&mut self.sock, &enc)?;
        match self.recv_any()? {
            Frame::Rpc(v) => Ok(v),
            Frame::Kafs(_) => err("Oczekiwano ramki RPC, otrzymano KAFS"),
        }
    }

    /// `query_line`: ostatni wiersz `results` (pusty obiekt, gdy brak).
    pub fn query_line(&mut self, text: &str) -> Result<Value> {
        let v = self.query(text)?;
        if let Some(e) = v.get("error") {
            return err(format!("Serwer: {e}"));
        }
        Ok(v.get("results")
            .and_then(Value::as_array)
            .and_then(|r| r.last().cloned())
            .unwrap_or_else(|| json!({})))
    }

    /// Czy sesja wynegocjowała `kafs-stream` (media przez ramki KAFS).
    pub fn kafs_enabled(&self) -> bool {
        self.kafs
    }

    fn send_kafs(&mut self, body: &[u8]) -> Result<()> {
        if !self.kafs {
            return err("KAFS niedostępne na tej sesji");
        }
        let mut clear = Vec::with_capacity(1 + body.len());
        clear.push(FRAME_KAFS);
        clear.extend_from_slice(body);
        let enc = self.seal_request(&clear)?;
        send_frame(&mut self.sock, &enc)
    }

    /// `put_media`: `MEDIA PUT START`, ramki DATA po `KAFS_CHUNK_MAX`,
    /// `MEDIA PUT END`. `bubble` = (bąbel, nazwa powiązania) po stronie bazy.
    pub fn put_media(&mut self, atom_id: &str, data: &[u8], mime: &str, bubble: Option<(&str, &str)>) -> Result<Value> {
        if !self.kafs {
            return err("put_media wymaga negocjacji kafs-stream po obu stronach");
        }
        let id = atom_id.trim();
        if id.is_empty() {
            return err("put_media: atom_id nie może być puste");
        }
        let mut q = format!("MEDIA PUT START \"{id}\" MIME \"{mime}\" SIZE {}", data.len());
        if let Some((b, name)) = bubble {
            q.push_str(&format!(" BĄBEL \"{b}\" JAKO \"{name}\""));
        }
        let start = self.query_line(&q)?;
        if start.get("status").and_then(Value::as_str) != Some("ok") {
            return err(text_field(&start, "message").unwrap_or_else(|| "MEDIA PUT START nieudany".into()));
        }
        let chunks: Vec<&[u8]> = if data.is_empty() { vec![&[][..]] } else { data.chunks(KAFS_CHUNK_MAX).collect() };
        for (seq, chunk) in chunks.into_iter().enumerate() {
            self.send_kafs(&kafs_data(id, seq as u32, data.len() as u64, chunk))?;
        }
        let end = self.query_line(&format!("MEDIA PUT END \"{id}\""))?;
        if end.get("status").and_then(Value::as_str) != Some("ok") {
            return err(text_field(&end, "message").unwrap_or_else(|| "MEDIA PUT END nieudany".into()));
        }
        Ok(end)
    }

    /// `get_media`: (dane, mime, wiersz odpowiedzi). Strumień KAFS albo
    /// `data_b64`, gdy serwer nie strumieniuje.
    pub fn get_media(&mut self, atom_id: &str) -> Result<(Vec<u8>, String, Value)> {
        let row = self.query_line(&format!("MEDIA GET \"{}\"", atom_id.trim()))?;
        if row.get("status").and_then(Value::as_str) != Some("ok") {
            return err(text_field(&row, "message").unwrap_or_else(|| "MEDIA GET nieudany".into()));
        }
        let mime = text_field(&row, "mime").unwrap_or_else(|| "application/octet-stream".into());
        if row.get("stream").and_then(Value::as_bool).unwrap_or(false) && self.kafs {
            let id = text_field(&row, "id").unwrap_or_else(|| atom_id.trim().to_string());
            let expect = kafs_wire_id(&id);
            let mut data = Vec::new();
            loop {
                let body = match self.recv_any()? {
                    Frame::Kafs(b) => b,
                    Frame::Rpc(v) => return err(format!("RPC w trakcie KAFS: {v}")),
                };
                let m = decode_kafs(&body)?;
                if !expect.is_empty() && !m.xfer_id.is_empty() && m.xfer_id != expect {
                    return err(format!("KAFS: obca ramka „{}”, oczekiwano „{expect}”", m.xfer_id));
                }
                match m.kind {
                    KAFS_ERR => return err(String::from_utf8_lossy(&m.data).into_owned()),
                    KAFS_END => break,
                    KAFS_DATA => data.extend_from_slice(&m.data),
                    _ => {}
                }
            }
            return Ok((data, mime, row));
        }
        match text_field(&row, "data_b64") {
            Some(b) if !b.is_empty() => Ok((b64decode(&b)?, mime, row)),
            _ => err("MEDIA GET: brak streamu KAFS i data_b64"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorted_json_matches_python_sort_keys() {
        let v = json!({"version": "x", "crypto": ["ecdh"], "a": {"z": 1, "b": true}});
        assert_eq!(
            String::from_utf8(to_sorted_json(&v)).unwrap(),
            r#"{"a": {"b": true, "z": 1}, "crypto": ["ecdh"], "version": "x"}"#
        );
    }

    #[test]
    fn hsl_kdf_vectors_from_python() {
        // karmazyn_hsl.prism_target(b"\xab"*32, link_commit(b"\x01"*32, b"n"),
        //   link_commit(b"\x02"*32, b"n"), 1) — wartość sprawdzona w teście krzyżowym;
        // tu tylko symetria i zależność od epoki
        let ca = sha256(&[b"hsl-commit-v1", &[1u8; 32], b"n"]);
        let cb = sha256(&[b"hsl-commit-v1", &[2u8; 32], b"n"]);
        let k = [0xabu8; 32];
        assert_eq!(prism_target(&k, &ca, &cb, 1, None), prism_target(&k, &cb, &ca, 1, None));
        assert_ne!(prism_target(&k, &ca, &cb, 1, None), prism_target(&k, &ca, &cb, 2, None));
        assert_ne!(prism_target(&k, &ca, &cb, 1, None), prism_target(&k, &ca, &cb, 1, Some(&[9u8; 32])));
    }

    #[test]
    fn seal_open_roundtrip_and_aad() {
        let k = [7u8; 32];
        let c = seal(&k, b"dane", b"aad").unwrap();
        assert_eq!(open(&k, &c, b"aad").unwrap(), b"dane");
        assert!(open(&k, &c, b"inne").is_err());
    }

    fn sample_client_json() -> Value {
        json!({
            "active": "lokalny",
            "profiles": {
                "lokalny": {"psk": "  sekret-sieci  ", "hss_profile": " Standard "},
                "inny": {"psk": "nie-ten", "hss_profile": "production"}
            },
            "server": {"psk": "serwer", "hss_profile": "production"}
        })
    }

    #[test]
    fn client_json_active_profile_supplies_psk_and_hss() {
        let s = client_secrets_from_value(&sample_client_json());
        assert_eq!(s.psk.as_deref(), Some("sekret-sieci"));
        assert_eq!(s.hss_profile.as_deref(), Some("standard"));
        assert_eq!(pick(None, s.psk.as_deref()), Some("sekret-sieci"));
        let prof = hss::profile_from_name(pick(None, s.hss_profile.as_deref()).unwrap_or(""));
        assert_eq!(prof.unwrap().name, "standard");
    }

    #[test]
    fn kafs_body_wire_id_and_base64_match_python() {
        // encode_kafs_data("plik", 2, 10, b"abc") z cynober_media_rpc.py
        let b = kafs_data("plik", 2, 10, b"abc");
        assert_eq!(b[0], KAFS_DATA);
        assert_eq!(&b[1..17], b"plik\0\0\0\0\0\0\0\0\0\0\0\0");
        assert_eq!(&b[17..21], &2u32.to_be_bytes());
        assert_eq!(&b[21..29], &10u64.to_be_bytes());
        assert_eq!(&b[29..33], &3u32.to_be_bytes());
        let m = decode_kafs(&b).unwrap();
        assert_eq!((m.kind, m.xfer_id.as_str(), m.data.as_slice()), (KAFS_DATA, "plik", &b"abc"[..]));
        assert!(decode_kafs(&b[..20]).is_err());
        // długie id: 16 znaków hex SHA-256
        let long = "studio:snap:snap_2026_11_02";
        assert_eq!(kafs_wire_id(long), hex(&sha256(&[long.as_bytes()]))[..16].to_string());
        assert_eq!(kafs_wire_id("krótkie"), "krótkie");
        assert_eq!(b64decode("emHFvMOzxYLEhyBnxJnFm2zEhQ==").unwrap(), "zażółć gęślą".as_bytes());
        assert_eq!(b64decode("").unwrap(), b"");
    }

    #[test]
    fn env_wins_and_proto_is_hss() {
        let s = client_secrets_from_value(&json!({
            "active": "lokalny",
            "profiles": {"lokalny": {"psk": "z-pliku", "hss_profile": "proto"}}
        }));
        assert_eq!(pick(Some("z-env"), s.psk.as_deref()), Some("z-env"));
        assert_eq!(pick(Some("   "), s.psk.as_deref()), Some("z-pliku"));
        assert_eq!(hss::profile_from_name("proto").unwrap().name, "proto");
        assert!(hss::profile_from_name("").is_none());
        assert_eq!(hss::profile_from_name("production").unwrap().name, "production");
    }

    #[test]
    fn missing_profile_does_not_borrow_server_or_another_profile() {
        let foreign = client_secrets_from_value(&json!({
            "active": "biuro",
            "profiles": {"dom": {"psk": "cudzy", "hss_profile": "standard"}},
            "server": {"psk": "serwer", "hss_profile": "production"}
        }));
        assert_eq!(foreign, ClientSecrets::default());
        let no_hss = client_secrets_from_value(&json!({
            "profiles": {"lokalny": {"psk": ""}}
        }));
        assert!(no_hss.psk.is_none());
        assert!(no_hss.hss_profile.is_none());
        assert!(hss::profile_from_name(pick(None, no_hss.hss_profile.as_deref()).unwrap_or("")).is_none());
    }

    #[test]
    fn secrets_file_beside_master_key_and_absent_file_is_ecdh() {
        let dir = std::env::temp_dir().join(format!("cynober_secrets_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let missing = load_client_secrets(&dir).unwrap();
        assert_eq!(missing, ClientSecrets::default());
        assert_eq!(pick(None, missing.psk.as_deref()).unwrap_or(""), "");
        assert!(hss::profile_from_name(pick(None, missing.hss_profile.as_deref()).unwrap_or("")).is_none());

        std::fs::write(dir.join("master.key"), [1u8; 32]).unwrap();
        std::fs::write(
            dir.join("client.json"),
            br#"{"active":"lokalny","profiles":{"lokalny":{"psk":"z-dysku"}}}"#,
        )
        .unwrap();
        let s = load_client_secrets(&dir).unwrap();
        assert_eq!(s.psk.as_deref(), Some("z-dysku"));
        assert!(s.hss_profile.is_none());

        std::fs::write(dir.join("client.json"), b"{not json").unwrap();
        assert_eq!(
            load_client_secrets(&dir).unwrap(),
            ClientSecrets::default()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn handshake_frames_are_bounded_and_hsl_plain_only_without_auth() {
        // nieuwierzytelniony peer zapowiada 64 MiB: odmowa przed alokacją
        let big = ((HANDSHAKE_FRAME_MAX + 1) as u32).to_be_bytes().to_vec();
        assert!(recv_frame_max(&mut std::io::Cursor::new(big), HANDSHAKE_FRAME_MAX).is_err());

        let key = [4u8; 32];
        let mut plain = Vec::new();
        send_frame(&mut plain, br#"{"type":"hsl_link"}"#).unwrap();
        let mut sealed = Vec::new();
        let enc = seal(&key, br#"{"type":"hsl_link"}"#, AAD_LINK).unwrap();
        send_frame(&mut sealed, &[HSL_MAGIC, enc.as_slice()].concat()).unwrap();
        let rd = |b: &Vec<u8>, allow| recv_hsl(&mut std::io::Cursor::new(b.clone()), &key, AAD_LINK, allow);
        assert!(rd(&plain, false).unwrap_err().0.contains("jawna ramka"));
        assert_eq!(rd(&plain, true).unwrap()["type"], "hsl_link");
        assert_eq!(rd(&sealed, false).unwrap()["type"], "hsl_link");
    }

    /// Płyta: jawny client.json zapieczętowany kluczem głównym; PSK nie leży
    /// już jawnie, odczyt idzie z koperty, zły klucz to błąd (nie cichy brak PSK).
    #[test]
    fn client_config_sealed_with_master_key() {
        let dir = std::env::temp_dir().join(format!("cynober_sealed_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = [9u8; 32];
        assert!(!seal_client_config_with(&dir, Some(&m)).unwrap());
        std::fs::write(
            dir.join("client.json"),
            br#"{"active":"lokalny","profiles":{"lokalny":{"psk":"tajny-psk"}}}"#,
        )
        .unwrap();
        assert!(seal_client_config_with(&dir, Some(&m)).unwrap());
        assert!(!dir.join("client.json").exists());
        let blob = std::fs::read(dir.join(CLIENT_SEALED)).unwrap();
        assert!(!blob.windows(9).any(|w| w == b"tajny-psk"));
        let s = load_client_secrets_with(&dir, Some(&m)).unwrap();
        assert_eq!(s.psk.as_deref(), Some("tajny-psk"));
        assert!(load_client_secrets_with(&dir, Some(&[8u8; 32])).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
