# Polityka bezpieczeństwa — KarmazynOs (płyta)

**Status:** KANON · **Od:** 2026-12-17 · **Kod:** `native/karmazyn_shell/src/security.rs` · **Bramka:** `boot/linux/qemu_security.ps1`

Ta polityka mówi, co płyta `out/KarmazynOS.iso` chroni, przed kim i jakim mechanizmem, oraz jakie reguły obowiązują każdą zmianę. Dotyczy systemu (PID 1, Store, świat KAFD, gość Lua, sieć Cynober), nie ustawień repozytorium. Szczegóły protokołów są w specyfikacjach, do których odsyła.

---

## 1. Model zagrożeń

**Co chronimy**

| Zasób | Gdzie żyje |
|-------|------------|
| Treść świata (bąble, atomy, kod, pliki `fs`, dzierżawy, dziennik) | `/data/cynober/worlds/*.kafd` + `*.kafs` na `/dev/vda` |
| Klucz główny płyty | `master.key` na dysku (koperta KWK1), w pamięci PID 1 po odblokowaniu |
| Tożsamość węzła i przypięte serwery | `node_key.kafx`, `znane_wezly.json` |
| Sekrety tunelu (PSK, profil HSS, `server_pk`) | `client.kafx` (po odblokowaniu) |
| Integralność PID 1 | proces `/init` = `karmazyn_shell` |

**Przed kim**

1. **Złodziej dysku / kopia obrazu dysku** — czyta i podmienia bajty na `/dev/vda` bez hasła.
2. **Sieć** — podsłuch, podszywanie się pod Karmin_DB lub listener agenta, fałszywy serwer DHCP.
3. **Kod gościa** — narzędzia i programy Lua (także cudze, wklejone, z `lua_bin/`) próbują wyjść z piaskownicy albo zagłodzić PID 1.
4. **Ktoś z dostępem do linii jądra** — edycja wpisu GRUB albo przebudowa obrazu z innymi zmiennymi `KARMAZYN_*` / `CYNOBER_*`.

**Granice zaufania**

- **Linia jądra nie jest zaufana.** Wszystko, co z niej przychodzi, może być osłabieniem (§3).
- **Dysk nie jest zaufany** bez klucza: czytamy go dopiero po uwierzytelnionym odszyfrowaniu.
- **Sieć nie jest zaufana**: zaufanie daje tylko klucz węzła przypięty po decyzji człowieka albo z zapieczętowanego profilu.
- **Gość Lua nie jest zaufany** wobec PID 1: dostaje tylko API `karmazyn.*` w tym samym Store.
- Jądro Linuksa i sprzęt są nośnikiem, któremu ufamy (zob. „Poza zakresem”).

---

## 2. Zasady

Każda zasada ma mechanizm i bramkę. Zasada bez bramki jest planem, nie kanonem.

### Z1. Świat na dysku jest szyfrowany i uwierzytelniony
- Migawka KAFD w kopercie KAFX (AES-GCM), dziennik zmian KAFS w ramkach KX1; klucz = klucz główny płyty.
- Zaszyfrowany świat **odrzuca** jawny KAFD i jawne ramki KAFS (bez cichego przejścia na jawny odczyt).
- Ramki `.kafs` tworzą łańcuch SHA-256 od generacji migawki (`log_gen` w META KAFX) z pieczęcią `@seal` na każdy zapis. Pieczęć niezgodna z łańcuchem (ramki podmienione, wstawione, przestawione) = świat nieczytelny, zapis wstrzymany (pliku się nie nadpisuje). Zapis przerwany przed pieczęcią jest odcinany, łańcuch idzie dalej od ostatniej pieczęci. Błąd zapisu przyrostowego wymusza pełną migawkę.
- Bramka: `qemu_disk.ps1`; zgodność formatów: `native/karmazyn_kafd/cross/cross_check.py`.

### Z2. Klucz główny tylko pod hasłem
- `master.key` = koperta KWK1: Argon2id (domyślnie 19 MiB, 2 przebiegi; koszt czytany z dysku ograniczony do 64 MiB) + AES-GCM. Hasło z klawiatury, min. 8 znaków, 3 próby.
- Bez odblokowania świat zostaje zamknięty i zapis wstrzymany; `odblokuj` próbuje znowu. Goły klucz ze starszej płyty jest przy starcie zakładany pod hasło.
- Po odblokowaniu jawny `client.json` jest pieczętowany do `client.kafx`.
- Bramka: `qemu_disk.ps1` (złe hasło → świat zamknięty → `odblokuj`).

### Z3. Sieć tylko z uwierzytelnionym węzłem
- Karmin_DB: Cynober-Secure-1.3 — serwer podpisuje transkrypt kluczem Ed25519 węzła, płyta go przypina (`znane_wezly.json`). Nieznany serwer = pytanie o odcisk na terminalu; bez terminala **odmowa**. Klucz sesji z HKDF(PSK, KEM, transkrypt). Handshake ≤ 1 MiB przed uwierzytelnieniem.
- Odpowiedzi agenta Karmin_Ae są przyjmowane **tylko** z ważnym podpisem Ed25519 przypiętego serwera (`"karmazyn-agent-answer-v1 "` + świat, bąbel, pytanie, status, odpowiedź). Wyjście agenta jest czyszczone z sekwencji ANSI/OSC.
- DHCP nie jest uwierzytelniony (RFC 2131): fałszywy serwer może podać adres i bramę. To nie łamie Z3, bo tunel i agent i tak sprawdzają klucz węzła — ale ruch może nie dojść (odmowa usługi).
- Specyfikacja: `DBase/docs/CYNOBER_IDENTITY.md`, `DBase/docs/SECURITY_CONNECTION.md`. Bramki: `qemu_net.ps1`, `qemu_net.ps1 -Dhcp`, `qemu_agent.ps1`, `qemu_agent.ps1 -Forger` (podróbka odrzucona).

### Z4. Gość Lua w piaskownicy i z limitami
- Tylko kod tekstowy: `load` wymusza tryb `"t"`, `string.dump` usunięty (kod bajtowy Lua nie ma weryfikatora — dałby dostęp do pamięci PID 1). Bez `io`, `debug`, `dofile`, `loadfile`, `package.loadlib`, `os.execute/remove/rename/tmpname/exit/getenv`.
- Limit instrukcji na chunk (`KARMAZYN_LUA_BUDGET`, płyta 50 000 000; domyślnie 200 000 000) i limit sterty (`KARMAZYN_LUA_MEM_MB`, domyślnie 64 MiB). Wartość `0` (bez limitu) jest osłabieniem (§3).
- Wywołania gościa są w `catch_unwind` (`guarded`): panika w hoście nie zabija PID 1.
- Bramki: `qemu_serial.ps1` (pętla bez końca ucięta), `qemu_security.ps1`, testy `karmazyn_lua`.

### Z5. Prymitywy nośnika dla servitorów są wąskie
- Servitor to bąbel kodu w gościu, nie proces. Gdy potrzebuje nośnika (sieć, urządzenie), host wystawia **jedną funkcję bez argumentów** przez `Evaluator::host_fn` (np. `karmazyn.net.odnow()`), a decyzja zostaje w gościu.
- Prymityw sprawdza warunek sam (np. `odnow` przed T1 nic nie robi), więc wywołanie go z dowolnego kodu Lua nie wymusza pracy nośnika.
- Prymityw, który blokuje PID 1, ma odstęp ponowień (DHCP: połowa czasu do końca dzierżawy, min. 60 s).
- Zdarzenie nośnika budzi servitora przez T (`wake_if_asleep`), nie wywołuje go.

### Z6. Obraz płyty zawiera tylko to, co znamy
- Wejścia budowy (jądro, moduły, busybox, font) przypięte SHA-256; paczki Alpine z podpisem i `datahash`; wersja Alpine jawna (nie `latest-stable`).
- `lua_bin/` na płycie = wyłącznie pliki `.lua` śledzone w git; `scripts/check_initramfs.py` sprawdza listę i szuka wzorców sekretów (tokeny PyPI/GitHub/AWS/Slack, klucze PEM). Budowa pada przy znalezisku.
- Sekretów nie wpisuje się w `grub.cfg` ani w obraz (§3: `KARMAZYN_PASSPHRASE`, `KARM_PSK`, `KARM_QKD_SEED` są osłabieniami).
- Bramka: `scripts/build_linux_shell.ps1` (krok `check_initramfs`).

### Z7. Nic jawnego obok świata
- Jawna kopia plików `fs` w `/data/fs` tylko na wyraźne życzenie (`KARMAZYN_FS_MIRROR=1`, osłabienie); `disk fs-clean` usuwa stare kopie. Pliki tymczasowe 0600.
- Granica: ext4 nie zeruje zwolnionych bloków — stara jawna treść (np. przed zapieczętowaniem `client.json`) może zostać na surowym dysku, dopóki jej coś nie nadpisze.

---

## 3. Tryby ochrony

PID 1 czyta `KARMAZYN_SECURITY` jako pierwszą rzecz ze środowiska (przed kluczem i limitami gościa):

| Wartość | Tryb | Osłabienia z linii jądra |
|---------|------|--------------------------|
| brak, puste, `normal`, `zwykły` | **zwykły** (domyślny) | działają; linia startowa `[WARN] ochrona — osłabiona …` wymienia każde |
| `strict`, `ścisły` | **ścisły** | zdejmowane ze środowiska, zanim ktokolwiek je przeczyta; `[ OK ] ochrona — tryb ścisły, odrzucone: …` |
| każda inna | **ścisły** | odmowa domyślna (literówka nie wyłącza ochrony) |

Polecenie `ochrona` pokazuje tryb i każde osłabienie z opisem. Linia startowa trafia też do `dziennik`.

**Osłabienia** (jedna lista: `WEAKENERS` w `security.rs`):

| Zmienna | Kiedy osłabia | Co osłabia |
|---------|---------------|------------|
| `CYNOBER_ALLOW_UNAUTH` | `1`/`true`/`yes`/`on` | tunel bez uwierzytelnienia węzła (1.2) |
| `CYNOBER_TOFU` | `accept` | nieznany serwer przyjęty bez pytania |
| `CYNOBER_FORCE_CRYPTO` | niepusta | wymuszony tryb krypto tunelu |
| `CYNOBER_SERVER_PK` | niepusta | kotwica zaufania serwera z linii jądra |
| `KARM_PSK` | niepusta | PSK tunelu w obrazie płyty |
| `KARM_QKD_SEED` | niepusta | ziarno QKD w obrazie płyty |
| `KARMAZYN_KAFD_PLAIN` | włączona | świat zapisywany jawnie |
| `KARMAZYN_KAFD_LEGACY_XOR` | włączona | odczyt starego świata XOR |
| `CYNOBER_MASTER_KEY`, `KARMAZYN_MASTER_KEY` | niepusta | klucz główny z linii jądra (bez hasła) |
| `KARMAZYN_PASSPHRASE` | niepusta | hasło klucza w obrazie płyty |
| `KARMAZYN_FS_MIRROR` | włączona | jawna kopia plików w `/data/fs` |
| `KARMAZYN_AGENT_NODE` | niepusta | węzeł, którego podpis agenta płyta przyjmuje |
| `KARMAZYN_LUA_BUDGET` | `0` | gość Lua bez limitu instrukcji |
| `KARMAZYN_LUA_MEM_MB` | `0` | gość Lua bez limitu sterty |

**Nie są osłabieniem:** `KARMAZYN_DNS` i serwer z `net dns serwer` (atom `resolver`). Odpowiedź DNS nie jest uwierzytelniona i nie daje zaufania: tunel Cynober przypina klucz węzła pod nazwą (`host:port`), więc podmieniony adres kończy się odrzuconym podpisem albo pytaniem TOFU, nie cichym połączeniem (§4).

W trybie ścisłym PSK, profil i `server_pk` przychodzą tylko z zapieczętowanego profilu (`client.kafx`), a hasło klucza tylko z klawiatury.

**Kiedy którego:** ścisły dla płyty używanej naprawdę (wpis `KARMAZYN_SECURITY=strict` w `grub.cfg` własnego obrazu); zwykły dla bramek QEMU i pracy nad systemem, gdzie osłabienia są świadome i widoczne.

Uwaga: tryb ścisły chroni przed osłabieniem przez **dopisanie** zmiennej. Kto może przebudować obraz albo zmienić wpis GRUB, może też usunąć `KARMAZYN_SECURITY=strict` — przed tym chroni dopiero zaufany rozruch (poza zakresem).

---

## 4. Poza zakresem i znane granice

- **Zaufany rozruch**: brak Secure Boot / podpisu obrazu; GRUB bez hasła. Kto podmieni obraz, podmieni PID 1.
- **Cofnięcie całego dysku** i **obcięcie ostatnich zapisów** świata: wykrycie wymaga licznika poza dyskiem (Z1 chroni tylko wnętrze łańcucha).
- **Pamięć PID 1**: klucz główny po odblokowaniu leży w RAM; brak ochrony przed zrzutem pamięci przez jądro albo DMA.
- **Wolne bloki ext4** (Z7).
- **DHCP**: brak uwierzytelnienia (Z3) — możliwa odmowa usługi, nie przejęcie tunelu.
- **DNS** (`dns.rs`): odpowiedzi bez uwierzytelnienia (bez DNSSEC). Podmieniony adres nie przejmuje tunelu Cynober (klucz węzła przypięty pod nazwą), ale może skierować radio na obcy serwer. Parser: limit skoków kompresji, bez alokacji z liczników, test przekłamań.
- **Radio** (`karmazyn_radio`, `radio graj`): HTTP bez TLS i bez uwierzytelnienia serwera — treść strumienia (dźwięk, tytuł ICY) może podmienić każdy na drodze. Nic z niej nie jest wykonywane ani zapisywane w świecie poza adresem stacji, który wpisał użytkownik. Dane od serwera mają limity przed alokacją (nagłówki 16 KiB, linia `chunked` 1 KiB, blok ICY ≤ 4080 B, `icy-metaint` ≤ 256 KiB, tytuł 200 znaków bez znaków sterujących), dekoder MP3 jest bez `unsafe` i odporny na uszkodzone ramki; dekodowanie idzie w wątku odtwarzacza, nie w pętli konsoli. `https://` jest odrzucane czytelnie (TLS: krok R3). Katalog Radio-Browser (`radio szukaj`) też idzie po HTTP: odpowiedź ≤ 512 KiB, ≤ 50 wyników, nazwy bez znaków sterujących, przyjmowane tylko adresy `http://` przechodzące parser stacji i lustra `*.api.radio-browser.info` z `/json/servers` — podmieniony katalog może podsunąć złą stację, nie wykonać kodu. Stacje domyślne z Karmin_DB (`radio domyslne`) idą tunelem Cynober-Secure-1.3 z przypiętym węzłem, ale przechodzą ten sam parser stacji i `bezpieczny` (≤ 100 stacji); `radio udostepnij` pisze tylko tym, co pozwalają role świata. Playlisty M3U/PLS: plik ≤ 64 KiB, ≤ 8 adresów, tylko `http://` przez parser stacji, jeden poziom rozwinięcia (playlista w playliście = błąd, nie pętla).
- **Nieaudytowane**: `holo/holoPhiHss.c`, `holo_lsm.c` (netlink), serwer DBase, `toolchain/kcc`. Moduł HSL (`holo_hsl.ko`) nie ma podpisu Alpine i oznacza jądro jako tainted.
- **Host budowy** (Windows, toolchain Rust) jest zaufany.

---

## 5. Reguły dla zmian

Każda zmiana w płycie przechodzi tę listę (w opisie PR: które punkty dotyczą):

1. **Nowa zmienna środowiska, która osłabia ochronę** → wpis w `WEAKENERS` (`security.rs`) i w tabeli §3. Bez tego tryb ścisły jej nie zdejmie.
2. **Sekret** nigdy w `grub.cfg`, obrazie ani w repo; tylko pod kluczem głównym (`*.kafx`) albo z klawiatury.
3. **Nowe dane na dysku** → w świecie (szyfrowanym) albo pod kluczem; plik jawny tylko z osłabieniem w §3.
4. **Nowe połączenie sieciowe** → uwierzytelnienie węzła (Cynober 1.3) albo jawny opis w §4, czemu nie i co z tego wynika.
5. **Nowy prymityw hosta dla gościa** → bez argumentów albo z walidacją, sam sprawdza swój warunek, ma odstęp ponowień, jeśli blokuje PID 1 (Z5).
6. **Parsowanie danych z zewnątrz** (dysk, sieć, gość) → limit rozmiaru przed alokacją, bez paniki na złych danych, test z danymi uszkodzonymi.
7. **Bramka negatywna**: zmiana bezpieczeństwa ma test, w którym atak **nie przechodzi** (wzór: `qemu_agent.ps1 -Forger`, `qemu_security.ps1`).
8. Zmiana zasady albo granicy → aktualizacja tego pliku w tym samym PR.

---

## 6. Zgłaszanie podatności

Prywatnie przez GitHub: zakładka **Security → Report a vulnerability** w repozytorium `Maciej-EriAmo/KarmazynOs` (private vulnerability reporting). Nie przez publiczne issue. Poprawka idzie osobną gałęzią z PR, z bramką negatywną (§5.7), a ten plik dostaje wpis w §4, jeśli granica zostaje.

---

## 7. Bramki polityki

```powershell
.\scripts\build_linux_shell.ps1      # Z6: check_initramfs
.\boot\linux\qemu_security.ps1      # §3: zwykły / ścisły / nieznany = ścisły; limit Lua wraca w ścisłym
.\boot\linux\qemu_serial.ps1        # Z4: limit instrukcji
.\boot\linux\qemu_disk.ps1          # Z1, Z2: świat przez restart, hasło, odblokuj
.\boot\linux\qemu_net.ps1           # Z3: Cynober 1.3, przypięcie, zapomnij
.\boot\linux\qemu_net.ps1 -Dhcp     # Z3, Z5: DHCP i odnowienie przez servitor
.\boot\linux\qemu_agent.ps1 -Forger # Z3: podrobiona odpowiedź agenta odrzucona
```

Historia: audyt 2026-12-11 (PR #118–#131) — mechanizmy Z1–Z4, Z6, Z7; tryby ochrony 2026-12-17.
