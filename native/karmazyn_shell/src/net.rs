//! Sieć PID 1: `lo` i interfejs z adresem statycznym, bez demonów.
//!
//! Konfiguracja z linii poleceń jądra (trafia do środowiska procesu 1):
//! `KARMAZYN_IP=<adres>/<prefiks>`, `KARMAZYN_GW=<brama>`,
//! `KARMAZYN_NET_IF=<interfejs>` (domyślnie `eth0`). Bez `KARMAZYN_IP`
//! sieć zostaje wyłączona — nie zgadujemy adresów. `KARMAZYN_NET=dhcp`:
//! adres z DHCP (`dhcp.rs`) zamiast `KARMAZYN_IP`; `KARMAZYN_NET=off`:
//! sieć wyłączona mimo `KARMAZYN_IP`.
//!
//! Sterownik (np. `virtio_net`) ładuje `disk::prepare` razem z innymi
//! modułami z `/lib/modules`.
//!
//! Polecenie `net` w shellu: `net` / `net status` (stan interfejsów),
//! `net down [iface]`, `net up [iface]` (znowu adres z `KARMAZYN_IP` albo
//! DHCP, gdy `KARMAZYN_NET=dhcp`), `net dhcp [iface]`.
//! Bez `/proc`: interfejsy z `if_nameindex`, stan z ioctl. Brama to trasa
//! domyślna ustawiona przez ten shell — jądro kasuje ją razem z `down`.

// interfejsy i trasy tylko na płycie (Linux); na hoście zostają testy formatu
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::net::Ipv4Addr;
use std::sync::Mutex;

/// Trasa domyślna ustawiona przez `bring_up`: (interfejs, brama).
static GATEWAY: Mutex<Option<(String, Ipv4Addr)>> = Mutex::new(None);

/// Interfejs z `KARMAZYN_NET_IF` (domyślnie `eth0`).
pub fn default_iface() -> String {
    std::env::var("KARMAZYN_NET_IF")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "eth0".into())
}

/// Stan jednego interfejsu, jak go widzi jądro.
#[derive(Debug, Clone, PartialEq)]
pub struct IfaceInfo {
    pub name: String,
    pub up: bool,
    /// `IFF_RUNNING`: sterownik zgłasza łącze.
    pub link: bool,
    pub addr: Option<(Ipv4Addr, u8)>,
    pub mac: Option<[u8; 6]>,
    pub mtu: Option<u32>,
}

/// Prefiks z maski (`255.255.255.0` → 24). Maska nieciągła = liczba jedynek.
pub fn mask_prefix(mask: Ipv4Addr) -> u8 {
    u32::from(mask).count_ones() as u8
}

/// Linia `net status` dla jednego interfejsu.
pub fn format_iface(i: &IfaceInfo, gw: Option<Ipv4Addr>) -> String {
    let mut l = format!(
        "net {} stan={} łącze={}",
        i.name,
        if i.up { "włączony" } else { "wyłączony" },
        if i.link { "tak" } else { "nie" }
    );
    match i.addr {
        Some((ip, p)) => l.push_str(&format!(" adres={ip}/{p}")),
        None => l.push_str(" adres=brak"),
    }
    if let Some(gw) = gw {
        l.push_str(&format!(" gw={gw}"));
    }
    if let Some(m) = i.mac.filter(|m| m.iter().any(|b| *b != 0)) {
        l.push_str(&format!(
            " mac={:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
            m[0], m[1], m[2], m[3], m[4], m[5]
        ));
    }
    if let Some(mtu) = i.mtu {
        l.push_str(&format!(" mtu={mtu}"));
    }
    l
}

/// Adres i maska z `a.b.c.d/nn`.
pub fn parse_cidr(s: &str) -> Result<(Ipv4Addr, Ipv4Addr, u8), String> {
    let (ip, prefix) = s.split_once('/').unwrap_or((s, "24"));
    let ip: Ipv4Addr = ip.trim().parse().map_err(|e| format!("KARMAZYN_IP {s:?}: {e}"))?;
    let prefix: u8 = prefix.trim().parse().map_err(|e| format!("KARMAZYN_IP {s:?}: {e}"))?;
    if prefix > 32 {
        return Err(format!("KARMAZYN_IP {s:?}: prefiks > 32"));
    }
    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
    Ok((ip, Ipv4Addr::from(mask), prefix))
}

/// Ustawienia z env. `None` = sieć wyłączona.
pub struct Config {
    pub iface: String,
    pub ip: Ipv4Addr,
    pub mask: Ipv4Addr,
    pub prefix: u8,
    pub gw: Option<Ipv4Addr>,
}

/// Jak PID 1 nadaje adres.
pub enum Mode {
    Off,
    Static(Config),
    Dhcp(String),
}

/// `KARMAZYN_NET` (`dhcp` / `static` / `off`, puste = `static`) + `KARMAZYN_IP`.
pub fn mode_from_env() -> Result<Mode, String> {
    let net = std::env::var("KARMAZYN_NET").unwrap_or_default();
    match net.trim().to_ascii_lowercase().as_str() {
        "dhcp" => Ok(Mode::Dhcp(default_iface())),
        "off" | "none" => Ok(Mode::Off),
        "" | "static" => Ok(config_from_env()?.map_or(Mode::Off, Mode::Static)),
        other => Err(format!("KARMAZYN_NET {other:?}: dhcp | static | off")),
    }
}

pub fn config_from_env() -> Result<Option<Config>, String> {
    let get = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let Some(ip) = get("KARMAZYN_IP") else {
        return Ok(None);
    };
    let (ip, mask, prefix) = parse_cidr(&ip)?;
    let gw = match get("KARMAZYN_GW") {
        Some(g) => Some(g.parse().map_err(|e| format!("KARMAZYN_GW {g:?}: {e}"))?),
        None => None,
    };
    Ok(Some(Config {
        iface: get("KARMAZYN_NET_IF").unwrap_or_else(|| "eth0".into()),
        ip,
        mask,
        prefix,
        gw,
    }))
}

#[cfg(target_os = "linux")]
mod sys {
    use std::io;
    use std::net::Ipv4Addr;

    const IFNAMSIZ: usize = 16;

    /// `struct ifreq` jako bajty: nazwa (16 B) + unia (24 B).
    fn ifreq(name: &str) -> io::Result<[u8; 40]> {
        if name.len() >= IFNAMSIZ {
            return Err(io::Error::other(format!("{name}: za długa nazwa interfejsu")));
        }
        let mut r = [0u8; 40];
        r[..name.len()].copy_from_slice(name.as_bytes());
        Ok(r)
    }

    fn put_sockaddr(buf: &mut [u8], ip: Ipv4Addr) {
        // sockaddr_in: family (natywnie), port (0), adres (sieciowo)
        buf[..2].copy_from_slice(&(libc::AF_INET as u16).to_ne_bytes());
        buf[2..4].copy_from_slice(&[0, 0]);
        buf[4..8].copy_from_slice(&ip.octets());
    }

    struct Sock(i32);

    impl Drop for Sock {
        fn drop(&mut self) {
            // SAFETY: deskryptor z socket()
            unsafe { libc::close(self.0) };
        }
    }

    fn sock() -> io::Result<Sock> {
        // SAFETY: zwykłe wywołanie systemowe
        let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Sock(fd))
    }

    fn ioctl(s: &Sock, req: libc::c_ulong, arg: *mut u8, what: &str) -> io::Result<()> {
        // SAFETY: arg wskazuje na bufor o rozmiarze oczekiwanym przez żądanie
        let rc = unsafe { libc::ioctl(s.0, req as _, arg) };
        if rc < 0 {
            let e = io::Error::last_os_error();
            return Err(io::Error::new(e.kind(), format!("{what}: {e}")));
        }
        Ok(())
    }

    pub fn exists(name: &str) -> bool {
        let (Ok(s), Ok(mut r)) = (sock(), ifreq(name)) else {
            return false;
        };
        ioctl(&s, libc::SIOCGIFFLAGS as _, r.as_mut_ptr(), "SIOCGIFFLAGS").is_ok()
    }

    pub fn up(name: &str) -> io::Result<()> {
        let s = sock()?;
        let mut r = ifreq(name)?;
        ioctl(&s, libc::SIOCGIFFLAGS as _, r.as_mut_ptr(), &format!("{name} flags"))?;
        let flags = i16::from_ne_bytes([r[16], r[17]]) | (libc::IFF_UP | libc::IFF_RUNNING) as i16;
        r[16..18].copy_from_slice(&flags.to_ne_bytes());
        ioctl(&s, libc::SIOCSIFFLAGS as _, r.as_mut_ptr(), &format!("{name} up"))
    }

    pub fn set_addr(name: &str, ip: Ipv4Addr, mask: Ipv4Addr) -> io::Result<()> {
        let s = sock()?;
        let mut r = ifreq(name)?;
        put_sockaddr(&mut r[16..], ip);
        ioctl(&s, libc::SIOCSIFADDR as _, r.as_mut_ptr(), &format!("{name} adres"))?;
        let mut r = ifreq(name)?;
        put_sockaddr(&mut r[16..], mask);
        ioctl(&s, libc::SIOCSIFNETMASK as _, r.as_mut_ptr(), &format!("{name} maska"))
    }

    fn flags(s: &Sock, name: &str) -> io::Result<i16> {
        let mut r = ifreq(name)?;
        ioctl(s, libc::SIOCGIFFLAGS as _, r.as_mut_ptr(), &format!("{name} flags"))?;
        Ok(i16::from_ne_bytes([r[16], r[17]]))
    }

    pub fn down(name: &str) -> io::Result<()> {
        let s = sock()?;
        let mut r = ifreq(name)?;
        let f = flags(&s, name)? & !(libc::IFF_UP as i16);
        r[16..18].copy_from_slice(&f.to_ne_bytes());
        ioctl(&s, libc::SIOCSIFFLAGS as _, r.as_mut_ptr(), &format!("{name} down"))
    }

    /// Nazwy interfejsów w kolejności indeksów (`if_nameindex`, bez `/proc`).
    pub fn names() -> io::Result<Vec<String>> {
        // SAFETY: tablica kończy się wpisem z indeksem 0; zwalniamy ją niżej
        unsafe {
            let head = libc::if_nameindex();
            if head.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut out = Vec::new();
            let mut p = head;
            while (*p).if_index != 0 && !(*p).if_name.is_null() {
                out.push(std::ffi::CStr::from_ptr((*p).if_name).to_string_lossy().into_owned());
                p = p.add(1);
            }
            libc::if_freenameindex(head);
            Ok(out)
        }
    }

    pub fn info(name: &str) -> io::Result<super::IfaceInfo> {
        let s = sock()?;
        let f = flags(&s, name)?;
        let get = |req: libc::c_ulong| -> Option<[u8; 40]> {
            let mut r = ifreq(name).ok()?;
            ioctl(&s, req, r.as_mut_ptr(), "get").ok()?;
            Some(r)
        };
        let ip4 = |r: [u8; 40]| Ipv4Addr::new(r[20], r[21], r[22], r[23]);
        let addr = get(libc::SIOCGIFADDR as _).map(ip4);
        let mask = get(libc::SIOCGIFNETMASK as _).map(ip4);
        let mac = get(libc::SIOCGIFHWADDR as _).map(|r| {
            let mut m = [0u8; 6];
            m.copy_from_slice(&r[18..24]);
            m
        });
        let mtu = get(libc::SIOCGIFMTU as _).map(|r| i32::from_ne_bytes([r[16], r[17], r[18], r[19]]) as u32);
        Ok(super::IfaceInfo {
            name: name.to_string(),
            up: f & libc::IFF_UP as i16 != 0,
            link: f & libc::IFF_RUNNING as i16 != 0,
            addr: addr.map(|a| (a, mask.map(super::mask_prefix).unwrap_or(32))),
            mac,
            mtu,
        })
    }

    pub fn default_route(gw: Ipv4Addr) -> io::Result<()> {
        let s = sock()?;
        // SAFETY: rtentry z samymi zerami jest poprawny; wypełniamy pola niżej
        let mut rt: libc::rtentry = unsafe { std::mem::zeroed() };
        let sa = |ip: Ipv4Addr| {
            let mut b = [0u8; 16];
            put_sockaddr(&mut b, ip);
            // SAFETY: sockaddr ma 16 B jak bufor
            unsafe { std::mem::transmute::<[u8; 16], libc::sockaddr>(b) }
        };
        rt.rt_dst = sa(Ipv4Addr::UNSPECIFIED);
        rt.rt_genmask = sa(Ipv4Addr::UNSPECIFIED);
        rt.rt_gateway = sa(gw);
        rt.rt_flags = (libc::RTF_UP | libc::RTF_GATEWAY) as _;
        let p = &mut rt as *mut libc::rtentry as *mut u8;
        match ioctl(&s, libc::SIOCADDRT as _, p, "trasa domyślna") {
            // trasa już jest (ponowne `net up` / `net dhcp`); `ioctl` opakowuje
            // błąd, więc `raw_os_error` znika — zostaje rodzaj
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            r => r,
        }
    }
}

/// Podnosi `lo` i interfejs z `cfg`. Czeka do 3 s na pojawienie się
/// interfejsu (sterownik ładuje się chwilę). Zwraca opis do linii startowej.
#[cfg(target_os = "linux")]
pub fn bring_up(cfg: &Config) -> Result<String, String> {
    wait_iface(&cfg.iface)?;
    apply(&cfg.iface, cfg.ip, cfg.mask, cfg.gw)?;
    let mut line = format!("{} {}/{}", cfg.iface, cfg.ip, cfg.prefix);
    if let Some(gw) = cfg.gw {
        line.push_str(&format!(" gw {gw}"));
    }
    Ok(line)
}

/// Podnosi `lo` i czeka do 3 s na `iface` (sterownik ładuje się chwilę).
#[cfg(target_os = "linux")]
fn wait_iface(iface: &str) -> Result<(), String> {
    use std::time::{Duration, Instant};
    let _ = sys::set_addr("lo", Ipv4Addr::LOCALHOST, Ipv4Addr::new(255, 0, 0, 0));
    let _ = sys::up("lo");
    let end = Instant::now() + Duration::from_secs(3);
    while !sys::exists(iface) {
        if Instant::now() > end {
            return Err(format!("{iface}: brak interfejsu (sterownik?)"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Adres, maska, `up` i trasa domyślna przez `gw`.
#[cfg(target_os = "linux")]
fn apply(iface: &str, ip: Ipv4Addr, mask: Ipv4Addr, gw: Option<Ipv4Addr>) -> Result<(), String> {
    sys::set_addr(iface, ip, mask).map_err(|e| e.to_string())?;
    sys::up(iface).map_err(|e| e.to_string())?;
    if let Some(gw) = gw {
        sys::default_route(gw).map_err(|e| e.to_string())?;
        *GATEWAY.lock().unwrap_or_else(|e| e.into_inner()) = Some((iface.to_string(), gw));
    }
    Ok(())
}

/// DHCP na `iface`: podnosi go, bierze dzierżawę i nadaje adres.
#[cfg(target_os = "linux")]
pub fn dhcp(iface: &str) -> Result<crate::dhcp::Lease, String> {
    wait_iface(iface)?;
    sys::up(iface).map_err(|e| e.to_string())?;
    let mac = sys::info(iface)
        .map_err(|e| e.to_string())?
        .mac
        .filter(|m| m.iter().any(|b| *b != 0))
        .ok_or_else(|| format!("{iface}: brak adresu MAC"))?;
    let lease = crate::dhcp::acquire(iface, mac)?;
    apply(iface, lease.ip, lease.mask, lease.gw)?;
    crate::dhcp::set_session(&lease);
    Ok(lease)
}

#[cfg(not(target_os = "linux"))]
pub fn dhcp(_iface: &str) -> Result<crate::dhcp::Lease, String> {
    Err("sieć z shella tylko na Linuksie (płyta)".into())
}

/// Odnowienie dzierżawy tej sesji, gdy minęło T1. `Ok(None)` = nie ma czego
/// odnawiać (brak dzierżawy DHCP albo jeszcze przed T1). `Ok(Some((dzierżawa,
/// droga)))`: droga `RENEWING` (REQUEST do serwera) albo `DISCOVER` (serwer
/// milczał albo odmówił — pełna wymiana).
#[cfg(target_os = "linux")]
pub fn renew() -> Result<Option<(crate::dhcp::Lease, &'static str)>, String> {
    use crate::dhcp;
    let Some(old) = dhcp::session() else {
        return Ok(None);
    };
    let now = dhcp::now_secs();
    if !dhcp::due() {
        return Ok(None);
    }
    let res = renew_with(&old, now);
    if res.is_err() {
        dhcp::note_failure(&old, now);
    }
    res.map(Some)
}

#[cfg(target_os = "linux")]
fn renew_with(old: &crate::dhcp::Lease, now: u64) -> Result<(crate::dhcp::Lease, &'static str), String> {
    use crate::dhcp;
    let fail = |e: String| {
        if dhcp::expired_at(&old, now) {
            format!("{e} (dzierżawa {} wygasła, adres zostaje)", old.ip)
        } else {
            e
        }
    };
    let mac = sys::info(&old.iface)
        .map_err(|e| e.to_string())?
        .mac
        .filter(|m| m.iter().any(|b| *b != 0))
        .ok_or_else(|| format!("{}: brak adresu MAC", old.iface))?;
    let (lease, way) = match dhcp::renew_exchange(old, mac).map_err(&fail)? {
        Some(l) => (l, "RENEWING"),
        None => (dhcp::acquire(&old.iface, mac).map_err(&fail)?, "DISCOVER"),
    };
    apply(&lease.iface, lease.ip, lease.mask, lease.gw).map_err(&fail)?;
    dhcp::set_session(&lease);
    Ok((lease, way))
}

#[cfg(not(target_os = "linux"))]
pub fn renew() -> Result<Option<(crate::dhcp::Lease, &'static str)>, String> {
    Ok(None)
}

#[cfg(not(target_os = "linux"))]
pub fn bring_up(_cfg: &Config) -> Result<String, String> {
    Err("sieć z shella tylko na Linuksie (płyta)".into())
}

fn gateway_of(iface: &str) -> Option<Ipv4Addr> {
    match &*GATEWAY.lock().unwrap_or_else(|e| e.into_inner()) {
        Some((i, gw)) if i == iface => Some(*gw),
        _ => None,
    }
}

/// `net status`: jedna linia na interfejs.
#[cfg(target_os = "linux")]
pub fn status() -> Result<Vec<String>, String> {
    let names = sys::names().map_err(|e| format!("lista interfejsów: {e}"))?;
    Ok(names
        .iter()
        .map(|n| match sys::info(n) {
            Ok(i) => format_iface(&i, if i.up { gateway_of(n) } else { None }),
            Err(e) => format!("net {n} błąd: {e}"),
        })
        .collect())
}

/// `net down <iface>`: zdejmuje `IFF_UP`. Adres zostaje, trasę przez
/// interfejs jądro kasuje.
#[cfg(target_os = "linux")]
pub fn down(iface: &str) -> Result<String, String> {
    if !sys::exists(iface) {
        return Err(format!("{iface}: brak interfejsu"));
    }
    sys::down(iface).map_err(|e| e.to_string())?;
    let mut g = GATEWAY.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_ref().is_some_and(|(i, _)| i == iface) {
        *g = None;
    }
    Ok(format!("{iface} wyłączony"))
}

/// `net up [iface]`: `lo` = 127.0.0.1/8; inny interfejs tylko ten z
/// `KARMAZYN_IP` (nie zgadujemy adresów). Tryb DHCP zwraca `Ok(None)` —
/// dzierżawę bierze wołający (`net dhcp`), bo zapisuje ją w Store.
#[cfg(target_os = "linux")]
pub fn up(iface: Option<&str>) -> Result<Option<String>, String> {
    if iface == Some("lo") {
        sys::set_addr("lo", Ipv4Addr::LOCALHOST, Ipv4Addr::new(255, 0, 0, 0)).map_err(|e| e.to_string())?;
        sys::up("lo").map_err(|e| e.to_string())?;
        return Ok(Some("lo 127.0.0.1/8".into()));
    }
    let cfg = match mode_from_env()? {
        Mode::Dhcp(_) => return Ok(None),
        Mode::Static(c) => c,
        Mode::Off => return Err("brak KARMAZYN_IP (ani KARMAZYN_NET=dhcp) — nie ma adresu do nadania".into()),
    };
    if let Some(i) = iface {
        if i != cfg.iface {
            return Err(format!("{i}: KARMAZYN_IP dotyczy {}", cfg.iface));
        }
    }
    bring_up(&cfg).map(Some)
}

#[cfg(not(target_os = "linux"))]
pub fn status() -> Result<Vec<String>, String> {
    Err("sieć z shella tylko na Linuksie (płyta)".into())
}

#[cfg(not(target_os = "linux"))]
pub fn down(_iface: &str) -> Result<String, String> {
    Err("sieć z shella tylko na Linuksie (płyta)".into())
}

#[cfg(not(target_os = "linux"))]
pub fn up(_iface: Option<&str>) -> Result<Option<String>, String> {
    Err("sieć z shella tylko na Linuksie (płyta)".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cidr_parsing() {
        let (ip, mask, p) = parse_cidr("10.0.2.15/24").unwrap();
        assert_eq!((ip, mask, p), (Ipv4Addr::new(10, 0, 2, 15), Ipv4Addr::new(255, 255, 255, 0), 24));
        assert_eq!(parse_cidr("192.168.1.7/20").unwrap().1, Ipv4Addr::new(255, 255, 240, 0));
        assert_eq!(parse_cidr("10.0.0.1").unwrap().2, 24);
        assert!(parse_cidr("10.0.0.1/33").is_err());
        assert!(parse_cidr("nie-ip/24").is_err());
    }

    #[test]
    fn iface_line() {
        let mut i = IfaceInfo {
            name: "eth0".into(),
            up: true,
            link: true,
            addr: Some((Ipv4Addr::new(10, 0, 2, 15), mask_prefix(Ipv4Addr::new(255, 255, 255, 0)))),
            mac: Some([0x52, 0x54, 0, 0x12, 0x34, 0x56]),
            mtu: Some(1500),
        };
        assert_eq!(
            format_iface(&i, Some(Ipv4Addr::new(10, 0, 2, 2))),
            "net eth0 stan=włączony łącze=tak adres=10.0.2.15/24 gw=10.0.2.2 mac=52:54:00:12:34:56 mtu=1500"
        );
        i.up = false;
        i.link = false;
        i.addr = None;
        i.mac = Some([0; 6]);
        i.mtu = None;
        assert_eq!(format_iface(&i, None), "net eth0 stan=wyłączony łącze=nie adres=brak");
        assert_eq!(mask_prefix(Ipv4Addr::new(255, 0, 0, 0)), 8);
    }
}
