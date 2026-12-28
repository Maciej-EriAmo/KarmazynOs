# SESSION_CONTINUE — KarmazynOs (kontynuacja)

**Data:** 2026-12-28  
**Repo Os:** `main` @ **`2993c2f`** (stos #147–#153 połączony; otwarty PR #154 — A2a edytora, CI zielone)  
**DBase:** `master` @ **`87916bd`** (serwer 9.0.0)  
**Karmin_Ae:** `main` @ **`5200869`** (listener, podpisane odpowiedzi) · **model_Ai_breit:** `master` @ **`ce1f4a0`** (`holon_backend.py`)  
**Mapa drogowa:** [`ROADMAP.md`](ROADMAP.md)  
**Kanon:** [`KANON.md`](KANON.md) — jądro Linuksa jest nośnikiem (proces, sterowniki). System plików to bąble i atomy w KAFD. Sieć to Cynober-Secure-1.3/HSL do Karmin_DB.

**Zasada konstrukcji (2026-11-02):** tylko jądro jest z Linuksa. Element systemu jest bąblem i atomami w Store, a jego życiem rządzi T×reach. Plik, katalog, proces potomny, sygnał, kod wyjścia, ścieżka XDG to szczegóły nośnika — nie model i nie to, co widać w UI. Budowa zgodna z Linuksem jest błędem konstrukcyjnym. Przemianowanie nie jest naprawą.

**Słownik:** to, co w Linuksie byłoby demonem albo usługą, to **servitor** (polecenie `servitor`, korzeń `servitory`). HSS też jest servitorem w gościu (faza 3).

---

## Stan płyty `out/KarmazynOS.iso` (`scripts/build_linux_shell.ps1`)

| Obszar | Stan |
|--------|------|
| Konsola | ekran VGA (tty1) + serial (ttyS0) naraz, `KARMAZYN_CONSOLE=auto\|vga\|serial\|none`; na tty1 font `Lat2-Terminus16` (kbd-misc 2.8.0, GPL-2.0+, `/font` w initramfs, `KARMAZYN_FONT`) z polskimi literami |
| Dysk | pusty dysk dostaje sam ext3 z dziennikiem JBD2 (`ext2.rs`, rozmiar jak `mke2fs`; po twardym wyłączeniu `recovery complete`, bez `mounting unchecked fs`), inny tylko `disk format`; po zapisie świata `syncfs` (chroni też dyski ext2 sprzed dziennika) |
| Trwałość | Store = świat DBase `karmazyn_store_v1.4_kafx` w `/data/cynober/worlds/`: migawka `karmazyn.kafd` (KAFD w KAFX) + dziennik zmian `karmazyn.kafs` (ramki KAFS w KX1, `WorldLog` w `karmazyn_kafd`). Autosync dopisuje tylko zmienione dokumenty (bez T); `sync` i próg (dziennik > migawka, min. 256 KiB) = pełna migawka i pusty dziennik. Świat nieczytelny = zapis wstrzymany. `disk` pokazuje `dziennik=` |
| Klucz i ochrona | `master.key` pod hasłem (KWK1, pytanie na konsoli przy starcie; 3 złe = świat zamknięty, zapis wstrzymany, `odblokuj`); świat KAFX szyfrowany AES-GCM, dziennik `.kafs` z łańcuchem SHA-256; odpowiedzi agenta tylko z ważnym podpisem; osłabiające zmienne z linii jądra: jedna lista `WEAKENERS` (`security.rs`), domyślnie `[WARN] ochrona`, z `KARMAZYN_SECURITY=strict` zdejmowane ze środowiska przed pierwszym odczytem (nieznana wartość = ścisły); polecenie `ochrona`. Polityka: [`SECURITY_POLICY.md`](SECURITY_POLICY.md) |
| KAFD natywnie | `native/karmazyn_kafd`: v2.0/v2.1/KTIX/v1-odczyt, KAFS, dziennik, compact, KAFX/KX1, świat DBase (`world`, cecha `substrate`), `WorldLog` — bajt w bajt z Pythonem |
| Sieć | `KARMAZYN_IP` / `KARMAZYN_GW` (grub.cfg: QEMU, host = 10.0.2.2) albo `KARMAZYN_NET=dhcp` (`dhcp.rs`: dzierżawa = atom `dhcp` w korzeniu `net`, odnowienie po T1 przez servitor `dhcp`), `KARMAZYN_NET=off`; virtio_net; polecenia `net` / `net status` / `net down` / `net up` / `net dhcp [iface\|pokaż]` (bez `/proc`: `if_nameindex` + ioctl); DNS: własny resolver PID 1 (`dns.rs`), serwery z atomu `resolver` (`net dns serwer`) → `KARMAZYN_DNS` (grub.cfg `10.0.2.3`) → dzierżawa, pamięć = atomy w bąblu `dns` (bez reach, żyją T), `net dns <nazwa>`, `db connect <nazwa>`, `KARMAZYN_NTP=<nazwa>`; `KARM_PSK`, `KARM_HSS_PROFILE` i `server_pk` z aktywnego profilu w `/data/cynober/client.json` (obok `master.key`); brak pliku = ECDH, `proto` = HSS proto |
| Karmin_DB | `native/karmazyn_cynober`: **Cynober-Secure-1.3** — serwer podpisuje transkrypt kluczem Ed25519 węzła, klient go przypina (`/data/cynober/znane_wezly.json`); klucz węzła `/data/cynober/node_key.kafx` (bez dysku: do końca sesji). ECDH, HSS `proto`/`standard`/`production`, HSL-1.1, PSK, QKD, media przez ramki KAFS (`put_media`/`get_media` w bibliotece). Shell: `db connect` (nieznany serwer: pytanie o odcisk na terminalu, bez terminala odmowa) / `db <KarminQL>` / `db info` (kafs=, odcisk, źródło zaufania) / `db kim` / `db znane` / `db zapomnij` / `db close` — poleceń mediów w shellu jeszcze nie ma. Spec: `DBase/docs/CYNOBER_IDENTITY.md` |
| Agent | `agent pytaj / czytaj / status / czyść` (`agent.rs`): bąbel `km_<id>` w Karmin_DB przez otwarty `db`; stan lokalny w bąblu `agent` Store. Szyna we wspólnym świecie `karmin_ae` (`KARMAZYN_AGENT_WORLD` / `KM_WORLD`; bez świata każde połączenie ma własny magazyn). Listener na hoście: `karmazyn_listener.py` w repo Karmin_Ae. LLM: `holon_llm` (konfiguracja: Ollama `gemma3:4b` — na tej maszynie niezainstalowana) albo model Most z `model_Ai_breit` (`holon_backend.py --listen`). Bramka `qemu_agent.ps1` (mock LLM) |
| Narzędzia | bąbel kodu: etykieta = nazwa, źródło w atomie `src` (E=`lua`), bąbel jest korzeniem. `tool <etykieta>`, `require` po `code.link` albo w górę rodziców, `nano`/`edit` na źródle. `lua_bin/` jest ziarnem wchłanianym przez PID 1 |
| Program na fs | `edit <katalog>/<plik>` zapisuje plik w bąblu `fs` (katalog = bąbel, plik = atom). `run <katalog>/<plik>` uruchamia rodzaj `lua` w tym samym Store. Z `/dev/vda` wraca ze światem (KAFX); jawna kopia w `/data/fs` tylko z `KARMAZYN_FS_MIRROR=1`, stare kopie usuwa `disk fs-clean`. Bez dysku (`qemu_serial`) plik żyje do wyłączenia |
| Epoki | PID 1 ma zegar epok: `KARMAZYN_TICK_MS=2000` w `grub.cfg` (0 = tylko `tick`/`settle`; na hoście domyślnie wyłączony). Epoka = tick Store + epoka sesji Lua + krok servitorów. Wejście czyta wątek, jedna linia na żądanie (`edit`, `nano` mają klawiaturę dla siebie). Linia startowa `epoki — co 2000 ms` |
| Servitory | bąbel kodu w gościu Lua, nie proces. `servitor up <etykieta>` wiąże `src` z korzeniem `servitory` (reach = czy) i daje T_INIT; `servitor down` odpina. Krok w epoce, gdy `src` HOT/WARM (T = kiedy). Chunk zwraca `true` = pracował (grzeje), nic = bezczynny (stygnie, zasypia), `false` = skończył (poza zasięgiem); błąd nie grzeje. `karmazyn.code.wake(etykieta)` budzi przez T. Krok nie czyta klawiatury. Zdarzenie nośnika budzi przez T (`servitor::wake_if_asleep`); prymityw nośnika dla gościa = `Evaluator::host_fn` (`karmazyn.<tbl>.<nazwa>()`, bez argumentów), np. `karmazyn.net.odnow()` dla servitora `dhcp` (ziarno `lua_bin/dhcp.lua`) |
| Dziennik | `dziennik [n]`: wpisy startu, poleceń i servitorów to atomy (E=`dziennik`) w korzeniu `dziennik`; ponad 200 odpięte i zbierane przez vacuum; nie budzą autosync, na dysk idą z najbliższym zapisem świata. Tylko PID 1 i tryb interaktywny (batch na hoście liczy id od zera) |
| Czas | `czas`: stempel jako atom `stempel` w korzeniu `czas`, w świecie KAFD; cofnięty zegar = ostrzeżenie; opcjonalne SNTP przez `KARMAZYN_NTP=host[:port]` (odrzuca kiss-o'-death). Drugi rozruch zapisuje dysk raz: nowy stempel |

## Bramki / testy

```powershell
cd C:\Users\drwis\KarmazynOs
.\scripts\build_linux_shell.ps1          # płyta (toolchain GNU wybiera sam, pobiera jądro i font)
.\boot\linux\qemu_serial.ps1             # shell, Lisp, Lua, limit instrukcji
.\boot\linux\qemu_disk.ps1               # dysk z dziennikiem, świat przez restart, dziennik zmian KAFS, servitor, stempel, zegar epok
.\boot\linux\qemu_vga.ps1                # ekran + serial, font Lat2, pangram; zrzut out\karmazyn-vga.png (obejrzeć)
.\boot\linux\qemu_net.ps1                # sieć + db do żywego cynober_server.py (kafs=true); net / down / up
.\boot\linux\qemu_net.ps1 -Dhcp          # jądro wprost, KARMAZYN_NET=dhcp, odnowienie (KARMAZYN_DHCP_T1=6), @wait
.\boot\linux\qemu_security.ps1           # tryb zwykły / ścisły / nieznany = ścisły, te same osłabienia
.\boot\linux\qemu_audio.ps1              # virtio-sound → WAV: dzwiek sinus 440 Hz z płyty; bez karty czytelny błąd
.\boot\linux\qemu_audio.ps1 -Radio       # radio graj: atrapa DNS + stacja HTTP/ICY z MP3 440 Hz → WAV, tytuł ICY
.\boot\linux\qemu_agent.ps1              # agent pytaj/czytaj ↔ Karmin_DB ↔ listener Karmin_Ae (mock LLM); -Forger = podróbka odrzucona
.\native\stage2_verify.ps1               # bramka shella (bąble po @etykiecie)
python native\karmazyn_kafd\cross\cross_check.py      # KAFD/KAFX/świat/WorldLog vs DBase
python native\karmazyn_cynober\cross\live_check.py    # klient vs żywy serwer DBase (w tym proto i media)
```

Skrypty `.ps1` uruchamiać z PowerShella, nie przez `pwsh` z Git Basha (tam `link` z coreutils psuje wybór toolchainu). **Ostatnie przebiegi (2026-12-17):** na płycie z `c6c51f4` pełny zestaw QEMU zielony. Potem po każdym PR przebudowa i bramki, których zmiana dotyczyła; ostatnio po `fef7a95` (#139): `qemu_disk`, `qemu_net`, `qemu_agent`, `qemu_serial`, `qemu_security` — PASS. `qemu_vga` i `stage2_verify.ps1` ostatnio zielone po #138, `qemu_net -Dhcp` i `qemu_agent -Forger` po #136 (przed #138/#139). `cross_check.py` i `live_check.py` nie były powtarzane.

**Testy Pythona:** `python -m unittest discover -s testy` — 98/100; 2 błędy w `test_phi_composition` (`prawo jest w native/karmazyn_substrate`) są starsze niż ta sesja. DBase: `python -m pytest tests` — 551 przechodzi, czerwony tylko `test_nested_tick_is_noop` (stary); `tests/__init__.py` daje świeży `CYNOBER_DATA_HOME` (suite nie pisze już do `%LOCALAPPDATA%\Cynober`).

**CI (`.github/workflows/gate.yml`, `actions/checkout` i `setup-python` v7 — Node 24):** `cargo test` dla slab, substrate, lisp, kafd (`--features substrate`), cynober, shell, kcc, dzwiek + build kentry (z katalogu `boot/kentry`). Bez QEMU, bez `cross_check.py` i `live_check.py` (potrzebują DBase).

---

## Sesja 2026-12-28 — DNS (T1)

- Gałąź `feat/dns`: nazwy rozwiązuje PID 1 (`native/karmazyn_shell/src/dns.rs`, RFC 1035, A po UDP, CNAME, NXDOMAIN; parser bez `unsafe`, z limitem skoków kompresji, test przekłamań). Serwery: atom `resolver` w korzeniu `net` → `KARMAZYN_DNS` → `dns=` dzierżawy. Pamięć podręczna = atomy w bąblu `dns` (dziecko `net`, nie korzeń): żyją T, nie idą na dysk, TTL ogranicza. `Client::connect_resolved` w `karmazyn_cynober` (pin pod nazwą). `grub.cfg`: `KARMAZYN_DNS=10.0.2.3`. Atrapa `boot/linux/dns_atrapa.py`.
- Zielone na płycie z tej gałęzi: `qemu_net` (KARMAZYN_DNS, serwer w świecie, A, CNAME, pamięć, NXDOMAIN, `db connect karmin.test`), `qemu_net -Dhcp` (serwer z dzierżawy), `qemu_disk`, `qemu_serial`; `cargo test` shell (55) i cynober.
- Odblokowane: R1 radia (HTTP/ICY po nazwie stacji).

**R1 radia** (gałąź `feat/radio-r1`, na `feat/dns`): crate `native/karmazyn_radio` (HTTP/1.1, przekierowania, chunked, ICY, limity na danych serwera, test losowych danych), `Mp3::z_czytnika` w `karmazyn_dzwiek`, polecenie `radio` w shellu (stacje = atomy w korzeniu `radio`). Bramka `qemu_audio.ps1 -Radio` → `QEMU_AUDIO_RADIO_OK` (pierwszy przebieg: 7,0 s tonu 439,8–440,0 Hz, tytuł `Ton 440 Hz`). Regresja na tej płycie: `qemu_audio`, `qemu_disk`, `qemu_serial`, `qemu_net` — PASS. CI: `cargo test` dla `karmazyn_radio`.

**Katalog stacji** (gałąź `feat/radio-katalog`, na `feat/radio-r1`): `radio szukaj <tekst>` z Radio-Browser jak w Radiozaurze, wyniki `w1…` jako atomy w korzeniu `radio:wyniki`, `radio graj w<nr>`, `radio dodaj <nazwa> w<nr>`, `radio katalog <host[:port]|->`. Na hoście z prawdziwym katalogiem: 20 stacji. Bramka `qemu_audio.ps1 -Radio` (atrapa katalogu: 1 wynik, 2 pominięte, `radio graj w1` gra 440 Hz) → `QEMU_AUDIO_RADIO_OK`; `qemu_serial`, `qemu_disk` PASS; shell 60 testów, radio 14 + gniazdo.

**Playlisty i głośność** (gałąź `feat/radio-r2`, na `feat/radio-katalog`): `radio graj` rozwija M3U/PLS, `radio glosnosc [0–100|+N|-N]` (atom `:glosnosc`, na żywo, krzywa sześcienna). Fuzz znalazł panikę (cięcie UTF-8 w parserze PLS) — naprawiona przed wpięciem. Bramka `qemu_audio.ps1 -Radio`: PLS (https pominięty, 404, strumień) gra „z playlisty”, szczyt po `glosnosc 50`→`+10` = 0,216 szczytu przy 100 (460/2134) → `QEMU_AUDIO_RADIO_OK`; `qemu_audio`, `qemu_serial` PASS; dzwiek 26, radio 18 + gniazdo, shell 60.

**Przegląd zgodności z KANON („praca na bąblach”)** — na tej samej gałęzi: stan grania/tytuł ICY → atomy `grane`/`tytul` w `dzwiek:radio` (usunięte `App::radio`); głośność czytana z atomu przez odtwarzacz (`Glosnosc::z`, bez kopii w wątku); lustra katalogu → atom T w bąblu `lustra` (bez `static`); ustawienia → korzeń `radio:ustawienia`, stacje rozpoznawane po rodzaju atomu; odczyt z polecenia grzeje (`heat`), próbkowanie nośnika nie; odczyt pamięci DNS bez skutków ubocznych. Zostaje świadomie: TTL DNS (zegar protokołu obok T), `KARMAZYN_DNS` czytane z linii jądra jak `KARMAZYN_IP`, liczniki `Stan` odtwarzacza w wątku (D3), `dhcp::SESSION` (sprzed sesji). Zielone: `qemu_audio -Radio` (głośność przez atom: 460/2134), `qemu_audio`, `qemu_disk`, `qemu_net`, `qemu_serial`; shell 64.

**Servitor `radio`** (gałąź `feat/radio-servitor`, na `feat/radio-r2`): zamiar = atom `graj` w `radio:ustawienia`, wznawianie po zerwaniu przez T (`karmazyn.radio.wznow()`, ziarno `lua_bin/radio.lua`), odstęp 0–60 s, do 10 prób, `radio wznow`. `App::dzwiek` jest `Rc`, bo prymityw podmienia uchwyt. Przy końcu urwanego strumienia virtio-snd daje `DRAIN: I/O error` (niedopełnienie) — powodem wznowienia jest koniec źródła, nie ten błąd. Zielone: `qemu_audio -Radio` (wznowione po ok. 5 s), `qemu_audio`, `qemu_disk`, `qemu_serial`, `qemu_net`, `qemu_net -Dhcp`; shell 65.

**Stacje domyślne w Karmin_DB** (decyzja użytkownika 2026-12-28; gałąź `feat/radio-domyslne`, na `feat/radio-servitor`): bąble `radio_<nazwa>` (`typ = "radio_stacja"`) w świecie `karmin_radio`; `radio domyslne` → `radio:wyniki`, `radio udostepnij`, `radio baza`. Na hoście z żywym `cynober_server.py` i na płycie (`qemu_net.ps1`) PASS; `qemu_serial`, `qemu_audio -Radio` PASS; shell 68. Do zrobienia poza repo: zasiać trzy stacje Radiozaura w produkcyjnym Karmin_DB (lista w planie §6 pkt 3).

**A1 AstraEdit** (gałąź `feat/astra-a1`, na `feat/radio-domyslne`): crate `native/karmazyn_astra` (klawisze, bufor, widok jako siatka komórek — szew do grafiki, edytor); `editor.rs` w shellu = skóra terminala. Testy przeniesione, wyjście ANSI bajt w bajt (bramka `qemu_disk` sprawdza przyrostowe rysowanie `edit`). Zielone: astra 8, shell 63, `qemu_disk`, `qemu_serial`, `qemu_vga` (zrzut obejrzany). CI: `cargo test` astra. Skóra Lua `radio` (R2) czeka na decyzję o prymitywach z argumentami (polityka §5 pkt 5).

Stos #147–#153 połączony z `main` 2026-12-28 (CI zielone na każdym).

**A2a AstraEdit** (gałąź `feat/astra-a2`): składnia Lua/Lisp/`.ksh`, numery linii, para nawiasu, auto-wcięcie, komentarz linii (^_), ^F/^N/F3 szukaj, ^G linia. Zielone: astra 17, shell 63, `qemu_disk` (regex przyrostowego rysowania z kolorami), `qemu_serial`, `qemu_vga`. Uwaga: PowerShell 7 wycina SGR z przekierowanego wyjścia — w logu bramki nie widać kolorów, a regex bramki działa na surowym tekście z serialu. Dalej A2b: zamiana, uzupełnianie słów.

## Sesja 2026-12-21 — Radiozaur i AstraEdit

Plan: [`RADIOZAUR_ASTRAEDIT.md`](RADIOZAUR_ASTRAEDIT.md) (ROADMAP N5).

- **#142** `native/karmazyn_dzwiek`: ramka PCM = atom w bąblu-korzeniu `dzwiek:<nazwa>`, sinus, WAV, `waveOut` hosta, narzędzie `dzwiek`.
- **#143** D2: wyjście ALSA przez ioctl (bez libasound), moduły `snd`/`snd-timer`/`snd-pcm`/`virtio_snd` w płycie, polecenie shella `dzwiek`, bramka `qemu_audio.ps1`.
- **D3** (gałąź `feat/dzwiek-d3`), decyzje użytkownika: atom dźwięku = 1 s (na urządzenie porcje 20 ms) i **świat bez nieosiągalnych**: `Store::reachable` / `export_snapshot_reachable` w substracie, KAFD (`save_store`, `WorldLog::save`, `compact`) zapisuje tylko atomy osiągalne. Atom bez wiązania w korzeniu nie przeżywa już restartu (bramka `qemu_disk`: `wolny poza światem`; atom `trwaly` związany w `@trwale`). `dzwiek sinus` gra w tle (`Odtwarzacz::graj_w_tle`), `dzwiek stop`, `dzwiek` = stan. Zielone: `qemu_audio` (440 Hz 1,50 s i 880 Hz ucięte stopem), `qemu_disk`, `qemu_serial`, `stage2_verify`, `cross_check.py` (przykład `kafd_cross.rs`: katalog `bin` jako korzeń, jak `vfs`).

---

## Domknięte w sesji 2026-12-17

Każda zmiana na osobnej gałęzi z PR, przejrzana i połączona:

- **#132** ten plik po audycie; pełny przebieg QEMU zielony.
- **#133** `net` / `net status` / `net down` / `net up` (faza 2 planu sieci); `gw=` to trasa ustawiona przez shell.
- **#134** klient DHCP: `KARMAZYN_NET=dhcp`, `net dhcp [iface|pokaż]`, dzierżawa = atom `dhcp` w korzeniu `net`; bramka `qemu_net.ps1 -Dhcp` (jądro wprost, `grub.cfg` bez zmian). Przy okazji: sprawdzenie `EEXIST` trasy domyślnej nigdy nie działało (opakowany błąd gubił kod).
- **#135** servitor `dhcp`: po T1 PID 1 budzi go przez T; krok woła `karmazyn.net.odnow()` (REQUEST RENEWING, bez odpowiedzi → DISCOVER); po nieudanej próbie odstęp RFC 2131 (połowa czasu do końca, min. 60 s), bo wymiana blokuje PID 1. `Evaluator::host_fn` w `karmazyn_lua`.
- **#136** polityka bezpieczeństwa systemu [`SECURITY_POLICY.md`](SECURITY_POLICY.md) (model zagrożeń, zasady Z1–Z7, reguły dla zmian) i tryb ścisły `KARMAZYN_SECURITY=strict` (`security.rs`, bramka `qemu_security.ps1`); nowe osłabienia: `CYNOBER_SERVER_PK`, `KARM_PSK`, `KARM_QKD_SEED`, `KARMAZYN_LUA_BUDGET=0`, `KARMAZYN_LUA_MEM_MB=0`. Na GitHubie włączone private vulnerability reporting.
- **#137** CI na Node 24 (`checkout`, `setup-python` v7).
- **#138**, **#139** PID 1 nie pisze do środowiska po starcie wątków konsoli: `KARMAZYN_TTY` → flaga `karmazyn_lua::set_console_tty`; `CYNOBER_DATA_HOME` → `karmazyn_kafd::cipher::set_data_home` (cynober deleguje `data_home` do kafd); `KARMAZYN_PASSPHRASE` zdejmowane w `klucz::capture_env_passphrase` zaraz po `security::apply`.

## Domknięte w sesji 2026-12-11 — audyt bezpieczeństwa

Każda poprawka na osobnej gałęzi z PR, wszystkie połączone z `main`:

- **#118** Lua tylko jako tekst (bez bajtkodu — RCE w PID 1), limit sterty 64 MiB, KAFS bez alokacji z nagłówka, `guarded` z `catch_unwind`.
- **#119** jawna kopia `/data/fs` tylko z `KARMAZYN_FS_MIRROR=1`; `disk fs-clean`.
- **#120** zaszyfrowany świat odrzuca jawny KAFD i jawne ramki KAFS; XOR tylko z `KARMAZYN_KAFD_LEGACY_XOR=1`.
- **#121** `master.key` płyty pod hasłem (KWK1: Argon2id + AES-GCM), polecenie `odblokuj`; koszt Argon2 z dysku ≤ 64 MiB.
- **#122** `client.json` (PSK) pieczętowany do `client.kafx` po odblokowaniu.
- **#123** handshake Cynober ≤ 1 MiB przed uwierzytelnieniem, brak jawnego HSL w 1.3, pliki tymczasowe 0600, linia `[WARN] ochrona` dla osłabiających zmiennych z linii jądra.
- **#124** agent: `safe()` na wyjściu (bez ANSI/OSC), id wiadomości 128 bitów.
- **#125** wejścia budowy przypięte SHA-256 (podpisy Alpine sprawdzane), v3.24 zamiast `latest-stable`.
- **#126** jądro płyty 6.18.67; `holo_hsl.ko` przebudowany pod nowy vermagic.
- **#127** płyta pakuje tylko śledzone `lua_bin/*.lua` + `scripts/check_initramfs.py` (lista + wzorce sekretów). Lokalny token PyPI trafiał do lokalnych ISO — **do unieważnienia na pypi.org (poza repo)**.
- **#128** `dist/prefix` poza git.
- **#129** launchery `.cmd`/`.bat` z CRLF (`.gitattributes`).
- **#130** łańcuch SHA-256 ramek `.kafs` od generacji migawki (`log_gen` w META KAFX) + pieczęć `@seal`; błąd zapisu przyrostowego wymusza pełny zapis. Granica: podmiana całego dysku i obcięcie ostatnich zapisów wymagają licznika poza dyskiem.
- **#131** (+ Karmin_Ae #4) odpowiedź agenta podpisana Ed25519 kluczem węzła listenera; płyta weryfikuje wobec przypiętego serwera albo `KARMAZYN_AGENT_NODE` (to drugie w `[WARN] ochrona`). Bramka negatywna `qemu_agent.ps1 -Forger`.

Nieaudytowane: `holo/holoPhiHss.c`, `holo_lsm.c` (netlink), serwer DBase, `toolchain/kcc`.

## Domknięte w sesji 2026-12-05

1. **Cynober-Secure-1.3 — tożsamość węzła i podpisany handshake.** W 1.2 bez `KARM_PSK` nikt nie był uwierzytelniony (anonimowy ECDH/HSS = MITM; commit Φ² w HSL nieweryfikowany; caps jawne → wycięcie `hss`). Teraz klucz Ed25519 węzła, podpisy nad transkryptem fazy 0–1, klucz sesji z HKDF(PSK, KEM, transkrypt), pinning serwera. Spec `DBase/docs/CYNOBER_IDENTITY.md`.
   - DBase PR #1 (`5074d7b`): `karmazyn_identity.py`, `cynober_rpc`, klienci Python, `peers.json` z `KLUCZ`, `TOŻSAMOŚĆ WĘZŁA`, `CYNOBER_CLIENT_AUTH`, testy `test_identity_13.py`.
   - Os PR #111 (`da59622`): `karmazyn_cynober/src/identity.rs` (KAFX i rejestr bajt w bajt z DBase), `Client::connect_with(&Trust)`, shell `db kim/znane/zapomnij`, bramka `qemu_net.ps1`.
   - Klient 1.2 nie połączy się z serwerem 1.3 (serwer mówi pierwszy) — stare obrazy płyty trzeba przebudować.
2. **Raport bezpieczeństwa crimson (`extras/`)** — issue #113 (zamknięte). Punkty 3–4 (ECDH) naprawione wcześniej w `913ee11`; punkty 1–2 w PR #112 (`6f3ff65`): crimson-1.4, tag HMAC kluczem z `_p2s` nad transkryptem zamiast commitmentu z jawnych pól, test `testy/test_crimson_auth.py`. Raport poza repo: `C:\Users\drwis\security-reports\`.
3. **Agent Karmin_Ae** zacommitowany — PR #114 (`d9472d9`). Test end to end na płycie znalazł trzy błędy szyny, naprawione razem z bramką `qemu_agent.ps1`:
   - płyta i listener się nie widziały: bez `WYBIERZ ŚWIAT` każde połączenie ma efemeryczny magazyn; teraz wspólny świat `karmin_ae`, wybierany osobnym zapytaniem (serwer nie przyjmuje go jako linii skryptu);
   - `agent czytaj` czytał stan zapytania zamiast pola bąbla z `data`;
   - listener szukał wierszy w `results`, a są w `results[].rows`.
   Obie strony zdejmują escapowanie cudzysłowów, które KarminQL zapisuje dosłownie. Płyta: PR #116 (`7372111`); listener: Karmin_Ae PR #3 (`63e1482`).
4. **Plan stosu sieciowego** `Documents/net_stack_plan.md` zacommitowany (PR #115).
5. **Pierwsze użycie modelu Most poza testami.** Szyna agenta z prawdziwym modelem neuronowym zamiast mocka: `most_seed0.pt` (3 287 684 param., bajtowy, WikiText-2) z `model_Ai_breit/runs/20261006_080933_lm_medium_wikitext_holdout`. Płyta → Karmin_DB → listener → Most → płyta; odpowiedź na płycie znak w znak z generacją (400 znaków, ~3,5 s na CPU), widoczny stan pośredni „przetwarza”. Model nie jest uczony na instrukcjach — pisze tekst w stylu Wikipedii, więc to test szyny, nie jakości odpowiedzi. Adapter: `model_Ai_breit/holon_backend.py` (PR #1 tamtego repo): `MostChat`, `register_with_holon()`, CLI `python holon_backend.py "tekst"` i `--listen`.

## Domknięte w sesji 2026-11-20

1. **Plan stosu sieciowego** `Documents/net_stack_plan.md` — DHCP, WiFi (`mac80211_hwsim`), Bluetooth PAN; kolejność sesji, decyzje.
2. **Interfejs agenta Karmin_Ae (implementacja bazowa):**
   - `native/karmazyn_shell/src/agent.rs` — polecenia `agent pytaj / czytaj / status / czyść`; szyna wiadomości = bąbel `km_<id>` w Karmin_DB przez Cynober
   - `native/karmazyn_shell/Cargo.toml` — dodano `serde_json = "1"`
   - `native/karmazyn_shell/src/main.rs` — `mod agent` + dispatch `agent ...`
   - `Karmin_Ae/karmazyn_listener.py` — listener Python: łączy przez `CynoberClient`, co 3 s poll, przetwarza przez Holon LLM, zapisuje odpowiedź
   - Build czysty (GNU toolchain), testy QEMU jeszcze nie przeprowadzone

## Domknięte w tej sesji (2026-11-02)

1. **Servitory, dziennik i stempel czasu z prawa substratu.** Pierwsza wersja (katalogi usług à la runit/s6, procesy potomne, sygnały, plik dziennika z rotacją, `clock.stamp` w `$HOME/.local/share`) była konstrukcją Linuksa — cofnięta trzema revertami i zbudowana od nowa (`841c913`, nazwa `f814194`).
2. **Zegar epok PID 1 i grzanie tylko pracą** (`4b62776`). Krok na każde zdarzenie odrzucony: omijałby T = kiedy. Zdarzenie działa przez T (`code.wake`).
3. **HSS jako servitor w gościu** — decyzja w mapie fazy 3 (`6005371`); nazewnictwo servitorów w planie startu (`cf50ddf`).
4. **Dysk:** `syncfs` po zapisie świata (`3e2b8af`) i dziennik JBD2 w formaterze (`d400fed`).
5. **Przyrostowy zapis świata** przez dziennik KAFS (`5b83fc8`).
6. **Polskie litery na VGA** (`060981a`).
7. **Klient Cynober:** HSS `proto` i media przez KAFS (`23ffc1b`).
8. **CI:** krok kentry padał od 2026-10-29 (cargo czyta `.cargo/config.toml` z katalogu wywołania) — naprawione (`8c49e6d`); testy kafd i cynober w gate (`6075447`, `590c4ba`).
9. **Plan obserwatorów** ([obserwatorzy.md](obserwatorzy.md), `fb84e59`…`604498c`): użytkownik / obserwator / superobserwator, założenia przyjęte; tryb nadzwyczajny jako działanie warunkowe przestrzeni Φ (reach + `max_age`), nie flaga.
10. **Jedynym prawem T×reach jest crate `native/karmazyn_substrate`** (`f0a5281`). Pythonowy `Store` odmawia. KAFD woła `decay_to_tick` i jawny korzeń. Płyta nazywa się `out/KarmazynOS.iso`.
11. **Program Lua na wirtualnym systemie plików.** `edit <katalog>/<plik>` i `run <katalog>/<plik>` w bąblu `fs`, ten sam Store. Z dyskiem kopia `/data/fs`. To nie jest kompilacja Rusta.

Szczegół poleceń: [tools_lua.md](tools_lua.md). HSS: [linux_hss_roadmap.md](linux_hss_roadmap.md), faza 3.

## Do zrobienia w następnej sesji

**Kolejka z 2026-12-28 (najpierw):**

A. **Połączyć PR #154** (A2a edytora: kolory składni, numery linii, nawiasy, ^F/^N/^G, komentarz linii) po przeglądzie — CI zielone, bramki `qemu_disk`/`qemu_serial`/`qemu_vga` PASS. Opcjonalnie dołożyć do `qemu_vga.ps1` zrzut ekranu `edit` z kolorami na konsoli VGA (dziś kolory sprawdza tylko regex w `qemu_disk`).

B. **Decyzja użytkownika → skóra Lua `radio` (ostatni kawałek R2).** Prymitywy hosta są dziś bez argumentów (`karmazyn.net.odnow()`, `karmazyn.radio.wznow()`, polityka §5 pkt 5). Skóra w Lua potrzebuje np. `karmazyn.radio.graj(nazwa)`, `karmazyn.radio.szukaj(tekst)`. Do wyboru: (a) prymitywy z argumentami, walidowanymi w Rust (limit długości, parser stacji), i wpis w polityce; (b) skóra zostaje w Rust (`radio.rs`), Lua tylko woła polecenia shella. Po decyzji: `lua_bin/radio_skora.lua` + bramka.

C. **AstraEdit dalej:** A2b — zamiana (^R), uzupełnianie słów z bufora; A3 — skóra `astra` (menu, pliki w `fs`, F5 = `run`/`tool` na bąblu kodu), szkic zapasowy jako atom w edytowanym bąblu, który stygnie, gdy nikt go nie czyta. Bramki: testy `karmazyn_astra`, `qemu_disk` (plik przez restart).

D. **Radio — reszta:** zgłaszanie kliknięć do Radio-Browser (`/json/url/<uuid>`; trzeba trzymać `stationuuid` w atomie wyniku); R3 TLS (decyzja: własny crate czy obcy — wiele stacji i Radio-Browser woli https); AAC jako drugi dekoder (dużo stacji nadaje AAC+).

E. **Zgodność z KANON — resztki stanu poza Store** (z przeglądu „praca na bąblach”): liczniki `Stan` odtwarzacza w wątku (`zagrane_ms`, `ciepłe` — da się liczyć z atomów `glowica`/`ogon`), `dhcp::SESSION` i `RETRY_AT` (static) → atomy w korzeniu `net`; TTL DNS i `KARMAZYN_DNS` zostają świadomie.

F. **Poza repo:** zasiać trzy stacje Radiozaura w produkcyjnym Karmin_DB (świat `karmin_radio`): RMF FM, Nowy Świat, Polskie Radio 24 — adresy w `RADIOZAUR_ASTRAEDIT.md` §6 pkt 3; z płyty `radio dodaj <nazwa> <adres>` + `radio udostepnij <nazwa>`.

**Kolejka wcześniejsza (dalej aktualna):**

0. **Agent z modelem konwersacyjnym** (szyna działa na mocku i na modelu Most; brakuje modelu, który odpowiada na pytania):
   - na tej maszynie nie ma Ollamy (konfiguracja Holona: `gemma3:4b`) ani kluczy do chmury — zainstalować Ollamę i `ollama pull gemma3:4b` albo podać klucz;
   - z prawdziwym backendem sprawdzić długie odpowiedzi (limit `MAX_TEKST`, nowe linie zamieniane na spacje) i polskie znaki w odpowiedzi (Most dał tylko ASCII);
   - auth na serwerze: świat `karmin_ae` wymaga roli admin do utworzenia i writer do zapisu;
   - Cynober 1.3: listener łączy się przez `CynoberClient` bez pytania o odcisk — działa jako ten sam węzeł (ten sam `CYNOBER_DATA_HOME` co serwer) albo z `CYNOBER_SERVER_PK` / `server_pk` w profilu;
   - opcjonalnie: wariant bramki `qemu_agent.ps1` z Mostem (listener przez `holon_backend.py --listen`, oczekiwana odpowiedź z CLI — generacja ma stały seed); dziś tylko w scratchpadzie sesji.

1. **Stos sieciowy — reszta faz 1–2** (plan: `Documents/net_stack_plan.md`; `net`, DHCP i odnowienie zrobione 2026-12-17, DNS 2026-12-28):
   - `net route` — tablica tras przez netlink `RTM_GETROUTE` (na płycie nie ma `/proc`);
   - bramka dla ścieżek bez testu: odnowienie bez odpowiedzi serwera → DISCOVER, odstęp 60 s po nieudanej próbie (slirp zawsze odpowiada — potrzebny serwer DHCP, który milknie);
   - `net status <iface>` filtruje po nazwie (dziś pokazuje wszystkie).

2. **Kompilacja Rusta z płyty, zgodnie z kontraktem substratu.** Program Lua już się zapisuje i wstaje. Do Rusta trzeba uzupełnić:
   - łańcuch na płycie: `rustc`, sysroot, linker i cel, którego jedynym trwałym API jest substrat (hostowy `rustc` składa shell przed budową płyty);
   - bibliotekę prawa poza statycznym `/init` — budowa musl odrzuca `cdylib`, więc nie ma `libkarmazyn_substrate` do linkowania;
   - wejście wyniku w ten sam Store: `run` wykonuje tylko plik rodzaju `lua`, tekst C99 z `kcc` zostaje w atomie `c`, a osobny ELF nie rejestruje `env_of` ani `extra_reach`;
   - katalog `/data/fs` powstaje dopiero z `/dev/vda`. W `qemu_serial` program żyje w Store do wyłączenia.
   Bramka: program Rust zapisany na płycie woła Store PID 1 i nie zakłada własnego. `qemu_disk` pokazuje plik po restarcie.
3. **Media z `k$`.** Klient umie `put_media` / `get_media`, shell nie ma poleceń. Najpierw ustalić źródło i cel danych w pojęciach Karmazyna (np. `db put <id> @bąbel`: payload atomu `src` albo dokumentu `karmazyn.fs`; `db get <id>` do atomu w bąblu), potem polecenia. Bramka: `qemu_net.ps1` z put i get, porównanie treści.
4. **Python czyta dziennik świata.** `karmazyn_store.load_documents` (DBase) widzi tylko migawkę `.kafd`; zmiany z `.kafs` po ostatnim `sync` są dla Pythona niewidoczne. Dodać w DBase odtwarzanie `{świat}.kafs` (ramki = dokumenty, pusta = usunięty, `@native` = liczniki) przy wczytaniu świata. Bramka: `cross_check.py` (Python wczytuje `rust_wlog.kafd` + `.kafs` bez compact i widzi zmianę) i testy DBase.
5. **Faza 3 HSS** — po decyzjach niżej: kanał `/dev/hss` → PID 1 → atom pytania w bąblu `hss` → `code.wake('hss')` → krok servitora → odpowiedź do modułu. Bramka z mapy: zgodny hint przechodzi, zły hint i brak sesji nie.
6. **Bramki zgodności w CI.** `cross_check.py` i `live_check.py` działają tylko lokalnie. Jeśli DBase da się pobrać w CI (repo publiczne albo token), dołożyć krok z checkoutem DBase i obu skryptami.
7. **Obserwatorzy — fundament w substracie** (nie zależy od otwartych pytań): `max_age` w natywnym prawie Store (rozpad po wieku w epokach, niezależny od T; `karmazyn_substrate` + lustro w `karmazyn_slab`, zgodnie z Pythonem, jeśli tam jest) i widok w dół od korzenia `B_u` (drzewo potomków, granica bez wyjścia do rodzica). Bramki: testy substratu, `stage1_verify.ps1`, `stage2_verify.ps1`. Tożsamości, logowanie i tryb nadzwyczajny — po rozstrzygnięciu pytań niżej.

## Do decyzji

- **Prymitywy hosta z argumentami dla skóry Lua** (radio, później astra) — punkt B kolejki 2026-12-28.
- **TLS (R3):** własna implementacja czy wyjątek od zasady własnych crate'ów.
- **Repozytoria Pythona Radiozaur i Astraedit:** zostają jako produkty na hosta czy archiwum, gdy wersje na płycie dogonią funkcje (plan §6 pkt 1).

- **Domyślne DHCP:** czy brak `KARMAZYN_IP` ma znaczyć DHCP (dziś: sieć wyłączona, DHCP tylko z `KARMAZYN_NET=dhcp`).
- **Tryb ścisły w obrazie:** `KARMAZYN_SECURITY=strict` w `grub.cfg` płyty (polityka zaleca dla płyty używanej naprawdę; dziś opcjonalny, bramki QEMU w trybie zwykłym).

- **Obserwatorzy** ([obserwatorzy.md](obserwatorzy.md), plan): użytkownik widzi tylko swój bąbel, obserwator ≈ superużytkownik, superobserwator ≈ root. Założenia przyjęte 2026-11-02: obserwator widzi kształt, nie treść (treść tylko przez pryzmat użytkownika); superobserwator widzi wszystko, więc działa tylko nadzwyczajnie (instalacja, konfiguracja wstępna, bezpieczeństwo enterprise); oprogramowanie ogólne instaluje obserwator, jednostkowe użytkownik. Nikt nie może w nieskończoność podgrzewać superobserwatora: tryb wygasa zaraz po wykonaniu zadań — działanie warunkowe przestrzeni Φ: tryb żyje warunkiem (otwarte zadania → reach), nie temperaturą, więc grzanie nic nie daje; twardy limit `max_age` (natywny substrat go nie ma — do dodania). Otwarte: sposób otwarcia i ślad trybu (konsola, klucz węzła, lista zadań, dziennik) i mapowanie na role Karmin_DB.

### Przed fazą 3 HSS

- **Długość epoki płyty.** Decyzja HSS przychodzi najpóźniej po jednej epoce; 2000 ms to za wolno dla dostępu do pliku. Krótsza epoka przyspiesza też stygnięcie całego świata (przy 200 ms osierocony atom znika po kilku sekundach zamiast ~80 s). Alternatywa: dłuższy limit czasu w module HSL.
- **API hosta dla servitora HSS:** HMAC na kluczu z keyringu PID (bez bajtów klucza w gościu), odczyt pytania, zapis odpowiedzi.

## Na prośbę, poza tą kolejką

- **Token PyPI** z lokalnego `lua_bin/aua.txt` (był w lokalnych ISO przed #127) — unieważnić na pypi.org (poza repo).
- `CYNOBER_MASTER_KEY_FILE` / `KARMAZYN_MASTER_KEY_FILE` (ścieżka klucza z linii jądra) nie są na liście `WEAKENERS` — ocenić wg §5.1 polityki.
- Ostrzeżenie `unused import: err` w `karmazyn_kafd/src/world.rs` przy kompilacji bez cechy `substrate` (np. jako zależność `karmazyn_cynober`).
- Rozruch jądra wprost (`-kernel`, bramki `-Dhcp`, `qemu_security`): `console — tty1 (font: KDFONTOP: Invalid argument)` przy `-vga none` — bez GRUB-a nie ma trybu tekstowego VGA; z ISO font się ładuje.

- DBase: czerwony test `tests.test_kernel TestStore.test_nested_tick_is_noop` (był wcześniej). Wzmianka o natywnym KAFD w `DBase/docs/KAFD.md`.
- DHCP i klawiatura USB na prawdziwym sprzęcie. Moduły `virt` pod to nie były sprawdzane.
- `rustc` na płycie, samobudowa ISO, własne jądro, faza G Store bez nośnika.
- Dopieszczanie gościa Lua 1.1.3 (`puc_subset`) — to host, nie ta płyta.
- `generate_from_idea` zostaje `nil`. `ThermalSurface.write(..., visible=True)` nie grzeje macierzy.
- `Documents/grub_loader_plan.md` ma domyślne `tick_ms=2000` — zgodne z płytą; przy zmianie długości epoki poprawić oba miejsca.
- `PROTO_A` w `karmazyn_cynober/src/hss.rs` to stała z NumPy 2.5: gdy NumPy zmieni strumień `default_rng`, `live_check.py` (`hss_proto`) to pokaże.
- Cynober 1.3.x: hybryda podpisów `ed25519+mldsa65` (pole `alg` i lista `auth` w caps są gotowe; punkt „Dilithium” z `POSTQUANTUM.pl.md`).
- `archiwum/karmazyn.py`: martwe `get_p2s_commitment` / `verify_peer_commitment` (commitment z jawnych pól, nic ich nie woła) — usunąć albo zostawić jako archiwum.
- KarmazynOs testy: 2 błędy w `testy/test_phi_composition.py` (`TestSubstrateExtract` woła Pythonowy Store, który odmawia od `f0a5281`).

---

# Sesja 2026-10-30 — archiwum

**Repo Os:** `main` @ `546cf72`. **DBase:** `39f696e` (potem wypchnięty).

1. **Narzędzia są bąblami substratu.** Kod = bąbel-korzeń o etykiecie plus atom `src`. `tool` woła bąbel, `require` idzie po powiązaniu albo w górę rodziców. Ziarno `lua_bin` wchodzi do świata tylko jako PID 1, po wczytaniu świata, i tylko dla etykiet bez `src`. Stare pliki `bin/` i `lib/` w `karmazyn.fs` zostają dokumentami.
2. **Sekrety sieci są w pliku.** `KARM_PSK` i `KARM_HSS_PROFILE` z aktywnego profilu w `/data/cynober/client.json` (obok `master.key`). Brak pliku zostawia ECDH. Środowisko ma pierwszeństwo przed plikiem.

---

# Sesja 2026-08-07 — archiwum

## SESSION_CONTINUE z 2026-08-07

**Data:** 2026-08-07 (koniec sesji)  
**Repo Os:** `main` @ ok. **`5741598`** (+ KANON/SEAL/shell/lifecycle w historii)  
**DBase:** backend STRICT zsynchronizowany (`033914b`)  
**Holon:** `C:\Users\drwis\Karmin_Ae` → `python agent_boot.py --project Karmazyn`  
**Kanon:** [`KANON.md`](KANON.md) · uszczelnienie: [`SUBSTRATE_SEAL.md`](SUBSTRATE_SEAL.md)

---

## Model (nie gubić)

| | |
|--|--|
| **Król** | tylko **substrat** (A/B/T/reach) |
| **Minister** | DB, Holon, Studio, shell, języki — przez **szwy** |
| **Rust** | kości + wykonanie silnika |
| **Userspace** | klient; nie włada A/B (są niżej) |
| **Shell / ksub** | operator sys, nie wzorzec product |
| **Atom** | `(S, E, T)` — **S = sygnatura** |
| **Zamrożenie** | projekcja poza Store (nie = TOMB) |
| **TOMB** | zimny atom w jądrze; **vacuum** = zanik |

---

## Co domknięte w tej linii sesji

| Obszar | Stan |
|--------|------|
| Tor B wzorzec | rustc + crate’y: `verify_rebuild` + G0/CI (slab→shell→kcc); plan `TOR_B_WDROZENIE.md` |
| kcc 0.6.2 + TB.4 P0–4 | minister K0; nie slot gcc |
| shell 0.3.2 + lifecycle T×reach | STAGE2 green |
| heat WRITE / strdup / dead code | fix |
| KANON król/minister/userspace | docs |
| SUBSTRATE_SEAL + STRICT | `KARMAZYN_SUBSTRATE_STRICT=1` |
| Karmin_DB | minister skarbu; `open_store` → native |

### Env uszczelnienia

```text
KARMAZYN_SUBSTRATE_STRICT=1
# golden only:
# KARMAZYN_ALLOW_PYTHON_SUBSTRATE=1
# KARMAZYN_SUBSTRATE=python
```

---

## Bramki

```powershell
cd C:\Users\drwis\KarmazynOs
.\native\stage1_verify.ps1
.\native\stage2_verify.ps1
.\toolchain\verify_kcc.ps1
```

---

## Next (gdy wrócisz)

1. **H0+H2a** start = native shell + mini-Lisp `(` ; klient Python = `native/ksub_client.py`
2. **Opc.** product: STRICT default gdy native; CI grep `import Store` bokiem  
2. **Opc.** View / export JSON (projekcja user zone)  
3. **Opc.** dopisać do KANON § sygnatura S + zamrożenie vs TOMB (ustalone słownie)  
4. **Nie** własny rustc / TB.5 z inercji — wzorzec jedzie na host `rustc`  
5. **Stop** — bramki zielone wystarczą  

---

## Untracked (nie commitować w torze A/B)

`out/`, `dist/`, bubble WIP, media w DBase  

---

*Sesja zamknięta w Holon (close + fact). Start: boot Karmazyn + KANON.md.*
