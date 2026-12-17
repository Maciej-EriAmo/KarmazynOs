//! Klient DHCP (RFC 2131, uproszczony): DISCOVER → OFFER → REQUEST → ACK.
//!
//! Bez demona i bez zewnętrznych binarek. Gniazdo UDP 0.0.0.0:68 przypięte
//! do interfejsu (`SO_BINDTODEVICE`), wysyłka na 255.255.255.255:67 z flagą
//! BROADCAST — interfejs nie ma jeszcze adresu, więc odpowiedź też musi
//! przyjść rozgłoszeniem.
//!
//! Dzierżawa jest treścią świata: atom `dhcp` w bąblu-korzeniu `net`
//! (payload: `klucz=wartość` w liniach). Odnowienie przed końcem dzierżawy
//! jeszcze nie działa — `net dhcp` bierze dzierżawę od nowa.

use karmazyn_substrate::{AtomId, BubbleId, Store, T_INIT};
use std::net::Ipv4Addr;

pub const LABEL: &str = "net";
const LEASE_ATOM: &str = "dhcp";

const MAGIC: [u8; 4] = [99, 130, 83, 99];
const FIXED: usize = 236;
pub const DISCOVER: u8 = 1;
pub const OFFER: u8 = 2;
pub const REQUEST: u8 = 3;
pub const ACK: u8 = 5;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const NAK: u8 = 6;

/// Pola odpowiedzi serwera, które nas obchodzą.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub kind: u8,
    pub yiaddr: Ipv4Addr,
    pub server: Option<Ipv4Addr>,
    pub mask: Option<Ipv4Addr>,
    pub router: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
    pub lease_secs: Option<u32>,
}

/// Dzierżawa po ACK.
#[derive(Debug, Clone, PartialEq)]
pub struct Lease {
    pub iface: String,
    pub ip: Ipv4Addr,
    pub mask: Ipv4Addr,
    pub gw: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
    pub server: Ipv4Addr,
    pub lease_secs: u32,
    /// Czas uniksowy otrzymania ACK.
    pub since: u64,
}

impl Lease {
    pub fn prefix(&self) -> u8 {
        crate::net::mask_prefix(self.mask)
    }

    /// Opis do linii startowej i odpowiedzi `net dhcp`.
    pub fn line(&self) -> String {
        let mut l = format!("{} {}/{}", self.iface, self.ip, self.prefix());
        if let Some(gw) = self.gw {
            l.push_str(&format!(" gw {gw}"));
        }
        l.push_str(&format!(" (dhcp {}, dzierżawa {} s)", self.server, self.lease_secs));
        l
    }

    pub fn payload(&self) -> String {
        let ip_list = |v: &[Ipv4Addr]| v.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(",");
        format!(
            "iface={}\nadres={}/{}\nbrama={}\ndns={}\nserwer={}\ndzierżawa={}\nod={}\n",
            self.iface,
            self.ip,
            self.prefix(),
            self.gw.map(|g| g.to_string()).unwrap_or_default(),
            ip_list(&self.dns),
            self.server,
            self.lease_secs,
            self.since
        )
    }
}

/// Wspólny początek komunikatu klienta (BOOTREQUEST, Ethernet, flaga BROADCAST).
fn header(xid: u32, mac: [u8; 6]) -> Vec<u8> {
    let mut p = vec![0u8; FIXED];
    p[0] = 1; // op: BOOTREQUEST
    p[1] = 1; // htype: Ethernet
    p[2] = 6; // hlen
    p[4..8].copy_from_slice(&xid.to_be_bytes());
    p[10..12].copy_from_slice(&0x8000u16.to_be_bytes()); // BROADCAST
    p[28..34].copy_from_slice(&mac);
    p.extend_from_slice(&MAGIC);
    p
}

fn finish(mut p: Vec<u8>, mac: [u8; 6]) -> Vec<u8> {
    // identyfikator klienta: typ 1 (Ethernet) + MAC
    p.extend_from_slice(&[61, 7, 1]);
    p.extend_from_slice(&mac);
    // prośba o: maska, brama, DNS, czas dzierżawy, serwer
    p.extend_from_slice(&[55, 5, 1, 3, 6, 51, 54]);
    p.push(255);
    // minimalna długość komunikatu BOOTP: 300 B
    if p.len() < 300 {
        p.resize(300, 0);
    }
    p
}

pub fn discover(xid: u32, mac: [u8; 6]) -> Vec<u8> {
    let mut p = header(xid, mac);
    p.extend_from_slice(&[53, 1, DISCOVER]);
    finish(p, mac)
}

pub fn request(xid: u32, mac: [u8; 6], ip: Ipv4Addr, server: Ipv4Addr) -> Vec<u8> {
    let mut p = header(xid, mac);
    p.extend_from_slice(&[53, 1, REQUEST]);
    p.extend_from_slice(&[50, 4]);
    p.extend_from_slice(&ip.octets());
    p.extend_from_slice(&[54, 4]);
    p.extend_from_slice(&server.octets());
    finish(p, mac)
}

/// Odpowiedź serwera dla tego `xid` i tego MAC. `None` = cudzy albo zły pakiet.
pub fn parse(buf: &[u8], xid: u32, mac: [u8; 6]) -> Option<Reply> {
    if buf.len() < FIXED + 4 || buf[0] != 2 || buf[4..8] != xid.to_be_bytes() || buf[28..34] != mac {
        return None;
    }
    if buf[FIXED..FIXED + 4] != MAGIC {
        return None;
    }
    let ip4 = |b: &[u8]| Ipv4Addr::new(b[0], b[1], b[2], b[3]);
    let mut r = Reply {
        kind: 0,
        yiaddr: ip4(&buf[16..20]),
        server: None,
        mask: None,
        router: None,
        dns: Vec::new(),
        lease_secs: None,
    };
    let mut i = FIXED + 4;
    while i < buf.len() {
        let code = buf[i];
        if code == 0 {
            i += 1;
            continue;
        }
        if code == 255 {
            break;
        }
        let len = *buf.get(i + 1)? as usize;
        let v = buf.get(i + 2..i + 2 + len)?;
        match (code, len) {
            (53, 1) => r.kind = v[0],
            (1, 4) => r.mask = Some(ip4(v)),
            (3, l) if l >= 4 => r.router = Some(ip4(v)),
            (6, l) if l >= 4 => r.dns = v.chunks_exact(4).map(ip4).collect(),
            (51, 4) => r.lease_secs = Some(u32::from_be_bytes([v[0], v[1], v[2], v[3]])),
            (54, 4) => r.server = Some(ip4(v)),
            _ => {}
        }
        i += 2 + len;
    }
    (r.kind != 0).then_some(r)
}

/// Maska z odpowiedzi; bez opcji 1 awaryjnie /24 (bez zgadywania z klasy adresu).
fn mask_or_default(r: &Reply) -> Ipv4Addr {
    r.mask.unwrap_or(Ipv4Addr::new(255, 255, 255, 0))
}

pub fn lease_from(iface: &str, ack: &Reply, server: Ipv4Addr, since: u64) -> Lease {
    Lease {
        iface: iface.to_string(),
        ip: ack.yiaddr,
        mask: mask_or_default(ack),
        gw: ack.router,
        dns: ack.dns.clone(),
        server: ack.server.unwrap_or(server),
        lease_secs: ack.lease_secs.unwrap_or(0),
        since,
    }
}

fn find_net_bubble(store: &Store) -> Option<BubbleId> {
    store
        .bubble_ids()
        .into_iter()
        .filter(|b| store.bubble_label(*b).as_deref() == Some(LABEL))
        .max()
}

fn net_bubble(store: &Store) -> BubbleId {
    find_net_bubble(store).unwrap_or_else(|| {
        let b = store.bubble_new(LABEL, None);
        store.set_root(b);
        b
    })
}

fn lease_atom(store: &Store, bid: BubbleId) -> Option<AtomId> {
    store
        .bubble_bindings(bid)?
        .into_iter()
        .find(|(n, _)| n == LEASE_ATOM)
        .map(|(_, a)| a)
        .filter(|a| store.has_atom(*a))
}

/// Zapisuje dzierżawę jako atom `dhcp` w korzeniu `net`.
pub fn record(store: &Store, lease: &Lease) {
    let bid = net_bubble(store);
    let payload = Some(lease.payload().into_bytes());
    if let Some(aid) = lease_atom(store, bid) {
        store.atom_set_guest(aid, 0, payload);
        return;
    }
    let aid = store.atom_new(LEASE_ATOM, LABEL, T_INIT);
    store.atom_set_guest(aid, 0, payload);
    let _ = store.bind(bid, LEASE_ATOM, aid);
}

/// Treść atomu dzierżawy, gdy jest. Samo czytanie nie tworzy bąbla `net`.
pub fn recorded(store: &Store) -> Option<String> {
    let bid = find_net_bubble(store)?;
    let aid = lease_atom(store, bid)?;
    String::from_utf8(store.atom_payload(aid)?).ok()
}

#[cfg(target_os = "linux")]
fn xid() -> u32 {
    let mut b = [0u8; 4];
    // SAFETY: bufor 4 B
    let n = unsafe { libc::getrandom(b.as_mut_ptr().cast(), 4, 0) };
    if n != 4 {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        return t ^ std::process::id().rotate_left(16);
    }
    u32::from_ne_bytes(b)
}

/// Gniazdo 0.0.0.0:68 przypięte do `iface`, z rozgłaszaniem.
#[cfg(target_os = "linux")]
fn socket(iface: &str) -> Result<std::net::UdpSocket, String> {
    use std::os::fd::AsRawFd;
    let s = std::net::UdpSocket::bind("0.0.0.0:68").map_err(|e| format!("port 68: {e}"))?;
    s.set_broadcast(true).map_err(|e| e.to_string())?;
    let name = iface.as_bytes();
    // SAFETY: nazwa interfejsu z długością; gniazdo żyje
    let rc = unsafe {
        libc::setsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            name.as_ptr().cast(),
            name.len() as libc::socklen_t,
        )
    };
    if rc < 0 {
        return Err(format!("{iface}: SO_BINDTODEVICE: {}", std::io::Error::last_os_error()));
    }
    Ok(s)
}

/// Czeka na odpowiedź `want` (albo NAK) do `deadline`.
#[cfg(target_os = "linux")]
fn wait(
    s: &std::net::UdpSocket,
    xid: u32,
    mac: [u8; 6],
    want: u8,
    deadline: std::time::Instant,
) -> Option<Reply> {
    use std::time::Instant;
    let mut buf = [0u8; 1500];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        if left.is_zero() {
            return None;
        }
        let _ = s.set_read_timeout(Some(left));
        let Ok((n, _)) = s.recv_from(&mut buf) else {
            if Instant::now() >= deadline {
                return None;
            }
            continue;
        };
        if let Some(r) = parse(&buf[..n], xid, mac) {
            if r.kind == want || r.kind == NAK {
                return Some(r);
            }
        }
    }
}

/// Pełna wymiana na `iface`. Interfejs musi istnieć; zostaje podniesiony.
/// Adresu jeszcze nie nadaje — to robi `net::apply`.
#[cfg(target_os = "linux")]
pub fn acquire(iface: &str, mac: [u8; 6]) -> Result<Lease, String> {
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    const TRIES: u32 = 3;
    const WAIT: Duration = Duration::from_secs(2);
    let s = socket(iface)?;
    let to = "255.255.255.255:67";
    let xid = xid();
    let mut offer = None;
    for _ in 0..TRIES {
        s.send_to(&discover(xid, mac), to).map_err(|e| format!("DISCOVER: {e}"))?;
        if let Some(r) = wait(&s, xid, mac, OFFER, Instant::now() + WAIT) {
            if r.kind == OFFER {
                offer = Some(r);
                break;
            }
        }
    }
    let offer = offer.ok_or_else(|| format!("{iface}: brak oferty DHCP"))?;
    let server = offer.server.ok_or("oferta bez identyfikatora serwera")?;
    for _ in 0..TRIES {
        s.send_to(&request(xid, mac, offer.yiaddr, server), to)
            .map_err(|e| format!("REQUEST: {e}"))?;
        match wait(&s, xid, mac, ACK, Instant::now() + WAIT) {
            Some(r) if r.kind == NAK => return Err(format!("{iface}: serwer {server} odmówił (NAK)")),
            Some(r) => {
                let since = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                return Ok(lease_from(iface, &r, server, since));
            }
            None => {}
        }
    }
    Err(format!("{iface}: brak potwierdzenia DHCP od {server}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];

    /// Odpowiedź serwera jak z QEMU (slirp): 10.0.2.15, brama 10.0.2.2, DNS 10.0.2.3.
    fn server_reply(kind: u8, xid: u32) -> Vec<u8> {
        let mut p = vec![0u8; FIXED];
        p[0] = 2;
        p[1] = 1;
        p[2] = 6;
        p[4..8].copy_from_slice(&xid.to_be_bytes());
        p[16..20].copy_from_slice(&[10, 0, 2, 15]);
        p[28..34].copy_from_slice(&MAC);
        p.extend_from_slice(&MAGIC);
        p.extend_from_slice(&[53, 1, kind]);
        p.extend_from_slice(&[0, 0]); // wypełnienie
        p.extend_from_slice(&[54, 4, 10, 0, 2, 2]);
        p.extend_from_slice(&[51, 4, 0, 1, 0x51, 0x80]); // 86400
        p.extend_from_slice(&[1, 4, 255, 255, 255, 0]);
        p.extend_from_slice(&[3, 4, 10, 0, 2, 2]);
        p.extend_from_slice(&[6, 8, 10, 0, 2, 3, 1, 1, 1, 1]);
        p.push(255);
        p
    }

    #[test]
    fn client_packets() {
        let d = discover(0xdeadbeef, MAC);
        assert_eq!(d.len(), 300);
        assert_eq!(&d[..3], &[1, 1, 6]);
        assert_eq!(&d[4..8], &[0xde, 0xad, 0xbe, 0xef]);
        assert_eq!(&d[10..12], &[0x80, 0]);
        assert_eq!(&d[28..34], &MAC);
        assert_eq!(&d[FIXED..FIXED + 7], &[99, 130, 83, 99, 53, 1, DISCOVER]);
        let r = request(7, MAC, Ipv4Addr::new(10, 0, 2, 15), Ipv4Addr::new(10, 0, 2, 2));
        assert_eq!(
            &r[FIXED + 4..FIXED + 4 + 15],
            &[53, 1, REQUEST, 50, 4, 10, 0, 2, 15, 54, 4, 10, 0, 2, 2]
        );
        assert!(r.contains(&255));
    }

    #[test]
    fn parse_offer_and_ack() {
        let r = parse(&server_reply(OFFER, 42), 42, MAC).unwrap();
        assert_eq!(r.kind, OFFER);
        assert_eq!(r.yiaddr, Ipv4Addr::new(10, 0, 2, 15));
        assert_eq!(r.server, Some(Ipv4Addr::new(10, 0, 2, 2)));
        assert_eq!(r.mask, Some(Ipv4Addr::new(255, 255, 255, 0)));
        assert_eq!(r.router, Some(Ipv4Addr::new(10, 0, 2, 2)));
        assert_eq!(r.dns, vec![Ipv4Addr::new(10, 0, 2, 3), Ipv4Addr::new(1, 1, 1, 1)]);
        assert_eq!(r.lease_secs, Some(86400));
        let lease = lease_from("eth0", &parse(&server_reply(ACK, 42), 42, MAC).unwrap(), Ipv4Addr::UNSPECIFIED, 1000);
        assert_eq!(lease.line(), "eth0 10.0.2.15/24 gw 10.0.2.2 (dhcp 10.0.2.2, dzierżawa 86400 s)");
        assert!(lease.payload().contains("adres=10.0.2.15/24\nbrama=10.0.2.2\ndns=10.0.2.3,1.1.1.1\n"));
    }

    #[test]
    fn parse_rejects_foreign_and_broken() {
        let ok = server_reply(OFFER, 42);
        assert!(parse(&ok, 43, MAC).is_none(), "cudzy xid");
        assert!(parse(&ok, 42, [0; 6]).is_none(), "cudzy MAC");
        let mut req = ok.clone();
        req[0] = 1;
        assert!(parse(&req, 42, MAC).is_none(), "to żądanie, nie odpowiedź");
        let mut cut = ok.clone();
        cut.truncate(FIXED + 4 + 3 + 2 + 3); // opcja 54 urwana w połowie
        assert!(parse(&cut, 42, MAC).is_none(), "urwana opcja");
        let mut nomagic = ok;
        nomagic[FIXED] = 0;
        assert!(parse(&nomagic, 42, MAC).is_none());
    }

    #[test]
    fn lease_atom_in_store() {
        let store = Store::new(true);
        assert!(recorded(&store).is_none());
        assert!(find_net_bubble(&store).is_none(), "czytanie nie tworzy bąbla");
        let mut lease = lease_from("eth0", &parse(&server_reply(ACK, 1), 1, MAC).unwrap(), Ipv4Addr::UNSPECIFIED, 5);
        record(&store, &lease);
        lease.since = 6;
        record(&store, &lease);
        let text = recorded(&store).unwrap();
        assert!(text.contains("od=6\n"), "nadpisany, nie drugi atom: {text}");
        let bid = net_bubble(&store);
        assert_eq!(store.bubble_bindings(bid).unwrap().len(), 1);
    }
}
