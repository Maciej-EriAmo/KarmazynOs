# Radiozaur i AstraEdit w KarmazynOs — plan

**Stan:** 2026-12-28 · D1–D4b połączone (#142–#146), R1 (radio HTTP/ICY) na gałęzi `feat/radio-r1` · **Mapa:** [`ROADMAP.md`](ROADMAP.md) · **Kanon:** [`KANON.md`](KANON.md)

Dwa programy przechodzą do KarmazynOs jako ministrowie:

- **Radiozaur** (dziś: Python + Tkinter + zewnętrzny `mpv`) zostaje radiem internetowym w konsoli.
- **AstraEdit** (dziś: Python, GUI Tkinter i TUI prompt_toolkit, 4,2 tys. linii) zostaje edytorem systemu.

Decyzje użytkownika (2026-12-21):

| Pytanie | Decyzja |
|---------|---------|
| Język | **Rdzeń w Rust, skóra w Lua.** Rdzeń nie rysuje: skórę konsolową można potem wymienić na graficzną |
| Odtwarzacz | **Bez `mpv`.** Własny odtwarzacz na atomach: ramka PCM = atom |
| Dekoder | **Własny dekoder MP3 w Rust** (Tor B: świat składa `rustc` z własnych crate'ów), potem AAC |
| Kolejność | Plan + szkielet dźwięku (ten dokument + `native/karmazyn_dzwiek`) |

---

## 1. Konstrukcja w pojęciach Karmazyna

Test z [`KANON.md`](KANON.md): element systemu jest bąblem i atomami w Store, a jego życiem rządzi T×reach. Plik, proces potomny, potok do `mpv`, katalog konfiguracji to szczegóły nośnika.

```
  skóra (Lua w shellu: `radio`, `astra`; później grafika)
        │  woła host_fn / polecenia shella
  ──────┼─────────────────────────────────────────────
  ministrowie w Rust (crate'y w native/)
        karmazyn_dzwiek   ramki PCM jako atomy, źródła, wyjścia
        karmazyn_mp3      dekoder MP3 (plan)
        karmazyn_radio    stacje, HTTP/ICY, Radio-Browser (plan)
        karmazyn_astra    bufor i widok edytora (plan, z editor.rs)
  ──────┼─────────────────────────────────────────────
  substrat: Store, T×reach        nośnik: /dev/snd, gniazda TCP, tty
```

### 1.1 Dźwięk na atomach (`karmazyn_dzwiek`, zrobione)

| Element | W Store |
|---------|---------|
| strumień | bąbel-korzeń `dzwiek:<nazwa>` |
| kawałek PCM (1 s, decyzja D3) | atom `s = "ramka"`, `e = numer`, ładunek = próbki i16 LE, związany jako `f<numer>`; na urządzenie idzie w porcjach po 20 ms |
| format | atom `format`, `e = "44100x2"` |
| kursor odtwarzania i zapisu | atomy `glowica` i `ogon` (licznik w ładunku) |

Prawo zamiast bufora pierścieniowego:

- **reach = czy.** Atom czekający w kolejce (najwyżej 2 s) jest związany, więc żyje, nawet zimny (retained TOMB). Odtworzenie go odwiązuje.
- **T = kiedy.** Odczyt przy odtwarzaniu grzeje atom. Zagrany atom stygnie co epokę i znika (vacuum), gdy spadnie do TOMB, po ok. 42 epokach. Pamięć odtwarzacza ogranicza prawo Store, nie stała w kodzie: przy epoce co atom (narzędzie hosta) żyje naraz ok. 45 atomów, niezależnie od długości nagrania (test: 120 s dźwięku).
- **`cofnij`** wiąże z powrotem zagrane atomy, które jeszcze nie wystygły. Zasięg cofania wynika z T, a nie z rozmiaru bufora.
- **Nowe otwarcie** strumienia zaczyna od pustej kolejki: to, co czekało (np. przed restartem płyty), zostaje odpięte.
- **Koniec** = bąbel przestaje być korzeniem. Atomy stygną i znikają same.

Tokeny wartości atomów dźwięku są równe 0, bo haki `env_of` gości (Lua, Lisp) czytają tokeny jako swoje środowiska.

Źródła: `Sinus`, `Wav` (RIFF PCM 16 bit); dalej MP3 i strumień HTTP. Wyjścia: `Pamiec`, `PlikWav`, `systemowe` (Windows hosta: winmm `waveOut`; płyta: ALSA, §3). `Odtwarzacz::graj_w_tle` gra w osobnym wątku i oddaje uchwyt `Gra` (stan, wynik, `zatrzymaj`); stop działa po bieżącej porcji 20 ms.

Próba na hoście:

```powershell
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
cd native\karmazyn_dzwiek
cargo test
cargo run --release -- sinus 440 2000              # głośnik hosta
cargo run --release -- sinus 440 2000 --do ton.wav # plik
cargo run --release -- wav ton.wav
```

### 1.2 Czas rzeczywisty a epoki

Epoka płyty trwa 2000 ms (`KARMAZYN_TICK_MS`), a karta dźwiękowa potrzebuje porcji co 20 ms. Dlatego:

- **Wyjście** (wątek nośnika w Rust, `graj_w_tle`) bierze atomy z bąbla strumienia we własnym tempie. Tempo wyznacza urządzenie (`zapisz` blokuje). Konsola PID 1 nie czeka.
- **Epoka** jest jednostką prawa: tick Store chłodzi zagrane atomy. Odtwarzacz w shellu nie robi własnych ticków (`atomow_na_epoke: 0`), tylko korzysta z epok PID 1, żeby nie przyspieszać stygnięcia reszty świata.
- **Pamięć (decyzja D3: atom 1 s).** Przy epoce 2000 ms zagrany atom żyje ok. 42 epok, czyli ok. 84 s. Atomów jest więc ok. 84, a nie ok. 4200, ale bajtów tyle samo: ok. 84 s PCM, czyli ok. 15 MB w Store przy ciągłym radiu (płyta ma 256 MB w QEMU). Mniej bajtów dałoby dopiero krótsze życie zagranego atomu (§6 pkt 4a albo 4c).
- **Trwałość (decyzja D3: świat bez nieosiągalnych).** Świat KAFD zapisuje tylko atomy osiągalne (`Store::export_snapshot_reachable`, ten sam rachunek reach co tick, z hakami gości). Zagrany atom jest odpięty, więc nie idzie na dysk. Na dysk może trafić tylko kolejka (≤ 2 s, związana), gdy autosync wypadnie w trakcie grania; nowe otwarcie strumienia ją odpina. Ta sama zasada dotyczy całego świata: atom bez wiązania w korzeniu nie przeżywa restartu (bramka `qemu_disk.ps1`: `wolny poza światem`).
- **Servitor `radio`** (bąbel kodu w Lua) robi krok w epoce: pilnuje połączenia, metadanych ICY i stanu. Nie przenosi próbek, bo Lua jest na to za wolna.

---

## 2. Radiozaur w konsoli

Z wersji Python zostaje: lista stacji domyślnych, ulubione, wyszukiwanie w Radio-Browser, PL/EN, głośność. Zmiany wynikające z konstrukcji:

| Python dziś | KarmazynOs |
|-------------|------------|
| `mpv` przez IPC | `karmazyn_dzwiek` + `karmazyn_mp3` |
| `config.json`, ulubione w pliku | atomy w korzeniu `radio` (stacja = atom: nazwa, adres, kraj); trwałe ze światem KAFD |
| wątki Tkinter | servitor `radio` + wątek wyjścia nośnika |
| `requests` | własny klient HTTP/1.1 na `TcpStream` (GET, chunked, nagłówki ICY `icy-metaint`, przekierowania) |

Polecenia (skóra Lua, szkic):

```
radio                 lista stacji (domyślne + ulubione)
radio graj <nr|nazwa> start strumienia
radio stop
radio szukaj <tekst>  Radio-Browser
radio ulubione +|- <nr>
radio glosnosc <0-100>
radio cofnij <s>      ramki, które jeszcze żyją
radio stan            stacja, tytuł z ICY, w kolejce, ciepłe ramki
```

### Blokery

1. ~~**DNS.**~~ Zrobione 2026-12-28: `dns::resolve` w PID 1 (`net dns <nazwa>`); radio woła `dns::resolve_addr` przed `TcpStream::connect`.
2. **TLS.** Część stacji i Radio-Browser działają po HTTPS. Na start: tylko `http://` (Radio-Browser odpowiada też po HTTP). TLS wymaga osobnej decyzji (własny crate czy obcy) i przeglądu z §5 polityki bezpieczeństwa.
3. **Sieć z zewnątrz** to nowa powierzchnia ataku: dekoder MP3 parsuje dane od obcego serwera w PID 1. Dekoder musi być bez `unsafe`, z limitami rozmiarów i fuzzem przed wpięciem w płytę (SECURITY_POLICY §5).

---

### Stan R1 (2026-12-28)

- `native/karmazyn_radio`: `Adres` (tylko `http://`), `http` (nagłówki ≤ 16 KiB, `ICY 200 OK`, `chunked`), `icy` (wycina metadane, `Tytul` bez znaków sterujących), `polacz(adres, rozwiaz, czekanie)` — do 5 przekierowań, odmowa AAC/Ogg/playlist/HTML z powodem. Nazwę hosta rozwiązuje wołający (`dns.rs`).
- `karmazyn_dzwiek::zrodlo::Mp3::z_czytnika` — dekoder czyta strumień w wątku odtwarzacza; błąd sieci kończy źródło (`Mp3::blad`).
- Shell: `radio [lista]`, `radio dodaj <nazwa> <url>`, `radio usun <nr|nazwa>`, `radio graj <nr|nazwa|url>`, `radio stop`, `radio stan`. Stacja = atom `stacja` w korzeniu `radio`; ramki w bąblu `dzwiek:radio`. `radio graj` czeka na połączenie i pierwszą ramkę (do 15 s), potem gra w tle. `dzwiek stop` zatrzymuje też radio.
- **Katalog stacji jak w Radiozaurze** (gałąź `feat/radio-katalog`): `radio szukaj <tekst>` pyta Radio-Browser (`/json/stations/search`, sortowanie po głosach, `hidebroken`, tylko `codec=MP3` i `is_https=false`, bo bez TLS). Lustra z `/json/servers` na `all.api.radio-browser.info` (tylko `*.api.radio-browser.info`, najwyżej 4, pamięć sesji 12 h), awaryjnie de1/nl1/at1/de2. Wyniki = atomy `wynik` w korzeniu `radio:wyniki` (`w1`, `w2`…): osiągalne, dopóki są bieżącą odpowiedzią; nowe wyszukiwanie odpina stare. `radio graj w3`, `radio dodaj <nazwa> w3`, `radio wyniki`. Własne lustro katalogu: `radio katalog <host[:port]>` (atom `:katalog` w korzeniu `radio`), `-` wraca do Radio-Browser. `karmazyn_radio::pobierz` (cała treść z limitem) i `katalog` (adresy zapytań); JSON czyta shell (`radio_katalog.rs`). Na hoście sprawdzone z prawdziwym katalogiem (20 stacji jazz z `fi1.api.radio-browser.info`).
- **Playlisty i głośność** (gałąź `feat/radio-r2`): `radio graj` rozwija playlistę M3U/PLS (po typie treści albo rozszerzeniu `.m3u`/`.pls`, plik ≤ 64 KiB, ≤ 8 adresów `http://` próbowanych po kolei, jeden poziom; HLS i same `https` — czytelna odmowa). `radio glosnosc [0–100|+N|-N]`: atom `:glosnosc` w korzeniu `radio` (trwały), krzywa sześcienna jak w mpv, działa na wyjściu po ≤ 20 ms — atomy PCM w Store zostają nietknięte (`odtwarzacz::Glosnosc`, `Gra::glosnosc`).
- **Radio na bąblach (przegląd zgodności z KANON, 2026-12-28).** Wszystko, co radio wie, jest atomami w Store; pamięć PID 1 trzyma tylko uchwyt wątku nośnika (`App::dzwiek`, `Gra::strumien`):

  | Bąbel | Korzeń? | Atomy | Reach = czy |
  |-------|---------|-------|-------------|
  | `radio` | tak | `stacja` (rodzaj `s`, nie prefiks nazwy) | jest na liście |
  | `radio:ustawienia` | tak | `glosnosc`, `katalog` | ustawione |
  | `lustra` (dziecko ustawień) | nie | `lustra` | — żyje tylko T |
  | `radio:wyniki` | tak | `wynik` jako `w1…` | bieżąca odpowiedź |
  | `dzwiek:radio` | gdy gra | ramki PCM, `grane`, `tytul` | strumień otwarty |

  Poprawione odstępstwa: stan grania i tytuł ICY były w pamięci PID 1 (teraz atomy `grane`/`tytul`, tytuł pisze hak `Tytul::przy_zmianie`); głośność miała dwie prawdy (teraz odtwarzacz czyta atom co porcję przez `Glosnosc::z`, zmiana atomu dowolną drogą słychać po ≤ 20 ms); lista luster była `static` z zegarem 12 h (teraz atom żyjący T); ustawienia leżały między stacjami pod prefiksem `:`; odczyt z polecenia nie grzał (teraz grzeje jak `lookup`, próbkowanie głośności przez odtwarzacz — nie); odczyt pamięci DNS tworzył bąble. Na żywym Store: po 60 epokach osiągalne atomy radia są retained TOMB i działają, nieosiągalny wpis DNS zniknął w vacuum.
- **Servitor `radio`** (gałąź `feat/radio-servitor`): zamiar „ma grać” = atom `graj` w `radio:ustawienia` (stacja, adres, `proby`, `nastepna`); `radio stop`, `dzwiek sinus`/`stop` go odpinają. Gdy uchwyt radia z tej sesji skończy grać, a zamiar jest, epoka PID 1 budzi servitor przez T (`servitor::wake_if_asleep`, jak `dhcp`); krok (`lua_bin/radio.lua`) woła `karmazyn.radio.wznow()`. Nowe połączenie powstaje przed zdjęciem martwego uchwytu, więc nieudana próba nie gubi zerwania; odstęp 0, 4, 8 … 60 s, do 10 prób (połączenie blokuje PID 1). Po restarcie płyty nic nie gra samo; `radio wznow` gra zamiar (jak „Wznów” w Radiozaurze). Bramka: `/zrywa` w atrapie — pierwsze połączenie urwane po ok. 3 s, `servitor:radio wznowione po: serwer zamknął strumień` w dzienniku po ok. 5 s, radio gra dalej.
- **Stacje domyślne z Karmin_DB** (gałąź `feat/radio-domyslne`, §6 pkt 3): `radio domyslne`, `radio udostepnij <nr|nazwa>`, `radio baza [świat|-]` (`radio_baza.rs`). Tunel otwarty albo z `KARMAZYN_DB`; dane z uwierzytelnionego węzła i tak przechodzą parser stacji i `bezpieczny`, najwyżej 100 stacji. Bramka `qemu_net.ps1`: udostępnij → usuń lokalnie → `radio domyslne` → `radio dodaj rmf w1`.
- Na R2 zostało: skóra Lua `radio`, zgłaszanie kliknięć do katalogu (`/json/url/<uuid>`).

## 3. Dźwięk na płycie

Jądro `linux-virt` 6.18 ma moduły `snd`, `snd-timer`, `snd-pcm`, `snd-hda-core`, `snd-hda-codec`, `snd-hda-codec-generic`, `snd-hda-intel` i `virtio_snd` (sprawdzone w `linux-virt-6.18.67-r0.apk`).

- Wyjście nośnika: surowe ioctl na `/dev/snd/pcmC0D0p` (`SNDRV_PCM_IOCTL_HW_PARAMS`, `PREPARE`, `WRITEI_FRAMES`), bez libasound. Ok. 200 linii w `wyjscie.rs` pod `cfg(target_os = "linux")`.
- Moduły dokłada `scripts/extract_virt_kernel.py` (kolejność zależności), a `build_linux_shell.ps1` pakuje je do initramfs.
- **Bramka `boot/linux/qemu_audio.ps1` ✅:** QEMU z `-audiodev wav,path=out\karmazyn-audio.wav -device virtio-sound-pci`. Płyta gra `dzwiek sinus 440 1500`, a skrypt sprawdza nagranie: dźwięk ≥ 1,2 s, 440 ± 10 Hz z przejść przez zero (pierwszy przebieg: 1,50 s, 439,9 Hz). Zły argument daje usage. Przebieg negatywny bez karty: `dzwiek: brak urządzenia`, PID 1 odpowiada. Wynik `QEMU_AUDIO_OK`.
- Na płycie są moduły `snd`, `snd-timer`, `snd-pcm`, `virtio_snd`. HDA (`snd-hda-intel` i 5 zależności) dojdzie z prawdziwym sprzętem.
- `HW_PARAMS`: dostęp przeplatany, S16_LE, kanały i częstotliwość dokładnie, okres 10–40 ms, bufor do 0,5 s. Resztę wybiera jądro.

---

## 4. AstraEdit w konsoli

Shell ma już edytor (`native/karmazyn_shell/src/editor.rs`, 670 linii): `edit <etykieta>` i `edit <katalog>/<plik>` edytują atom `src` bąbla kodu albo plik w bąblu `fs`. Logika (bufor, klawisze, rysowanie) jest oddzielona od terminala, więc AstraEdit nie powstaje od zera. Rośnie z tego edytora.

**Stan A1 (2026-12-28, gałąź `feat/astra-a1`):** crate `native/karmazyn_astra` (bez zależności, bez `unsafe`): `klawisze` (`Key`, `parse_keys`), `bufor` (`Bufor`: linie, kursor, edycje), `widok` (`Siatka` komórek znak + `Styl`, `Ansi` rysuje tylko zmienione wiersze), `edytor` (`Editor`: klawisz → `Action`, przewijanie, pasek stanu, `siatka()` i `render()`). `karmazyn_shell/src/editor.rs` to już tylko skóra terminala (tryb surowy, pętla odczytu, zapis przez `SaveFn`). Składnia i szukanie — A2.

**Stan A2a (2026-12-28, gałąź `feat/astra-a2`):** moduł `skladnia` (kolory Lua z długimi napisami/komentarzami przez linie, Lisp, `.ksh` — pierwsze słowo linii to polecenie; para nawiasu tylko w kodzie). Edytor dla kodu: margines z numerami, kolory, para nawiasu pod kursorem, auto-wcięcie, ^_ (Ctrl+/) komentarz linii; zawsze: ^F szukaj (bez wielkości liter, z zawinięciem), ^N/F3 następne, ^G idź do linii, ^C anuluje pytanie. Zwykły tekst rysuje się jak przed A2 (te same bajty). Rodzaj: bąbel kodu = Lua, plik w `fs` = rodzaj ze Store, a przy `txt` rozszerzenie z nazwy.

**Crate `karmazyn_astra`:**

- `bufor` — linie, kursor, zaznaczenie, cofnij/ponów,
- `klawisze` — `parse_keys` z `editor.rs`,
- `widok` — bufor → siatka komórek (znak, kolor). To szew do grafiki: konsola rysuje siatkę sekwencjami ANSI, a później okno graficzne narysuje tę samą siatkę,
- `skladnia` — podświetlanie Lua, Lisp i `.ksh`, bez Pygments,
- `szukaj` — szukaj/zamień, idź do linii.

Z AstraEdit 4.7 przechodzą: numery linii, auto-wcięcie, komentowanie (Ctrl+/), dopasowanie nawiasów, uzupełnianie słów z bufora, szukaj/zamień, PL/EN. Nie przechodzą: Tkinter, uruchamianie Pythona (F5), drzewo plików systemu hosta, autosave do `.astraedit/` (zapisem rządzi świat KAFD).

F5 w AstraEdit na płycie = `run` / `tool` na bąblu kodu (Lua, Lisp) w tym samym Store. Szkic zapasowy (draft) = atom w bąblu edytowanym, który stygnie, gdy nikt go nie czyta.

---

## 5. Kolejność i bramki

| # | Krok | Zależy od | Bramka |
|---|------|-----------|--------|
| D1 | `karmazyn_dzwiek`: atomy, sinus, WAV, plik, `waveOut` hosta ✅ | — | `cargo test` (17), `dzwiek sinus` na hoście |
| D2 | Wyjście ALSA (ioctl) + moduły `snd` w płycie + polecenie `dzwiek sinus` (blokuje konsolę, do 10 s) ✅ | D1 | `qemu_audio.ps1` → `QEMU_AUDIO_OK` |
| D3 | Atom 1 s, wątek wyjścia (`dzwiek sinus` w tle, `dzwiek stop`), świat tylko z atomów osiągalnych ✅ | D2 | `qemu_audio.ps1` (dwa tony, stop), `qemu_disk.ps1` (wolny atom poza światem), `cross_check.py` |
| D4 | `karmazyn_mp3`: Layer III MPEG-1 (CBR/VBR, mono/stereo/MS, bloki krótkie), bez `unsafe`; źródło `zrodlo::Mp3` w `karmazyn_dzwiek` ✅ | — | zgodność z ffmpeg (mpv) 97,6–101 dB SNR, różnica ≤ 1 LSB na 9 wektorach; skróty w `tests/wektory.rs`; losowe uszkodzenia i ucięcia |
| D4b | MPEG-2/2.5 (LSF: 8–24 kHz, niskie bitrate radia), czynniki skali LSF, intensywność LSF ✅ | D4 | 12 wektorów na 6 częstotliwościach LSF: 97,1–100,9 dB SNR, ≤ 1 LSB; skróty MPEG-2 22,05 kHz i MPEG-2.5 8 kHz w `tests/wektory.rs` |
| R1 | `karmazyn_radio`: HTTP/1.1 (przekierowania, chunked) + ICY, `Mp3::z_czytnika`, polecenie `radio`, stacje jako atomy w korzeniu `radio` ✅ | D3, D4, DNS ✅ | `cargo test` (strumień przez gniazdo = PCM z pliku, losowe dane); `qemu_audio.ps1 -Radio` → `QEMU_AUDIO_RADIO_OK` (atrapy `dns_atrapa.py` + `radio_atrapa.py`, 440 Hz ≥ 3 s, tytuł ICY, https/404 czytelnie) |
| R2 | Radio-Browser (`radio szukaj`, wyniki jako atomy) ✅, ulubione (`radio dodaj <nazwa> w<nr>`) ✅, playlisty M3U/PLS ✅, głośność ✅, servitor `radio` (wznawianie po zerwaniu) ✅; skóra Lua `radio` | R1 | `qemu_audio.ps1 -Radio` z atrapą katalogu (`radio_atrapa.py`: `/json/stations/search`) ✅ |
| R3 | TLS (decyzja: własny czy obcy) | R1 | osobny plan |
| A1 | `karmazyn_astra` wydzielony z `editor.rs`, shell używa crate'a ✅ | — | testy `editor.rs` przeniesione (5 + 3 nowe, bajty ANSI bez zmian); `qemu_disk.ps1` (edit: przyrostowe rysowanie bajt w bajt), `qemu_serial`, `qemu_vga` |
| A2 | Funkcje z AstraEdit 4.7: składnia (Lua, Lisp, `.ksh`), numery linii, nawiasy, komentarze, auto-wcięcie, szukaj, idź do linii ✅ (A2a); zamiana, uzupełnianie słów (A2b) | A1 | testy logiki (astra 17) + `qemu_disk.ps1` (kolory i margines w przyrostowym rysowaniu) |
| A3 | Skóra `astra` w Lua (menu, pliki w `fs`, F5 = `run`) | A2 | `qemu_disk.ps1` (plik przez restart) |
| G | Grafika: framebuffer/DRM rysuje tę samą siatkę widoku i listę stacji | A2, R2 | osobny plan |

Każdy krok to osobna gałąź z PR. Przed wpięciem czegokolwiek w płytę obowiązuje lista z §5 [`SECURITY_POLICY.md`](SECURITY_POLICY.md).

## 6. Otwarte pytania

1. Repozytoria `Radiozaur` i `Astraedit` (Python) zostają jako osobne produkty na hosta czy są archiwizowane, gdy wersje w KarmazynOs dogonią funkcje?
2. TLS do strumieni HTTPS: własna implementacja czy wyjątek od zasady własnych crate'ów (R3)?
3. ~~Czy listę stacji domyślnych trzymać w ziarnie czy w Karmin_DB?~~ Decyzja 2026-12-28: **Karmin_DB** (wspólna dla wielu płyt). Stacja = bąbel `radio_<nazwa>` z polami `typ = "radio_stacja"`, `nazwa`, `adres`, `kraj` w świecie `karmin_radio` (ustawienie `baza`). `radio domyslne` czyta listę tunelem Cynober do `radio:wyniki`, `radio udostepnij <nr|nazwa>` publikuje stację. Stacje domyślne Radiozaura do zasiania (wszystkie po `http`): RMF FM `http://195.150.20.242:8000/rmf_fm`, Nowy Świat `http://stream.rcs.revma.com/ypqt40u0x1zuv`, Polskie Radio 24 `http://stream3.polskieradio.pl:8902/` — z płyty: `radio dodaj <nazwa> <adres>` + `radio udostepnij <nazwa>`.
4. ~~Jak długo żyje zagrana ramka?~~ Decyzja 2026-12-21: (b) atom 1 s. Atomów ok. 84 zamiast ok. 4200; bajtów w Store wciąż ok. 84 s PCM (ok. 15 MB przy radiu). Gdyby to było za dużo: (a) niskie T zagranego atomu przez `atom_set_t` (znika w najbliższej epoce, bez `cofnij`) albo (c) osobne tempo stygnięcia (prawo substratu, rodzina `max_age`, N1).
5. ~~Jak wyłączyć dźwięk z zapisu świata?~~ Decyzja 2026-12-21: (a) świat bez atomów nieosiągalnych (D3).
