# Radiozaur i AstraEdit w KarmazynOs — plan

**Stan:** 2026-12-21 · gałąź `feat/dzwiek-atomy` · **Mapa:** [`ROADMAP.md`](ROADMAP.md) · **Kanon:** [`KANON.md`](KANON.md)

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
| ramka PCM (20 ms) | atom `s = "ramka"`, `e = numer`, ładunek = próbki i16 LE, związany jako `f<numer>` |
| format | atom `format`, `e = "44100x2"` |
| kursor odtwarzania i zapisu | atomy `glowica` i `ogon` (licznik w ładunku) |

Prawo zamiast bufora pierścieniowego:

- **reach = czy.** Ramka czekająca w kolejce jest związana, więc żyje, nawet zimna (retained TOMB). Odtworzenie odwiązuje ramkę.
- **T = kiedy.** Odczyt przy odtwarzaniu grzeje atom. Zagrana ramka stygnie co epokę i znika (vacuum), gdy spadnie do TOMB. Pamięć odtwarzacza ogranicza prawo Store, nie stała w kodzie: przy domyślnych ustawieniach (epoka co 5 ramek) żyje naraz ok. 240 atomów, niezależnie od długości nagrania.
- **`cofnij`** wiąże z powrotem zagrane ramki, które jeszcze nie wystygły. Zasięg cofania wynika z T (ok. 4 s przy epoce 100 ms), a nie z rozmiaru bufora.
- **Koniec** = bąbel przestaje być korzeniem. Ramki stygną i znikają same.

Tokeny wartości atomów dźwięku są równe 0, bo haki `env_of` gości (Lua, Lisp) czytają tokeny jako swoje środowiska.

Źródła: `Sinus`, `Wav` (RIFF PCM 16 bit); dalej MP3 i strumień HTTP. Wyjścia: `Pamiec`, `PlikWav`, `systemowe` (Windows hosta: winmm `waveOut`; płyta: plan, §3).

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

Epoka płyty trwa 2000 ms (`KARMAZYN_TICK_MS`), a karta dźwiękowa potrzebuje ramki co 20 ms. Dlatego:

- **Wyjście** (wątek nośnika w Rust) bierze ramki z bąbla strumienia we własnym tempie. Tempo wyznacza urządzenie (`zapisz` blokuje).
- **Epoka** jest jednostką prawa: tick Store chłodzi zagrane ramki. Odtwarzacz w shellu nie robi własnych ticków, tylko korzysta z epok PID 1. Okno kolejki trzeba więc liczyć od długości epoki, żeby zagrane ramki nie zalegały (do ustalenia przy wpięciu, §4 krok D3).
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

1. **DNS.** Na płycie nikt dziś nie rozwiązuje nazw (ROADMAP T1). Bez tego działa tylko adres IP stacji.
2. **TLS.** Część stacji i Radio-Browser działają po HTTPS. Na start: tylko `http://` (Radio-Browser odpowiada też po HTTP). TLS wymaga osobnej decyzji (własny crate czy obcy) i przeglądu z §5 polityki bezpieczeństwa.
3. **Sieć z zewnątrz** to nowa powierzchnia ataku: dekoder MP3 parsuje dane od obcego serwera w PID 1. Dekoder musi być bez `unsafe`, z limitami rozmiarów i fuzzem przed wpięciem w płytę (SECURITY_POLICY §5).

---

## 3. Dźwięk na płycie

Jądro `linux-virt` 6.18 ma moduły `snd`, `snd-timer`, `snd-pcm`, `snd-hda-core`, `snd-hda-codec`, `snd-hda-codec-generic`, `snd-hda-intel` i `virtio_snd` (sprawdzone w `linux-virt-6.18.67-r0.apk`).

- Wyjście nośnika: surowe ioctl na `/dev/snd/pcmC0D0p` (`SNDRV_PCM_IOCTL_HW_PARAMS`, `PREPARE`, `WRITEI_FRAMES`), bez libasound. Ok. 200 linii w `wyjscie.rs` pod `cfg(target_os = "linux")`.
- Moduły dokłada `scripts/extract_virt_kernel.py` (kolejność zależności), a `build_linux_shell.ps1` pakuje je do initramfs.
- **Bramka `qemu_audio.ps1`:** QEMU z `-audiodev wav,id=a,path=out\audio.wav -device virtio-sound-pci,audiodev=a` (albo `intel-hda` + `hda-duplex`). Płyta gra sinus 440 Hz, a skrypt sprawdza nagrany plik: długość i dominującą częstotliwość (FFT albo liczenie przejść przez zero). Bramka negatywna: zły format / brak urządzenia = czytelny błąd, PID 1 żyje.

---

## 4. AstraEdit w konsoli

Shell ma już edytor (`native/karmazyn_shell/src/editor.rs`, 670 linii): `edit <etykieta>` i `edit <katalog>/<plik>` edytują atom `src` bąbla kodu albo plik w bąblu `fs`. Logika (bufor, klawisze, rysowanie) jest oddzielona od terminala, więc AstraEdit nie powstaje od zera. Rośnie z tego edytora.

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
| D2 | Wyjście ALSA (ioctl) + moduły `snd` w płycie | D1 | `qemu_audio.ps1` (sinus w nagranym WAV) |
| D3 | Polecenie `dzwiek` w shellu + wątek wyjścia + epoki PID 1 | D2 | `qemu_audio.ps1` z `dzwiek sinus` z konsoli |
| D4 | `karmazyn_mp3`: Layer III (MPEG-1/2/2.5, CBR/VBR), bez `unsafe` | — | wektory zgodności ISO 11172-4 (błąd RMS), fuzz krótkich i uciętych ramek |
| R1 | `karmazyn_radio`: HTTP/1.1 + ICY, stacje jako atomy | D3, D4, DNS (T1) | serwer testowy na hoście (`python -m http.server` z plikiem MP3 i nagłówkami ICY) → `qemu_audio.ps1 -Radio` |
| R2 | Radio-Browser, ulubione, skóra Lua `radio`, servitor `radio` | R1 | jak R1 + wyszukiwanie z atrapą API |
| R3 | TLS (decyzja: własny czy obcy) | R1 | osobny plan |
| A1 | `karmazyn_astra` wydzielony z `editor.rs`, shell używa crate'a | — | testy `editor.rs` przeniesione; `qemu_serial.ps1` (edit) |
| A2 | Funkcje z AstraEdit 4.7 (szukaj/zamień, składnia, nawiasy, komentarze) | A1 | testy logiki + `qemu_vga.ps1` (zrzut ekranu) |
| A3 | Skóra `astra` w Lua (menu, pliki w `fs`, F5 = `run`) | A2 | `qemu_disk.ps1` (plik przez restart) |
| G | Grafika: framebuffer/DRM rysuje tę samą siatkę widoku i listę stacji | A2, R2 | osobny plan |

Każdy krok to osobna gałąź z PR. Przed wpięciem czegokolwiek w płytę obowiązuje lista z §5 [`SECURITY_POLICY.md`](SECURITY_POLICY.md).

## 6. Otwarte pytania

1. Repozytoria `Radiozaur` i `Astraedit` (Python) zostają jako osobne produkty na hosta czy są archiwizowane, gdy wersje w KarmazynOs dogonią funkcje?
2. TLS do strumieni HTTPS: własna implementacja czy wyjątek od zasady własnych crate'ów (R3)?
3. Czy listę stacji domyślnych trzymać w ziarnie (`lua_bin/`, wchłaniane raz) czy w Karmin_DB (wspólna dla wielu płyt)?
