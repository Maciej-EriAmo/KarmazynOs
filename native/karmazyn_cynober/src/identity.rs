//! Tożsamość węzła i pinning — Cynober-Secure-1.3 (`DBase/docs/CYNOBER_IDENTITY.md`).
//!
//! Bajt w bajt z `DBase/karmazyn_identity.py`: ziarno Ed25519 w
//! `{data_home}/node_key.kafx` (koperta KAFX, świat `_tozsamosc_wezla`, klucz
//! z `master.key`), przypięte węzły w `{data_home}/znane_wezly.json`.
//! Klient natywny i Python na tej samej maszynie mają jedną tożsamość.

use crate::{data_home, env_nonempty, hex, hmac_sha256, random, sha256, unhex, Error, Result};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use serde_json::{json, Map, Value};
use sha2::Sha256;
use std::path::{Path, PathBuf};

pub const ALG_ED25519: &str = "ed25519";
pub const SUPPORTED_ALGS: [&str; 1] = [ALG_ED25519];
const NODE_ID_LABEL: &[u8] = b"cynober-node-id-v1";
const FP_LABEL: &[u8] = b"cynober-fp-v1";
const IDENTITY_WORLD: &str = "_tozsamosc_wezla";

const KAFX_MAGIC: &[u8] = b"KAFX";
const KAFX_VERSION: u8 = 1;
const KAFX_KDF_HKDF: u8 = 1;
const KAFX_SALT: &[u8] = b"karmazyn-kafx-v1";

pub fn node_id_of(pk: &[u8; 32]) -> String {
    hex(&sha256(&[NODE_ID_LABEL, pk]))[..32].to_string()
}

/// `k1:xxxx-xxxx-xxxx-xxxx-xxxx` — odcisk dla człowieka.
pub fn fingerprint(pk: &[u8; 32]) -> String {
    let d = hex(&sha256(&[FP_LABEL, pk]));
    let groups: Vec<&str> = (0..5).map(|i| &d[i * 4..i * 4 + 4]).collect();
    format!("k1:{}", groups.join("-"))
}

/// Odcisk z klucza zapisanego jako hex (rejestr znanych węzłów).
pub fn fingerprint_hex(pk_hex: &str) -> Option<String> {
    let b = unhex(pk_hex).ok()?;
    Some(fingerprint(&<[u8; 32]>::try_from(b.as_slice()).ok()?))
}

pub fn verify(pk: &[u8; 32], msg: &[u8], sig: &[u8]) -> bool {
    let Ok(sig) = <[u8; 64]>::try_from(sig) else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_bytes(pk) else {
        return false;
    };
    vk.verify(msg, &Signature::from_bytes(&sig)).is_ok()
}

/// Klucz tożsamości tego węzła.
pub struct NodeIdentity {
    key: SigningKey,
}

impl NodeIdentity {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        NodeIdentity { key: SigningKey::from_bytes(&seed) }
    }

    pub fn pk(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    pub fn node_id(&self) -> String {
        node_id_of(&self.pk())
    }

    pub fn fingerprint(&self) -> String {
        fingerprint(&self.pk())
    }

    pub fn sign(&self, msg: &[u8]) -> [u8; 64] {
        self.key.sign(msg).to_bytes()
    }
}

impl std::fmt::Debug for NodeIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NodeIdentity({}, node_id={})", self.fingerprint(), self.node_id())
    }
}

// ── master.key i KAFX (`karmazyn_cipher.py`) ─────────────────────────────

/// `_parse_key_material`: 64 hex → bajty; 32 znaki ASCII → surowo; inaczej SHA-256.
fn parse_key_material(raw: &str) -> [u8; 32] {
    let s = raw.trim();
    if s.len() == 64 {
        if let Ok(b) = unhex(s) {
            if let Ok(k) = <[u8; 32]>::try_from(b.as_slice()) {
                return k;
            }
        }
    }
    if s.len() == 32 && s.is_ascii() {
        let mut k = [0u8; 32];
        k.copy_from_slice(s.as_bytes());
        return k;
    }
    sha256(&[s.as_bytes()])
}

fn master_key_path() -> PathBuf {
    env_nonempty("CYNOBER_MASTER_KEY_FILE")
        .or_else(|| env_nonempty("KARMAZYN_MASTER_KEY_FILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| data_home().join("master.key"))
}

/// `resolve_master_key(create=True)`.
fn master_key() -> Result<[u8; 32]> {
    if let Some(env) = env_nonempty("CYNOBER_MASTER_KEY").or_else(|| env_nonempty("KARMAZYN_MASTER_KEY")) {
        return Ok(parse_key_material(&env));
    }
    let path = master_key_path();
    if let Ok(data) = std::fs::read(&path) {
        if data.len() >= 32 {
            let mut k = [0u8; 32];
            k.copy_from_slice(&data[..32]);
            return Ok(k);
        }
        return Ok(sha256(&[&data]));
    }
    let key: [u8; 32] = random()?;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&path, key)?;
    restrict(&path);
    Ok(key)
}

#[cfg(unix)]
fn restrict(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict(_path: &Path) {}

fn world_key(master: &[u8; 32], world: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    let info = [b"world:".as_slice(), world.as_bytes()].concat();
    Hkdf::<Sha256>::new(Some(KAFX_SALT), master)
        .expand(&info, &mut out)
        .expect("32 B");
    out
}

/// `wrap_kafx`: KAFX ‖ ver ‖ kdf ‖ flags(2) ‖ len(świat)(2) ‖ świat ‖ nonce ‖ AES-GCM.
fn wrap_kafx(plain: &[u8], world: &str, master: &[u8; 32]) -> Result<Vec<u8>> {
    let w = world.as_bytes();
    let mut hdr = KAFX_MAGIC.to_vec();
    hdr.extend_from_slice(&[KAFX_VERSION, KAFX_KDF_HKDF]);
    let aad = [hdr.as_slice(), w].concat();
    hdr.extend_from_slice(&0u16.to_be_bytes());
    hdr.extend_from_slice(&(w.len() as u16).to_be_bytes());
    hdr.extend_from_slice(w);
    let nonce: [u8; 12] = random()?;
    let ct = Aes256Gcm::new((&world_key(master, world)).into())
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: plain, aad: &aad })
        .map_err(|_| Error("KAFX: szyfrowanie".into()))?;
    hdr.extend_from_slice(&nonce);
    hdr.extend(ct);
    Ok(hdr)
}

fn unwrap_kafx(blob: &[u8], world: &str, master: &[u8; 32]) -> Result<Vec<u8>> {
    let bad = || Error("KAFX: zły klucz, zły świat albo uszkodzony plik".into());
    if blob.len() < 10 + 12 || &blob[..4] != KAFX_MAGIC || blob[4] != KAFX_VERSION || blob[5] != KAFX_KDF_HKDF {
        return Err(bad());
    }
    let wlen = u16::from_be_bytes([blob[8], blob[9]]) as usize;
    let off = 10 + wlen;
    if blob.len() < off + 12 + 16 || &blob[10..off] != world.as_bytes() {
        return Err(bad());
    }
    let aad = [&blob[..6], &blob[10..off]].concat();
    Aes256Gcm::new((&world_key(master, world)).into())
        .decrypt(Nonce::from_slice(&blob[off..off + 12]), Payload { msg: &blob[off + 12..], aad: &aad })
        .map_err(|_| bad())
}

pub fn node_key_path() -> PathBuf {
    data_home().join("node_key.kafx")
}

/// Tożsamość tego węzła; pierwsze wywołanie tworzy klucz i go pieczętuje.
/// Nieczytelny plik to błąd — nowy klucz zmieniłby tożsamość po cichu.
pub fn load_or_create_identity() -> Result<NodeIdentity> {
    let path = node_key_path();
    let master = master_key()?;
    match std::fs::read(&path) {
        Ok(blob) => {
            let seed = unwrap_kafx(&blob, IDENTITY_WORLD, &master).map_err(|e| {
                Error(format!(
                    "Nie da się otworzyć {} ({e}). Sprawdź master.key; usunięcie pliku tworzy NOWĄ tożsamość węzła.",
                    path.display()
                ))
            })?;
            let seed: [u8; 32] = seed
                .as_slice()
                .try_into()
                .map_err(|_| Error(format!("{}: uszkodzone ziarno klucza", path.display())))?;
            Ok(NodeIdentity::from_seed(seed))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let seed: [u8; 32] = random()?;
            if let Some(d) = path.parent() {
                std::fs::create_dir_all(d)?;
            }
            let tmp = path.with_extension("kafx.tmp");
            std::fs::write(&tmp, wrap_kafx(&seed, IDENTITY_WORLD, &master)?)?;
            restrict(&tmp);
            std::fs::rename(&tmp, &path)?;
            Ok(NodeIdentity::from_seed(seed))
        }
        Err(e) => Err(e.into()),
    }
}

// ── znane_węzły (pinning) ────────────────────────────────────────────────

pub fn known_nodes_path() -> PathBuf {
    data_home().join("znane_wezly.json")
}

/// Czas UTC `YYYY-MM-DDTHH:MM:SS` (bez strefy, jak zapis Pythona).
fn now_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // civil_from_days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", rem / 3600, rem / 60 % 60, rem % 60)
}

/// Wpis z rejestru: node_id i to, co o nim wiemy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownNode {
    pub node_id: String,
    pub pk: String,
    pub source: String,
    pub addresses: Vec<String>,
    pub first_seen: String,
}

pub struct KnownNodes {
    path: PathBuf,
    nodes: Map<String, Value>,
}

impl KnownNodes {
    /// Uszkodzony rejestr = błąd (pusty otworzyłby TOFU dla atakującego).
    pub fn open(path: PathBuf) -> Result<Self> {
        let nodes = match std::fs::read(&path) {
            Ok(raw) => match serde_json::from_slice::<Value>(&raw) {
                Ok(Value::Object(m)) => m.into_iter().filter(|(_, v)| v.is_object()).collect(),
                Ok(_) | Err(_) => {
                    return Err(Error(format!("Uszkodzony rejestr znanych węzłów {}", path.display())))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
            Err(e) => return Err(e.into()),
        };
        Ok(KnownNodes { path, nodes })
    }

    pub fn load() -> Result<Self> {
        Self::open(known_nodes_path())
    }

    fn entry(&self, nid: &str, v: &Value) -> KnownNode {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        KnownNode {
            node_id: nid.to_string(),
            pk: s("pk"),
            source: s("źródło"),
            addresses: v
                .get("adresy")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default(),
            first_seen: s("pierwszy_kontakt"),
        }
    }

    pub fn all(&self) -> Vec<KnownNode> {
        self.nodes.iter().map(|(k, v)| self.entry(k, v)).collect()
    }

    pub fn by_node_id(&self, nid: &str) -> Option<KnownNode> {
        self.nodes.get(nid).map(|v| self.entry(nid, v))
    }

    pub fn by_address(&self, address: &str) -> Option<KnownNode> {
        self.all().into_iter().find(|n| n.addresses.iter().any(|a| a == address))
    }

    fn save(&self) -> Result<()> {
        if let Some(d) = self.path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let body = serde_json::to_vec_pretty(&Value::Object(self.nodes.clone()))
            .map_err(|e| Error(format!("JSON: {e}")))?;
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn remember(&mut self, pk: &[u8; 32], address: &str, source: &str) -> Result<String> {
        let nid = node_id_of(pk);
        let pk_hex = hex(pk);
        if let Some(e) = self.nodes.get(&nid) {
            if e.get("pk").and_then(Value::as_str) != Some(pk_hex.as_str()) {
                return Err(Error(format!("node_id {nid} ma już inny klucz")));
            }
        } else {
            self.nodes.insert(
                nid.clone(),
                json!({"pk": pk_hex, "alg": ALG_ED25519, "adresy": [], "źródło": source,
                       "pierwszy_kontakt": now_stamp()}),
            );
        }
        if !address.is_empty() {
            // adres należy do jednego węzła — przenieś go
            for (k, v) in self.nodes.iter_mut() {
                if *k != nid {
                    if let Some(a) = v.get_mut("adresy").and_then(Value::as_array_mut) {
                        a.retain(|x| x.as_str() != Some(address));
                    }
                }
            }
        }
        let e = self.nodes.get_mut(&nid).expect("wpis");
        if !address.is_empty() {
            let a = e
                .as_object_mut()
                .expect("obiekt")
                .entry("adresy")
                .or_insert_with(|| json!([]));
            if let Some(list) = a.as_array_mut() {
                if !list.iter().any(|x| x.as_str() == Some(address)) {
                    list.push(Value::from(address));
                }
            }
        }
        e["ostatni_kontakt"] = Value::from(now_stamp());
        self.save()?;
        Ok(nid)
    }

    /// Usuń po node_id albo adresie `host:port`.
    pub fn forget(&mut self, target: &str) -> Result<bool> {
        let nid = if self.nodes.contains_key(target) {
            Some(target.to_string())
        } else {
            self.by_address(target).map(|n| n.node_id)
        };
        let Some(nid) = nid else {
            return Ok(false);
        };
        self.nodes.remove(&nid);
        self.save()?;
        Ok(true)
    }
}

// ── decyzje zaufania ─────────────────────────────────────────────────────

/// Pytanie TOFU: (adres, odcisk, node_id) → ufać?
pub type TrustPrompt<'a> = &'a dyn Fn(&str, &str, &str) -> bool;

/// Jak klient ma ufać serwerowi.
#[derive(Default)]
pub struct Trust<'a> {
    /// pk hex (64) albo node_id (32) — z profilu / peers; bez tego `CYNOBER_SERVER_PK`.
    pub expected: Option<String>,
    /// TOFU interaktywne; `None` = odmowa (chyba że `CYNOBER_TOFU=accept`).
    pub prompt: Option<TrustPrompt<'a>>,
}

fn flag(name: &str) -> bool {
    matches!(
        env_nonempty(name).map(|v| v.to_lowercase()).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `check_server` z Pythona. Zwraca źródło zaufania: self | profil | znany | tofu.
pub fn check_server(
    pk: &[u8; 32],
    address: &str,
    own: &NodeIdentity,
    trust: &Trust<'_>,
    known: &mut KnownNodes,
) -> Result<&'static str> {
    let is_self = ct_eq(pk, &own.pk());
    let nid = node_id_of(pk);
    let fp = fingerprint(pk);

    // Jawny pin wygrywa także z regułą „to ja”.
    let expected = trust
        .expected
        .clone()
        .or_else(|| env_nonempty("CYNOBER_SERVER_PK"))
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());
    if let Some(exp) = expected {
        if !(ct_eq(exp.as_bytes(), hex(pk).as_bytes()) || ct_eq(exp.as_bytes(), nid.as_bytes())) {
            return Err(Error(format!(
                "Klucz serwera {address} niezgodny z profilem / peers.json. Odebrany: {fp}. Połączenie odrzucone."
            )));
        }
        if is_self {
            return Ok("self");
        }
        known.remember(pk, address, "profil")?;
        return Ok("profil");
    }
    if is_self {
        return Ok("self");
    }

    let pinned = if address.is_empty() { None } else { known.by_address(address) };
    if let Some(p) = &pinned {
        if p.node_id != nid {
            let old = unhex(&p.pk)
                .ok()
                .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
                .map(|b| fingerprint(&b))
                .unwrap_or_else(|| "?".into());
            return Err(Error(format!(
                "Klucz serwera {address} się zmienił.\n     Znany:    {old}  ({}, {})\n     Odebrany: {fp}\n     \
                 Możliwy atak albo reinstalacja serwera. Połączenie odrzucone.\n     \
                 Jeśli zmiana jest zamierzona: db zapomnij {address}",
                p.source, p.first_seen
            )));
        }
    }
    if pinned.is_some() || known.by_node_id(&nid).is_some() {
        known.remember(pk, address, "tofu")?;
        return Ok("znany");
    }

    if flag("CYNOBER_REQUIRE_PIN") {
        return Err(Error(format!(
            "Nieznany serwer {address} ({fp}) i CYNOBER_REQUIRE_PIN=1. Dodaj server_pk do profilu."
        )));
    }
    let accepted = match trust.prompt {
        Some(ask) => ask(address, &fp, &nid),
        None => env_nonempty("CYNOBER_TOFU").map(|v| v.to_lowercase()).as_deref() == Some("accept"),
    };
    if !accepted {
        return Err(Error(format!(
            "Nieznany serwer {address} ({fp}). Nie zaufano. Interaktywnie potwierdź odcisk albo ustaw server_pk w profilu (CYNOBER_TOFU=accept tylko świadomie)."
        )));
    }
    known.remember(pk, address, "tofu")?;
    Ok("tofu")
}

// ── klucze 1.3 (§5.2) ────────────────────────────────────────────────────

const TH_LABEL: &[u8] = b"cynober-1.3-th\0";
pub(crate) const AUTH_MAGIC: &[u8] = b"AUT1";
const AUTH_SIG_LABEL: &[u8] = b"cynober-auth-v1\0";

pub(crate) fn transcript_hash(log: &[u8]) -> [u8; 32] {
    sha256(&[TH_LABEL, log])
}

fn psk_salt(psk: &[u8]) -> [u8; 32] {
    if psk.is_empty() {
        [0u8; 32]
    } else {
        sha256(&[b"cynober-psk-v1\0", psk])
    }
}

fn expand32(prk: &[u8; 32], info: &[&[u8]]) -> [u8; 32] {
    let mut m = info.concat();
    m.push(1);
    hmac_sha256(prk, &m)
}

/// (prk, k_auth).
pub(crate) fn derive_keys(shared: &[u8], th: &[u8; 32], psk: &[u8]) -> ([u8; 32], [u8; 32]) {
    let prk = hmac_sha256(&psk_salt(psk), shared);
    let k_auth = expand32(&prk, &[b"cynober-1.3 auth\0", th]);
    (prk, k_auth)
}

pub(crate) fn session_key(prk: &[u8; 32], th: &[u8; 32], a_s: &[u8], a_c: &[u8]) -> [u8; 32] {
    let th_final = sha256(&[
        th,
        &(a_s.len() as u32).to_be_bytes(),
        a_s,
        &(a_c.len() as u32).to_be_bytes(),
        a_c,
    ]);
    expand32(prk, &[b"cynober-1.3 session\0", &th_final])
}

pub(crate) fn auth_aad(role: &str) -> Vec<u8> {
    [b"cynober-auth-v1|".as_slice(), role.as_bytes()].concat()
}

fn sig_msg(role: &str, th: &[u8; 32]) -> Vec<u8> {
    [AUTH_SIG_LABEL, role.as_bytes(), b"\0", th].concat()
}

/// Jawna treść ramki auth (przed AEAD).
pub(crate) fn build_auth(own: &NodeIdentity, role: &str, th: &[u8; 32]) -> Vec<u8> {
    let pk = own.pk();
    let v = json!({
        "type": "auth",
        "role": role,
        "alg": ALG_ED25519,
        "pk": hex(&pk),
        "node_id": node_id_of(&pk),
        "sig": hex(&own.sign(&sig_msg(role, th))),
    });
    crate::to_sorted_json(&v)
}

/// Sprawdza ramkę auth drugiej strony; zwraca jej klucz publiczny.
pub(crate) fn check_auth(plain: &[u8], role: &str, th: &[u8; 32], algs: &[&str]) -> Result<[u8; 32]> {
    let m: Value = serde_json::from_slice(plain).map_err(|e| Error(format!("Auth: uszkodzona ramka ({e})")))?;
    let s = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("");
    if s("type") != "auth" || s("role") != role {
        return Err(Error(format!("Auth: oczekiwano ramki roli {role:?}")));
    }
    if !algs.contains(&s("alg")) {
        return Err(Error(format!("Auth: algorytm {:?} spoza wspólnych {algs:?}", s("alg"))));
    }
    let pk: [u8; 32] = unhex(s("pk"))?
        .as_slice()
        .try_into()
        .map_err(|_| Error("Auth: zły klucz publiczny".into()))?;
    if s("node_id") != node_id_of(&pk) {
        return Err(Error("Auth: node_id nie jest skrótem klucza publicznego".into()));
    }
    if !verify(&pk, &sig_msg(role, th), &unhex(s("sig"))?) {
        return Err(Error("Auth: zły podpis transkryptu (MITM albo podmieniona ramka)".into()));
    }
    Ok(pk)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ident(name: &str) -> NodeIdentity {
        NodeIdentity::from_seed(sha256(&[name.as_bytes()]))
    }

    /// Te same wektory co `VECTORS` w `DBase/tests/test_identity_13.py`.
    #[test]
    fn vectors_match_python() {
        let shared: Vec<u8> = (0u8..32).collect();
        let th = transcript_hash(&[&3u32.to_be_bytes()[..], b"abc"].concat());
        assert_eq!(hex(&th), "0eaca238704d5dfb4f9a23007bff41e57c0a83c22dbe1a7593cb4ce9a9565920");
        let (prk, k_auth) = derive_keys(&shared, &th, b"");
        assert_eq!(hex(&prk), "46bd320605c5a6b6163ab70bc6345b92a5f908e79fe58979c23ebb47d1a5e307");
        assert_eq!(hex(&k_auth), "45a7d65fe1c9ab0f817b265c503fe35469078242ce1995525d0fa4049b2644c2");
        let (_, k_auth_psk) = derive_keys(&shared, &th, b"psk");
        assert_eq!(hex(&k_auth_psk), "3df1308fbc29721a06841939071caf52979824acb244efa4d8e4083ae2b14e1d");
        assert_eq!(
            hex(&session_key(&prk, &th, b"S", b"C")),
            "fc24faf7b572b44a8f8b25ba36a2c87c7bf66a2fcc1b603f0d6505ea5b67ff7c"
        );
        let srv = ident("serwer");
        assert_eq!(hex(&srv.pk()), "c7c02283361c90c49414e60050516427736b9e30211cfc9ba951b82a5ecf0771");
        assert_eq!(srv.node_id(), "3b3f3e42fd65b4c605f56c4468164775");
        assert_eq!(srv.fingerprint(), "k1:e035-5551-26ab-c146-e8d2");
    }

    #[test]
    fn auth_frame_checks() {
        let th = sha256(&[b"th"]);
        let srv = ident("serwer");
        let plain = build_auth(&srv, "server", &th);
        assert_eq!(check_auth(&plain, "server", &th, &["ed25519"]).unwrap(), srv.pk());
        assert!(check_auth(&plain, "server", &sha256(&[b"inny"]), &["ed25519"]).is_err());
        assert!(check_auth(&plain, "client", &th, &["ed25519"]).is_err()); // odbicie
        assert!(check_auth(&plain, "server", &th, &["ed25519+mldsa65"]).is_err());
        let mut v: Value = serde_json::from_slice(&plain).unwrap();
        v["node_id"] = Value::from(ident("mallory").node_id());
        assert!(check_auth(&serde_json::to_vec(&v).unwrap(), "server", &th, &["ed25519"]).is_err());
    }

    #[test]
    fn kafx_roundtrip_and_wrong_master() {
        let m = [3u8; 32];
        let blob = wrap_kafx(b"ziarno", IDENTITY_WORLD, &m).unwrap();
        assert_eq!(unwrap_kafx(&blob, IDENTITY_WORLD, &m).unwrap(), b"ziarno");
        assert!(unwrap_kafx(&blob, IDENTITY_WORLD, &[4u8; 32]).is_err());
        assert!(unwrap_kafx(&blob, "inny", &m).is_err());
    }

    /// Koperta z `karmazyn_cipher.wrap_kafx(b"ziarno", "_tozsamosc_wezla", master=b"\x03"*32)`.
    #[test]
    fn kafx_from_python_opens() {
        let blob = unhex(PY_KAFX).unwrap();
        assert_eq!(unwrap_kafx(&blob, IDENTITY_WORLD, &[3u8; 32]).unwrap(), b"ziarno");
    }

    const PY_KAFX: &str = "4b4146580101000000105f746f7a73616d6f73635f77657a6c6199c1545a060a3561923e493161c1b2572b9d4ad427f3af5c3f96c57792152ba24eb6";

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cyn13_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("znane_wezly.json")
    }

    #[test]
    fn pinning_rules() {
        let me = ident("klient");
        let srv = ident("serwer");
        let evil = ident("mallory");
        let mut k = KnownNodes::open(tmp("pin")).unwrap();
        let none = Trust::default();
        // to ja
        assert_eq!(check_server(&me.pk(), "a:1", &me, &none, &mut k).unwrap(), "self");
        // nieinteraktywne TOFU — odmowa
        assert!(check_server(&srv.pk(), "a:1", &me, &none, &mut k).is_err());
        // prompt = tak → przypięty
        let yes = |_: &str, _: &str, _: &str| true;
        let ask = Trust { expected: None, prompt: Some(&yes) };
        assert_eq!(check_server(&srv.pk(), "a:1", &me, &ask, &mut k).unwrap(), "tofu");
        assert_eq!(check_server(&srv.pk(), "a:1", &me, &none, &mut k).unwrap(), "znany");
        // podmiana klucza pod tym samym adresem
        let e = check_server(&evil.pk(), "a:1", &me, &ask, &mut k).unwrap_err();
        assert!(e.0.contains("się zmienił"), "{e}");
        assert_eq!(k.by_address("a:1").unwrap().node_id, srv.node_id());
        // jawny pin wygrywa nawet z „to ja”
        let pin = Trust { expected: Some(srv.node_id()), prompt: None };
        assert!(check_server(&me.pk(), "b:2", &me, &pin, &mut k).is_err());
        assert_eq!(check_server(&srv.pk(), "b:2", &me, &pin, &mut k).unwrap(), "profil");
        // zapis zgodny z Pythonem i zapominanie
        let reread = KnownNodes::open(k.path.clone()).unwrap();
        assert_eq!(reread.by_node_id(&srv.node_id()).unwrap().pk, hex(&srv.pk()));
        assert!(k.forget("a:1").unwrap());
        assert!(!k.forget("a:1").unwrap());
    }

    #[test]
    fn broken_registry_is_an_error() {
        let p = tmp("broken");
        std::fs::write(&p, b"{nie json").unwrap();
        assert!(KnownNodes::open(p).is_err());
    }

    #[test]
    fn stamp_shape() {
        let s = now_stamp();
        assert_eq!(s.len(), 19);
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[10..11], "T");
    }
}
