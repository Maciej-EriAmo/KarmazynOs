# Plan — stos sieciowy (DHCP / WiFi / Bluetooth)

**Status:** plan · **Data:** 2026-11-20  
**Zależy od:** istniejąca warstwa TCP/IP (`native/karmazyn_shell/src/net.rs`), `virtio_net` w initramfs, `KARMAZYN_IP/GW` w grub.cfg

---

## Stan wyjściowy

| Co | Gdzie | Stan |
|----|-------|------|
| IPv4 statyczny (lo + eth0) | `net.rs`, `bring_up()` | DONE |
| Sterownik `virtio_net` | `scripts/build_linux_shell.ps1` | DONE |
| Cynober klient (TCP) | `native/karmazyn_cynober` | DONE |
| `db connect / db <KQL>` | `main.rs` | DONE |
| Polecenia zarządzania interfejsami w shellu | `net.rs`, `net_cmd` w `main.rs` | `net` / `net status` / `net down` / `net up` — DONE 2026-12-17 (bramka `qemu_net.ps1`); `net route`, `net ping` — BRAK |
| DHCP | `dhcp.rs`, `net::dhcp` | `KARMAZYN_NET=dhcp`, `net dhcp [iface]`, `net dhcp pokaż`, servitor `dhcp` z odnowieniem po T1 — DONE 2026-12-17 (bramka `qemu_net.ps1 -Dhcp`) |
| WiFi | — | **BRAK** |
| Bluetooth | — | **BRAK** |

---

## Faza 1 — DHCP

**Cel:** `net dhcp [interfejs]` podnosi interfejs przez DHCP. Bez `KARMAZYN_IP` = domyślna próba DHCP.

### Implementacja (Rust, bez zewnętrznych binarek)

Nowy moduł `native/karmazyn_shell/src/dhcp.rs`:
- Gniazdo UDP `SOCK_DGRAM` port 68 → broadcast 255.255.255.255:67
- DHCP Discover → Offer → Request → Ack (uproszczony, RFC 2131)
- Parsowanie oferty: `yiaddr`, opcja 1 (maska), opcja 3 (brama), opcja 51 (dzierżawa)
- Po Ack: wywołanie istniejącego `sys::set_addr` i `sys::default_route` z `net.rs`
- Dzierżawa: atom `dhcp_lease` w bąblu `net` (adres, maska, brama, czas wygaśnięcia)
- Odnowienie: servitor `dhcp` budzi się przed wygaśnięciem (T = czas odnowienia)

**Polecenia shella:**
```
net dhcp              # DHCP na domyślnym interfejsie (KARMAZYN_NET_IF albo eth0)
net dhcp wlan0        # DHCP na konkretnym interfejsie
net up                # statyczny (jak dziś, z KARMAZYN_IP)
net status            # adresy i stan wszystkich interfejsów
net down [iface]      # wyłącz interfejs
```

**QEMU test:** `qemu_net.ps1` — QEMU domyślnie daje DHCP (10.0.2.15/24, gw 10.0.2.2). Wystarczy usunąć `KARMAZYN_IP` z `grub.cfg` i dać `KARMAZYN_NET=dhcp`.

**Bramka:** `qemu_net.ps1` z DHCP (bez statycznego IP), `db connect 10.0.2.2 PORT` działa po DHCP.

**Stan 2026-12-17:** zrobione bez odnowienia. Gniazdo UDP 0.0.0.0:68 z `SO_BINDTODEVICE` i flagą BROADCAST (bez gniazda surowego — slirp odpowiada rozgłoszeniem). Dzierżawa = atom `dhcp` w korzeniu `net` (`iface`, `adres`, `brama`, `dns`, `serwer`, `dzierżawa`, `od`), `net dhcp pokaż`. `net up` przy `KARMAZYN_NET=dhcp` bierze dzierżawę. `KARMAZYN_NET=off` wyłącza sieć mimo `KARMAZYN_IP`. Bramka `qemu_net.ps1 -Dhcp` startuje jądro wprost (`-kernel`/`-initrd`, linia z `grub.cfg` bez `KARMAZYN_IP/GW/DISK`), więc `grub.cfg` płyty się nie zmienia. Odnowienie (2026-12-17): PID 1 trzyma dzierżawę tej sesji; po T1 (opcja 58, bez niej połowa dzierżawy; `KARMAZYN_DHCP_T1` dla bramek) w epoce budzi servitor `dhcp` przez T, tylko gdy śpi. Servitor (ziarno `lua_bin/dhcp.lua`) woła prymityw `karmazyn.net.odnow()`: REQUEST z `ciaddr` unicastem do serwera (RENEWING), bez odpowiedzi albo z NAK — pełna wymiana od DISCOVER. Udane odnowienie grzeje, nieudane nie (servitor zasypia). Wymiana blokuje PID 1 (do kilkunastu sekund, gdy serwer milczy), więc po nieudanej próbie PID 1 nie budzi servitora wcześniej niż po połowie czasu do końca dzierżawy, minimum 60 s (RFC 2131 4.4.5). Po wygaśnięciu adres zostaje (ostrzeżenie w dzienniku). Stara dzierżawa z dysku nie budzi servitora. Zostało: decyzja o domyślnym DHCP bez `KARMAZYN_IP` (niżej).

**DNS (2026-12-28):** nazwy rozwiązuje PID 1 (`dns.rs`, RFC 1035, rekordy A po UDP, łańcuch CNAME), nie libc — płyta nie ma `/etc/resolv.conf` ani `/etc/hosts`. Serwery: atom `resolver` w korzeniu `net` (`net dns serwer <adres[:port]>,…`, `-` usuwa) → `KARMAZYN_DNS` (grub.cfg: `10.0.2.3`, DNS slirp) → `dns=` z dzierżawy. Pamięć podręczna: atomy `s="dns"`, `e=<nazwa>` w bąblu `dns`, dziecku `net`, które nie jest korzeniem — wpis żyje T (odczyt grzeje, nieużywany znika w vacuum), reach go nie trzyma, więc nie idzie do świata na dysku; TTL ogranicza ważność. Używają go `db connect <nazwa>` (pin pod nazwą, `Client::connect_resolved`), `KARMAZYN_NTP=<nazwa>` i `net dns <nazwa>`. Bramka: `qemu_net.ps1` z atrapą `boot/linux/dns_atrapa.py` (A, CNAME z kompresją, NXDOMAIN, `db connect karmin.test`), `qemu_net.ps1 -Dhcp` (serwer z dzierżawy). Bez TCP (odpowiedź z TC = błąd), bez AAAA.

---

## Faza 2 — Polecenia zarządzania interfejsami

Niezależna od DHCP, może być zrobiona wcześniej.

```
net                   # lista interfejsów (nazwa, adres, flagi, stan)
net up <iface>        # podnieś statycznie (z KARMAZYN_IP)
net down <iface>      # wyłącz
net dhcp <iface>      # DHCP
net route             # tablica routingu (SIOCGRTCONF / /proc/net/route)
net ping <host>       # ICMP echo (opcjonalnie)
```

Implementacja: `net.rs` + nowa gałąź `net_cmd()` w `main.rs` (jak `disk_cmd`).

**Stan 2026-12-17:** `net` / `net status`, `net down [iface]`, `net up [iface]` zrobione. Na płycie nie ma `/proc`, więc lista interfejsów idzie z `if_nameindex`, stan z ioctl (`SIOCGIFFLAGS/ADDR/NETMASK/HWADDR/MTU`). `gw=` to trasa domyślna ustawiona przez ten shell (jądro kasuje ją razem z `down`) — nie odczyt tablicy routingu. `net up` nadaje tylko adres z `KARMAZYN_IP` (albo `lo`), nie zgaduje. `up`/`down` działają tylko w PID 1. Zostało: `net route` (netlink `RTM_GETROUTE`, bo bez `/proc`), `net ping`.

---

## Faza 3 — WiFi

### Cel QEMU
`mac80211_hwsim` tworzy wirtualne interfejsy `wlan0`/`wlan1`. Pozwala testować stos bez sprzętu.

**Budowa:**
- Dorzucić `mac80211`, `mac80211_hwsim`, `cfg80211` do extraktu modułów w `extract_virt_kernel.py`
- Te moduły są w `linux-virt-dev` / `linux-virt` Alpine (sprawdzić wersję)
- Po załadowaniu: `wlan0` pojawia się w interfejsach

### WPA/WPA2 — servitor `wifi`
Zamiast osobnego `wpa_supplicant` (binarka, 300 KB+) — servitor Lua z wywołaniami systemowymi przez Rust:

Nowe API w Rusta (dostępne dla servitora przez nowe `karmazyn.net.*` bindingi):
- `karmazyn.net.wifi_scan()` → lista SSID/BSSID/sygnał jako tabela Lua
- `karmazyn.net.wifi_connect(ssid, psk)` → inicjuje 4-way handshake
- `karmazyn.net.wifi_status()` → stan połączenia

Warstwa kernela: `nl80211` (netlink) albo `SIOCGIWSCAN`/`SIOCSIWESSID` (starsze ioctl, prostsze do implementacji w musl).

**Polecenia shella:**
```
wifi scan             # lista sieci
wifi connect <ssid> <hasło>   # połącz
wifi status           # stan + sygnał
wifi down             # rozłącz
```

**Profil WiFi** jako atom w Store:
- Bąbel `wifi`, atom `profil` (E=`wifi_profil`): SSID, PSK (zaszyfrowany kluczem sesji?), autoconnect
- Servitor `wifi` przy starcie: odczytuje profil, próbuje autoconnect

**Firmware WiFi:** moduły z `linux-virt` nie potrzebują firmware. Prawdziwy sprzęt (Intel, Realtek, MediaTek) potrzebuje blobów z `linux-firmware` — to osobna decyzja (budspace na initramfs +20–100 MB).

**Bramka:** `qemu_net.ps1` z `mac80211_hwsim` — `wifi scan` widzi wirtualne sieci, `wifi connect` daje adres, `db connect` działa przez wlan0.

---

## Faza 4 — Bluetooth

### Cel QEMU
QEMU emuluje BT przez USB (`-device usb-bt-ull`). Alternatywa: `btusb` z adapterem USB passthrough.

**Moduły jądra:** `bluetooth`, `btusb`, `rfcomm`, `l2cap`, `hci_vhci` (do testów).

### Architektura
Bez BlueZ (za duże, wymaga D-Bus). Własna implementacja przez HCI socket (`AF_BLUETOOTH`, `BTPROTO_HCI`):

Nowy crate `native/karmazyn_bluetooth` (lub moduł w shellu):
- HCI commands/events przez surowy socket
- `bt scan` → Inquiry + Remote Name Request → lista urządzeń
- `bt pair <addr>` → SSP/Legacy pairing (PIN)
- `bt connect <addr> <profil>` → profil SPP (seria RF) albo PAN (sieć IP przez BT)

**Profil PAN (BT networking):**
- `bnep0` pojawia się jako interfejs sieciowy
- Faza 1 DHCP działa przez `bnep0` tak samo jak przez `eth0`
- BT jako ścieżka sieciowa (tethering z telefonem)

**Polecenia shella:**
```
bt scan               # skanuj (Inquiry)
bt status             # stan adaptera
bt pair <addr>        # parowanie
bt connect <addr>     # połącz (SPP albo PAN)
bt down               # wyłącz adapter
```

**Bramka:** QEMU z `usb-bt-ull`, dwa procesy QEMU z `hci_vhci` → parowanie między nimi, `bnep0` z adresem.

---

## Kolejność sesji

| Sesja | Faza | Bramka |
|-------|------|--------|
| 1 | Faza 2: `net` polecenia (bez DHCP) | `net` widzi `lo`+`eth0`, `net status` działa |
| 1–2 | Faza 1: DHCP | `qemu_net.ps1` z DHCP, Cynober działa |
| 2–3 | Faza 3: WiFi (QEMU `mac80211_hwsim`) | `wifi scan`, `wifi connect`, Cynober przez wlan0 |
| 3–4 | Faza 4: Bluetooth PAN | `bt scan`, parowanie, `bnep0` z DHCP |

---

## Otwarte decyzje

- **Firmware WiFi na prawdziwym sprzęcie:** osobna decyzja o initramfs +size i chipset
- **WPA3:** `nl80211` + SAE vs starsze ioctl; warto podjąć zanim kod WPA2 wyrośnie
- **Bluetooth a bezpieczeństwo:** pairing zapisany w Store, ale bez HSS = brak szyfrowania treści
- **`KARMAZYN_NET=dhcp` vs `KARMAZYN_IP` w grub.cfg:** czy DHCP jest domyślne gdy nie ma IP?
