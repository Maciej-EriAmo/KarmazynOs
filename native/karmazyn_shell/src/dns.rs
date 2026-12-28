//! Rozwiązywanie nazw w PID 1 (RFC 1035, tylko rekordy A po UDP).
//!
//! Płyta nie ma `/etc/resolv.conf` ani `/etc/hosts`: to konwencje nośnika.
//! Skąd brać serwery mówi świat, w tej kolejności:
//!
//! 1. atom `resolver` w bąblu-korzeniu `net` (`net dns serwer <adres[:port]>,…`),
//! 2. `KARMAZYN_DNS=<adres[:port]>,…` z linii jądra,
//! 3. pole `dns=` dzierżawy DHCP (atom `dhcp` w tym samym korzeniu).
//!
//! Pamięć podręczna to atomy `s="dns"`, `e=<nazwa>` w bąblu `dns`, dziecku
//! `net`, które **nie** jest korzeniem. Reach ich więc nie trzyma: wpis żyje
//! tylko T (odczyt grzeje, nieużywany stygnie i znika w vacuum) i nie idzie
//! do świata na dysku. TTL z odpowiedzi dodatkowo ogranicza ważność.
//!
//! Odpowiedź DNS nie jest uwierzytelniona. Nazwa nie daje zaufania: tunel do
//! Karmin_DB przypina klucz węzła pod nazwą, więc podmieniony adres kończy
//! się odrzuconym podpisem, nie cichym połączeniem.
//!
//! Na hoście (nie PID 1), bez skonfigurowanego serwera, zostaje resolver
//! systemu.

use karmazyn_substrate::{AtomId, BubbleId, Store, T_INIT};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

const NET_LABEL: &str = crate::dhcp::LABEL;
const CACHE_LABEL: &str = "dns";
const RESOLVER_ATOM: &str = "resolver";
const PORT: u16 = 53;
/// Czekanie na jeden serwer w jednej rundzie.
const TIMEOUT: Duration = Duration::from_secs(2);
const ROUNDS: usize = 2;
/// Górna granica ważności wpisu niezależnie od TTL serwera.
const TTL_MAX: u32 = 86_400;
const T_A: u16 = 1;
const T_CNAME: u16 = 5;
const C_IN: u16 = 1;

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub addrs: Vec<Ipv4Addr>,
    pub ttl: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    /// Serwer odpowiedział: takiej nazwy nie ma (NXDOMAIN) — nie pytamy dalej.
    NoName,
    /// Nazwa jest, ale bez adresu IPv4.
    NoAddr,
    /// Odpowiedź do odrzucenia (zła, obca, błąd serwera) — następny serwer.
    Bad(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fail::NoName => write!(f, "nie ma takiej nazwy"),
            Fail::NoAddr => write!(f, "nazwa bez adresu IPv4"),
            Fail::Bad(e) => write!(f, "{e}"),
        }
    }
}

// ── nazwy ───────────────────────────────────────────────────────────────

/// Nazwa w postaci kanonicznej (małe litery, bez kropki na końcu) albo błąd.
pub fn normalize(name: &str) -> Result<String, String> {
    let n = name.trim().trim_end_matches('.').to_ascii_lowercase();
    if n.is_empty() || n.len() > 253 {
        return Err(format!("{name:?}: zła długość nazwy"));
    }
    for label in n.split('.') {
        let ok_chars = label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if label.is_empty() || label.len() > 63 || !ok_chars {
            return Err(format!("{name:?}: zła nazwa"));
        }
    }
    Ok(n)
}

// ── pakiety ─────────────────────────────────────────────────────────────

/// Zapytanie: nagłówek z `id`, RD=1, jedno pytanie A/IN o `name` (kanoniczną).
pub fn query_packet(id: u16, name: &str) -> Vec<u8> {
    let mut p = Vec::with_capacity(18 + name.len());
    p.extend_from_slice(&id.to_be_bytes());
    p.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        p.push(label.len() as u8);
        p.extend_from_slice(label.as_bytes());
    }
    p.push(0);
    p.extend_from_slice(&T_A.to_be_bytes());
    p.extend_from_slice(&C_IN.to_be_bytes());
    p
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?]))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*b.get(at)?, *b.get(at + 1)?, *b.get(at + 2)?, *b.get(at + 3)?]))
}

/// Nazwa od `at` (z kompresją). Zwraca nazwę małymi literami i pozycję za
/// nazwą w miejscu, gdzie się zaczęła. Wskaźniki tylko wstecz, ograniczona
/// liczba skoków i długość — pętla w pakiecie jest błędem, nie zawieszeniem.
fn read_name(b: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut name = String::new();
    let mut end = None;
    let mut jumps = 0;
    loop {
        let len = *b.get(at)? as usize;
        match len & 0xC0 {
            0x00 => {
                if len == 0 {
                    return Some((name, end.unwrap_or(at + 1)));
                }
                let label = b.get(at + 1..at + 1 + len)?;
                if !name.is_empty() {
                    name.push('.');
                }
                for &c in label {
                    name.push(c.to_ascii_lowercase() as char);
                }
                if name.len() > 255 {
                    return None;
                }
                at += 1 + len;
            }
            0xC0 => {
                let ptr = (be16(b, at)? & 0x3FFF) as usize;
                if ptr >= at || jumps >= 32 {
                    return None;
                }
                jumps += 1;
                end.get_or_insert(at + 2);
                at = ptr;
            }
            _ => return None,
        }
    }
}

/// Odpowiedź na zapytanie `id` o `name`. Sprawdza nagłówek i echo pytania,
/// idzie łańcuchem CNAME od `name` i zbiera rekordy A z jego nazw.
pub fn parse_reply(b: &[u8], id: u16, name: &str) -> Result<Answer, Fail> {
    let bad = |e: &str| Fail::Bad(e.to_string());
    if b.len() < 12 {
        return Err(bad("odpowiedź za krótka"));
    }
    if be16(b, 0) != Some(id) {
        return Err(bad("obcy identyfikator"));
    }
    let flags = be16(b, 2).unwrap_or(0);
    if flags & 0x8000 == 0 {
        return Err(bad("to nie odpowiedź"));
    }
    if flags & 0x0200 != 0 {
        return Err(bad("odpowiedź ucięta (TC)"));
    }
    match flags & 0x000F {
        0 => {}
        3 => return Err(Fail::NoName),
        rc => return Err(Fail::Bad(format!("serwer: rcode {rc}"))),
    }
    let qd = be16(b, 4).unwrap_or(0);
    let an = be16(b, 6).unwrap_or(0);
    if qd != 1 {
        return Err(bad("pytań w odpowiedzi ≠ 1"));
    }
    let (qname, mut at) = read_name(b, 12).ok_or_else(|| bad("zła nazwa w pytaniu"))?;
    if qname != name || be16(b, at) != Some(T_A) || be16(b, at + 2) != Some(C_IN) {
        return Err(bad("odpowiedź na inne pytanie"));
    }
    at += 4;

    let mut records = Vec::new();
    for _ in 0..an {
        let (owner, p) = read_name(b, at).ok_or_else(|| bad("zła nazwa rekordu"))?;
        let ty = be16(b, p).ok_or_else(|| bad("ucięty rekord"))?;
        let class = be16(b, p + 2).ok_or_else(|| bad("ucięty rekord"))?;
        let ttl = be32(b, p + 4).ok_or_else(|| bad("ucięty rekord"))?;
        let rdlen = be16(b, p + 8).ok_or_else(|| bad("ucięty rekord"))? as usize;
        let rd = p + 10;
        if b.len() < rd + rdlen {
            return Err(bad("ucięte dane rekordu"));
        }
        records.push((owner, ty, class, ttl, rd, rdlen));
        at = rd + rdlen;
    }

    // łańcuch CNAME od pytanej nazwy (kolejność rekordów dowolna)
    let mut chain = vec![name.to_string()];
    let mut ttl = TTL_MAX;
    let mut grew = true;
    while grew && chain.len() <= 8 {
        grew = false;
        for (owner, ty, class, t, rd, _) in &records {
            if *ty == T_CNAME && *class == C_IN && chain.contains(owner) {
                let (target, _) = read_name(b, *rd).ok_or_else(|| bad("zły CNAME"))?;
                if !chain.contains(&target) {
                    chain.push(target);
                    ttl = ttl.min(*t);
                    grew = true;
                }
            }
        }
    }
    let mut addrs = Vec::new();
    for (owner, ty, class, t, rd, rdlen) in &records {
        if *ty == T_A && *class == C_IN && *rdlen == 4 && chain.contains(owner) {
            let ip = Ipv4Addr::new(b[*rd], b[rd + 1], b[rd + 2], b[rd + 3]);
            if !addrs.contains(&ip) {
                addrs.push(ip);
            }
            ttl = ttl.min(*t);
        }
    }
    if addrs.is_empty() {
        return Err(Fail::NoAddr);
    }
    Ok(Answer { addrs, ttl: ttl.min(TTL_MAX) })
}

// ── serwery ─────────────────────────────────────────────────────────────

/// `adres[:port]` rozdzielone przecinkami lub spacjami.
pub fn parse_servers(s: &str) -> Result<Vec<SocketAddrV4>, String> {
    let mut out = Vec::new();
    for part in s.split([',', ' ']).map(str::trim).filter(|p| !p.is_empty()) {
        let addr = match part.parse::<SocketAddrV4>() {
            Ok(a) => a,
            Err(_) => SocketAddrV4::new(
                part.parse::<Ipv4Addr>().map_err(|_| format!("{part:?}: oczekiwano adresu IPv4[:port]"))?,
                PORT,
            ),
        };
        out.push(addr);
    }
    Ok(out)
}

fn list(v: &[SocketAddrV4]) -> String {
    v.iter()
        .map(|a| if a.port() == PORT { a.ip().to_string() } else { a.to_string() })
        .collect::<Vec<_>>()
        .join(",")
}

fn find_bubble(store: &Store, label: &str, parent: Option<BubbleId>) -> Option<BubbleId> {
    store
        .bubble_ids()
        .into_iter()
        .filter(|b| store.bubble_label(*b).as_deref() == Some(label))
        .filter(|b| parent.is_none() || store.bubble_parent(*b) == Some(parent))
        .max()
}

fn net_bubble(store: &Store) -> BubbleId {
    find_bubble(store, NET_LABEL, None).unwrap_or_else(|| {
        let b = store.bubble_new(NET_LABEL, None);
        store.set_root(b);
        b
    })
}

fn bound(store: &Store, bid: BubbleId, name: &str) -> Option<AtomId> {
    store
        .bubble_bindings(bid)?
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, a)| a)
        .filter(|a| store.has_atom(*a))
}

fn resolver_payload(store: &Store) -> Option<String> {
    let net = find_bubble(store, NET_LABEL, None)?;
    let aid = bound(store, net, RESOLVER_ATOM)?;
    String::from_utf8(store.atom_payload(aid)?).ok()
}

fn lease_dns(store: &Store) -> Option<String> {
    let lease = crate::dhcp::recorded(store)?;
    lease
        .lines()
        .find_map(|l| l.strip_prefix("dns="))
        .map(str::to_string)
        .filter(|s| !s.is_empty() && s != "-")
}

/// Serwery i skąd są. Pusta lista = brak źródła.
pub fn servers(store: &Store) -> (Vec<SocketAddrV4>, &'static str) {
    if let Some(p) = resolver_payload(store) {
        let s = p.lines().find_map(|l| l.strip_prefix("serwery=")).unwrap_or("");
        if let Ok(v) = parse_servers(s) {
            if !v.is_empty() {
                return (v, "net dns serwer");
            }
        }
    }
    if let Ok(env) = std::env::var("KARMAZYN_DNS") {
        if let Ok(v) = parse_servers(&env) {
            if !v.is_empty() {
                return (v, "KARMAZYN_DNS");
            }
        }
    }
    if let Some(s) = lease_dns(store) {
        if let Ok(v) = parse_servers(&s) {
            if !v.is_empty() {
                return (v, "dzierżawa DHCP");
            }
        }
    }
    (Vec::new(), "brak")
}

/// `net dns serwer …`: atom `resolver` w korzeniu `net`; `None` usuwa.
/// Zmiana serwerów czyści pamięć podręczną.
pub fn set_servers(store: &Store, v: Option<&[SocketAddrV4]>) {
    let net = net_bubble(store);
    match v {
        None => {
            store.unbind(net, RESOLVER_ATOM);
        }
        Some(v) => {
            let payload = Some(format!("serwery={}\n", list(v)).into_bytes());
            match bound(store, net, RESOLVER_ATOM) {
                Some(aid) => {
                    store.atom_set_guest(aid, 0, payload);
                }
                None => {
                    let aid = store.atom_new(RESOLVER_ATOM, NET_LABEL, T_INIT);
                    store.atom_set_guest(aid, 0, payload);
                    let _ = store.bind(net, RESOLVER_ATOM, aid);
                }
            }
        }
    }
    flush(store);
}

// ── pamięć podręczna (T bez reach) ──────────────────────────────────────

fn cache_bubble(store: &Store) -> BubbleId {
    let net = net_bubble(store);
    find_bubble(store, CACHE_LABEL, Some(net)).unwrap_or_else(|| store.bubble_new(CACHE_LABEL, Some(net)))
}

fn find_cache_bubble(store: &Store) -> Option<BubbleId> {
    let net = find_bubble(store, NET_LABEL, None)?;
    find_bubble(store, CACHE_LABEL, Some(net))
}

/// Odczyt bez skutków ubocznych: nie tworzy bąbli `net` ani `dns`.
fn cache_get(store: &Store, name: &str, now: u64) -> Option<Answer> {
    let bid = find_cache_bubble(store)?;
    // lookup grzeje wpis (odczyt) — używana nazwa nie stygnie
    let aid = bound(store, bid, name).and_then(|_| store.lookup(bid, name))?;
    let text = String::from_utf8(store.atom_payload(aid)?).ok()?;
    let mut addrs = Vec::new();
    let mut until = 0u64;
    for l in text.lines() {
        if let Some(a) = l.strip_prefix("adresy=") {
            addrs = a.split(',').filter_map(|x| x.parse().ok()).collect();
        } else if let Some(u) = l.strip_prefix("ważne_do=") {
            until = u.parse().unwrap_or(0);
        }
    }
    (until > now && !addrs.is_empty()).then(|| Answer { addrs, ttl: (until - now) as u32 })
}

fn cache_put(store: &Store, name: &str, a: &Answer, now: u64) {
    if a.ttl == 0 {
        return;
    }
    let bid = cache_bubble(store);
    let addrs = a.addrs.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    let payload = format!("adresy={addrs}\nważne_do={}\n", now + a.ttl as u64);
    let aid = store.atom_new(CACHE_LABEL, name, T_INIT);
    store.atom_set_guest(aid, 0, Some(payload.into_bytes()));
    // stare wiązanie (jeśli było) zostaje zastąpione: tamten atom stygnie sam
    let _ = store.bind(bid, name, aid);
    // wiązania do zebranych już atomów nie mają sensu
    if let Some(bs) = store.bubble_bindings(bid) {
        for (n, x) in bs {
            if !store.has_atom(x) {
                store.unbind(bid, &n);
            }
        }
    }
}

fn flush(store: &Store) {
    let net = net_bubble(store);
    if let Some(bid) = find_bubble(store, CACHE_LABEL, Some(net)) {
        for (n, _) in store.bubble_bindings(bid).unwrap_or_default() {
            store.unbind(bid, &n);
        }
    }
}

/// Żywe wpisy pamięci: nazwa, adresy, sekundy do końca, stan T.
pub fn cached(store: &Store) -> Vec<String> {
    let now = crate::dhcp::now_secs();
    let net = match find_bubble(store, NET_LABEL, None) {
        Some(n) => n,
        None => return Vec::new(),
    };
    let Some(bid) = find_bubble(store, CACHE_LABEL, Some(net)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (n, aid) in store.bubble_bindings(bid).unwrap_or_default() {
        if !store.has_atom(aid) {
            continue;
        }
        let text = store.atom_payload(aid).and_then(|p| String::from_utf8(p).ok()).unwrap_or_default();
        let addrs = text.lines().find_map(|l| l.strip_prefix("adresy=")).unwrap_or("");
        let until: u64 = text
            .lines()
            .find_map(|l| l.strip_prefix("ważne_do="))
            .and_then(|u| u.parse().ok())
            .unwrap_or(0);
        let left = if until > now { format!("{} s", until - now) } else { "nieważny".into() };
        let state = store.get_atom_state(aid).unwrap_or_default();
        out.push(format!("{n} → {addrs} ({left}, {state})"));
    }
    out.sort();
    out
}

// ── wymiana ─────────────────────────────────────────────────────────────

fn new_id() -> u16 {
    let mut b = [0u8; 2];
    if getrandom::getrandom(&mut b).is_err() {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        return (t ^ (t >> 16)) as u16;
    }
    u16::from_ne_bytes(b)
}

/// Jedno pytanie do jednego serwera. Gniazdo `connect` przyjmuje tylko
/// datagramy od tego serwera; obce identyfikatory są pomijane.
pub fn ask(server: SocketAddrV4, name: &str, timeout: Duration) -> Result<Answer, Fail> {
    let io = |e: std::io::Error| Fail::Bad(format!("{server}: {e}"));
    let s = UdpSocket::bind("0.0.0.0:0").map_err(io)?;
    s.connect(server).map_err(io)?;
    let id = new_id();
    s.send(&query_packet(id, name)).map_err(io)?;
    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 1500];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Fail::Bad(format!("{server}: brak odpowiedzi")));
        }
        s.set_read_timeout(Some(left)).map_err(io)?;
        let n = match s.recv(&mut buf) {
            Ok(n) => n,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                return Err(Fail::Bad(format!("{server}: brak odpowiedzi")))
            }
            Err(e) => return Err(io(e)),
        };
        match parse_reply(&buf[..n], id, name) {
            Err(Fail::Bad(e)) if e == "obcy identyfikator" => continue,
            r => return r,
        }
    }
}

/// Wynik rozwiązania: adresy, TTL i skąd.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub addrs: Vec<Ipv4Addr>,
    pub ttl: u32,
    pub from: String,
}

fn system_fallback() -> bool {
    cfg!(not(target_os = "linux")) || std::process::id() != 1
}

/// Adresy IPv4 dla `host`: literał, `localhost`, pamięć, serwery świata.
pub fn resolve(store: &Store, host: &str) -> Result<Resolved, String> {
    let lit = |a: Ipv4Addr, from: &str| Resolved { addrs: vec![a], ttl: 0, from: from.into() };
    if let Ok(a) = host.trim().parse::<Ipv4Addr>() {
        return Ok(lit(a, "literału"));
    }
    let name = normalize(host)?;
    if name == "localhost" {
        return Ok(lit(Ipv4Addr::LOCALHOST, "localhost"));
    }
    let now = crate::dhcp::now_secs();
    if let Some(a) = cache_get(store, &name, now) {
        return Ok(Resolved { addrs: a.addrs, ttl: a.ttl, from: "pamięci".into() });
    }
    let (servers, _) = servers(store);
    if servers.is_empty() {
        if system_fallback() {
            use std::net::ToSocketAddrs;
            let addrs: Vec<Ipv4Addr> = (name.as_str(), 0)
                .to_socket_addrs()
                .map_err(|e| format!("{name}: {e}"))?
                .filter_map(|a| match a {
                    SocketAddr::V4(v) => Some(*v.ip()),
                    SocketAddr::V6(_) => None,
                })
                .collect();
            if addrs.is_empty() {
                return Err(format!("{name}: brak adresu IPv4"));
            }
            return Ok(Resolved { addrs, ttl: 0, from: "systemu hosta".into() });
        }
        return Err(format!(
            "{name}: brak serwera DNS (net dns serwer <adres> · KARMAZYN_DNS · dzierżawa DHCP)"
        ));
    }
    let mut last = String::new();
    for _ in 0..ROUNDS {
        for srv in &servers {
            match ask(*srv, &name, TIMEOUT) {
                Ok(a) => {
                    cache_put(store, &name, &a, now);
                    return Ok(Resolved { addrs: a.addrs, ttl: a.ttl, from: list(&[*srv]) });
                }
                Err(f @ (Fail::NoName | Fail::NoAddr)) => return Err(format!("{name}: {f}")),
                Err(Fail::Bad(e)) => last = e,
            }
        }
    }
    Err(format!("{name}: {last}"))
}

/// `host[:port]` → adres gniazda (pierwszy adres), port domyślny `port`.
pub fn resolve_addr(store: &Store, target: &str, port: u16) -> Result<SocketAddr, String> {
    let (host, port) = match target.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && !h.contains(':') => {
            (h, p.parse::<u16>().map_err(|_| format!("{target}: zły port"))?)
        }
        _ => (target, port),
    };
    let r = resolve(store, host)?;
    Ok(SocketAddr::V4(SocketAddrV4::new(r.addrs[0], port)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rr(owner: &[u8], ty: u16, ttl: u32, data: &[u8]) -> Vec<u8> {
        let mut v = owner.to_vec();
        v.extend_from_slice(&ty.to_be_bytes());
        v.extend_from_slice(&C_IN.to_be_bytes());
        v.extend_from_slice(&ttl.to_be_bytes());
        v.extend_from_slice(&(data.len() as u16).to_be_bytes());
        v.extend_from_slice(data);
        v
    }

    /// Odpowiedź na `query_packet(id, name)` z `answers` (nazwa pytania pod 12).
    fn reply(id: u16, name: &str, rcode: u8, answers: &[Vec<u8>]) -> Vec<u8> {
        let mut p = query_packet(id, name);
        p[2] = 0x81;
        p[3] = 0x80 | rcode;
        p[7] = answers.len() as u8;
        for a in answers {
            p.extend_from_slice(a);
        }
        p
    }

    const PTR_Q: [u8; 2] = [0xC0, 12];

    #[test]
    fn names() {
        assert_eq!(normalize("Karmin.Test.").unwrap(), "karmin.test");
        assert!(normalize("").is_err());
        assert!(normalize("a..b").is_err());
        assert!(normalize("zła nazwa").is_err());
        assert!(normalize(&"a".repeat(64)).is_err());
        assert!(normalize(&["abc"; 70].join(".")).is_err());
    }

    #[test]
    fn query_layout() {
        let q = query_packet(0xBEEF, "karmin.test");
        assert_eq!(&q[..12], &[0xBE, 0xEF, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&q[12..], b"\x06karmin\x04test\x00\x00\x01\x00\x01");
    }

    #[test]
    fn a_records() {
        let p = reply(7, "karmin.test", 0, &[
            rr(&PTR_Q, T_A, 60, &[10, 0, 2, 2]),
            rr(&PTR_Q, T_A, 30, &[10, 0, 2, 3]),
        ]);
        let a = parse_reply(&p, 7, "karmin.test").unwrap();
        assert_eq!(a.addrs, vec![Ipv4Addr::new(10, 0, 2, 2), Ipv4Addr::new(10, 0, 2, 3)]);
        assert_eq!(a.ttl, 30);
    }

    #[test]
    fn cname_chain_with_compression() {
        // alias.karmin.test CNAME → karmin.test (wskaźnik do sufiksu pytania)
        let name = "alias.karmin.test";
        let suffix = [0xC0, 12 + 6]; // za etykietą "alias"
        let target_off = 12 + name.len() + 2 + 4 + 2 + 10; // dane CNAME pierwszego rekordu
        let p = reply(9, name, 0, &[
            rr(&PTR_Q, T_CNAME, 300, &suffix),
            rr(&[0xC0, target_off as u8], T_A, 120, &[192, 0, 2, 1]),
            // obcy rekord A spoza łańcucha — pomijany
            rr(b"\x04obca\x00", T_A, 5, &[6, 6, 6, 6]),
        ]);
        let a = parse_reply(&p, 9, name).unwrap();
        assert_eq!(a.addrs, vec![Ipv4Addr::new(192, 0, 2, 1)]);
        assert_eq!(a.ttl, 120);
    }

    #[test]
    fn rejects() {
        let ok = reply(1, "karmin.test", 0, &[rr(&PTR_Q, T_A, 60, &[1, 2, 3, 4])]);
        assert!(parse_reply(&ok, 2, "karmin.test").is_err(), "obcy id");
        assert!(parse_reply(&ok, 1, "inna.test").is_err(), "inne pytanie");
        assert_eq!(parse_reply(&reply(1, "x.test", 3, &[]), 1, "x.test"), Err(Fail::NoName));
        assert_eq!(parse_reply(&reply(1, "x.test", 0, &[]), 1, "x.test"), Err(Fail::NoAddr));
        assert!(matches!(parse_reply(&reply(1, "x.test", 2, &[]), 1, "x.test"), Err(Fail::Bad(_))));
        let mut tc = ok.clone();
        tc[2] |= 0x02;
        assert!(parse_reply(&tc, 1, "karmin.test").is_err(), "TC");
        let mut q = ok.clone();
        q[2] &= 0x7F;
        assert!(parse_reply(&q, 1, "karmin.test").is_err(), "zapytanie zamiast odpowiedzi");
    }

    #[test]
    fn pointer_loops_and_truncation_do_not_hang() {
        // wskaźnik na samego siebie w rekordzie
        let mut p = reply(3, "karmin.test", 0, &[]);
        p[7] = 1;
        let at = p.len();
        p.extend_from_slice(&[0xC0, at as u8]);
        assert!(parse_reply(&p, 3, "karmin.test").is_err());
        // każde ucięcie poprawnej odpowiedzi jest błędem, bez paniki
        let ok = reply(4, "karmin.test", 0, &[rr(&PTR_Q, T_A, 60, &[1, 2, 3, 4])]);
        for n in 0..ok.len() {
            assert!(parse_reply(&ok[..n], 4, "karmin.test").is_err());
        }
        // losowe przekłamania: nie panikuje
        let mut x: u32 = 0x1234_5678;
        for _ in 0..5000 {
            let mut m = ok.clone();
            for _ in 0..3 {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                let i = (x as usize) % m.len();
                m[i] = (x >> 8) as u8;
            }
            let _ = parse_reply(&m, 4, "karmin.test");
        }
    }

    #[test]
    fn servers_parse_and_order() {
        assert_eq!(
            parse_servers("10.0.2.3, 10.0.2.2:5353").unwrap(),
            vec!["10.0.2.3:53".parse().unwrap(), "10.0.2.2:5353".parse().unwrap()]
        );
        assert!(parse_servers("dns.example").is_err());

        let s = Store::new(true);
        // dzierżawa daje serwer, atom resolver ma pierwszeństwo
        let lease = crate::dhcp::Lease {
            iface: "eth0".into(),
            ip: Ipv4Addr::new(10, 0, 2, 15),
            mask: Ipv4Addr::new(255, 255, 255, 0),
            gw: None,
            dns: vec![Ipv4Addr::new(10, 0, 2, 3)],
            server: Ipv4Addr::new(10, 0, 2, 2),
            lease_secs: 3600,
            renew_secs: 1800,
            since: 0,
        };
        crate::dhcp::record(&s, &lease);
        if std::env::var("KARMAZYN_DNS").is_err() {
            assert_eq!(servers(&s), (vec!["10.0.2.3:53".parse().unwrap()], "dzierżawa DHCP"));
        }
        set_servers(&s, Some(&["10.0.2.2:5353".parse().unwrap()]));
        assert_eq!(servers(&s).1, "net dns serwer");
        set_servers(&s, None);
        assert_ne!(servers(&s).1, "net dns serwer");
    }

    #[test]
    fn cache_lives_by_t_not_reach() {
        let s = Store::new(true);
        let a = Answer { addrs: vec![Ipv4Addr::new(10, 0, 2, 2)], ttl: 60 };
        cache_put(&s, "karmin.test", &a, 1000);
        assert_eq!(cache_get(&s, "karmin.test", 1010).unwrap().addrs, a.addrs);
        assert!(cache_get(&s, "karmin.test", 1060).is_none(), "TTL minął");
        // pusty świat: odczyt pamięci nie tworzy bąbli
    let pusty = Store::new(true);
    assert!(cache_get(&pusty, "karmin.test", 0).is_none());
    assert!(pusty.bubble_ids().is_empty());
    // wpis nie jest osiągalny: nie trzyma go korzeń i nie idzie do świata
        let bid = cache_bubble(&s);
        let aid = bound(&s, bid, "karmin.test").unwrap();
        assert!(!s.reachable().contains(&aid));
        // bez odczytu stygnie i znika
        for _ in 0..200 {
            s.tick();
        }
        assert!(!s.has_atom(aid));
        assert!(cache_get(&s, "karmin.test", 1010).is_none());
        // literał i localhost bez serwera
        assert_eq!(resolve(&s, "10.0.2.2").unwrap().addrs, vec![Ipv4Addr::new(10, 0, 2, 2)]);
        assert_eq!(resolve(&s, "localhost").unwrap().addrs, vec![Ipv4Addr::LOCALHOST]);
    }

    #[test]
    fn ask_real_socket() {
        // atrapa serwera na pętli zwrotnej: najpierw obcy id, potem dobra odpowiedź
        let srv = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = match srv.local_addr().unwrap() {
            SocketAddr::V4(a) => a,
            _ => unreachable!(),
        };
        let h = std::thread::spawn(move || {
            let mut b = [0u8; 512];
            let (n, from) = srv.recv_from(&mut b).unwrap();
            let id = u16::from_be_bytes([b[0], b[1]]);
            let q = &b[..n];
            let mut wrong = q.to_vec();
            wrong[0] ^= 0xFF;
            wrong[2] = 0x81;
            srv.send_to(&wrong, from).unwrap();
            let p = reply(id, "karmin.test", 0, &[rr(&PTR_Q, T_A, 60, &[10, 0, 2, 2])]);
            srv.send_to(&p, from).unwrap();
        });
        let a = ask(addr, "karmin.test", Duration::from_secs(2)).unwrap();
        h.join().unwrap();
        assert_eq!(a.addrs, vec![Ipv4Addr::new(10, 0, 2, 2)]);
    }
}
