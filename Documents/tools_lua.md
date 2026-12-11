# Jak pisać narzędzie Lua na KarmazynOS

**karmazyn_lua 1.0.0** · host API `karmazyn._VERSION` = **1.0.0** (frozen on 1.x)

**Sandbox = bąbel.** Skrypt nie widzi dysku hosta. Widzi **global `karmazyn`**
wstrzyknięty przez hosta przy starcie bootu.

## Uruchomienie

```bash
# lista narzędzi
python karmazyn_boot.py
karmazyn> :tool

# konkretne narzędzie (lua_bin/<name>.lua)
karmazyn> :tool ls
karmazyn> :tool whoami
```

Na płycie (`k$`) narzędzie jest bąblem z etykietą, nie plikiem w `bin/` ani `lib/`.
Katalog `lua_bin/` (albo `KARMAZYN_LUA_BIN`) jest ziarnem startowym: przy starcie
shell wchłania brakujące etykiety do świata i dalej woła tylko bąble.
`require('mat')` działa, gdy wołający ma powiązanie `code.link('suma','mat')`
albo biblioteka jest jego rodzicem. Skórka `karmazyn>` na hoście nadal
uruchamia pliki z `lua_bin/`.

Ścieżka ziarna: `KARMAZYN_LUA_BIN` lub monorepo `lua_bin/`.

## Minimalny skrypt

```lua
-- lua_bin/hello_tool.lua
local atoms = karmazyn.list_atoms()
print("atomów: " .. #atoms)
```

```text
karmazyn> :tool hello_tool
```

## API hosta (`karmazyn.*`) — surface v1

| Funkcja | Opis |
|---------|------|
| `read_line(prompt)` | wczytaj linię (REPL / kolejka testowa) |
| `list_atoms([state])` | tablica proxy atomów (`HOT`/`WARM`/…) |
| `get_atom(id)` | proxy lub nil |
| `create_atom(id, S, E, T [, tracer])` | tworzy atom; `tracer` = energia sondy (Lorentz) |
| `delete_atom(id)` | usuwa |
| `clone_atom(src, dst)` | kopia |
| `consolidate(id)` | bąbel trwały (root) |
| `step(n)` / `get_epoch()` | ticki / epoki sesji |
| `get_temperature()` | proxy „ciepła” systemu |
| `get_resources()` | `store.stats()` (+ flagi `lorentz_bridge` / `mrc` gdy most) |
| `recall(query, k)` | rezonans **Lorentza \(R\)** (fallback HRR / substring) |
| `get_similarity(id1, id2)` | \(R\) Lorentza (treść + tracer) |
| `set_context(id)` | atom-sonda systemu (retencja GC / MRC) |
| `get_tracer(id)` / `set_tracer(id, energy)` | odczyt / zapis sondy |

Most Lorentza: [MAZUR_CRYSTAL.md](MAZUR_CRYSTAL.md) · `KARMAZYN_MAZUR=0` wyłącza.
| `list_bubbles()` | bąble z etykietą + `content` |
| `list_agents()` / `spawn_agent` / `delete_agent` | rejestr **sesji** (nie Store, nie procesy OS) |
| `list_holograms()` / `create_hologram` | etykiety **sesji** (nie HRR) |
| `generate_from_idea` | **wycofane** — zawsze nil (stary 16D EriAmo) |
| `clear_screen()` / `sleep(sec)` | UI terminala |
| `ui.progress_bar(v, max, width)` | pasek tekstowy |
| `ui.draw_frame(title, lines)` | ramka tekstowa |
| `fs.read/write/list/delete` | pliki w Store (bąbel `fs`): katalog to bąbel, plik to atom. Przechodzą przez `save` i `sync`. Rodzaj `lua` uruchamia `run` |
| `code.read/write/link` | kod: bąbel o etykiecie, źródło w atomie `src`. `link(od, do)` wiąże wołającego z biblioteką. `write` czyści `package.loaded` |
| `code.wake(etykieta)` | budzi bąbel kodu (servitor): `src` dostaje co najmniej T_INIT, więc w najbliższej epoce robi krok. `false` = brak bąbla |
| `tool <etykieta>` (shell) | woła bąbel kodu. `require` w środku widzi bibliotekę powiązaną z tym bąblem albo leżącą na drodze rodzica |
| `nano <etykieta>` | edycja źródła bąbla: puste linie zostają, przed zapisem sprawdzenie składni, `.set N tekst` podmienia linię. `--temp` zostaje w cache |
| `edit <etykieta>` (polecenie shella) | edytor z kursorem na płycie: strzałki, Home/End, PgUp/PgDn, ^S zapis, ^Q wyjście, ^K usuń linię, ^L odśwież; rysuje tylko zmienione wiersze; przy zapisie sprawdza składnię Lua |
| `edit <katalog>/<plik>` | ten sam edytor dla pliku w bąblu `fs`. Nazwa `.lua` albo istniejący rodzaj `lua` zapisuje program. Plik wraca ze światem (KAFX). Jawna kopia w `/data/fs/<katalog>/<plik>` powstaje tylko z `KARMAZYN_FS_MIRROR=1` (poza szyfrowaniem) |
| `run <katalog>/<plik> [arg...]` | uruchamia plik rodzaju `lua` w tym samym Store. Argumenty idą w `...`. Z `KARMAZYN_FS_MIRROR=1`: brak pliku w Store, a jest kopia na `/data/fs`, wciąga ją do Store; bez tej zmiennej pliki spoza świata nie wchodzą. Notatka (`txt`) i wynik `kcc` nie wstają |
| autosync | shell sam zapisuje Store na dysk po każdym poleceniu (i epoce zegara), które zmieniło treść (atomy S/E/token/payload, bąble, powiązania); samo grzanie odczytem nie pisze. Zapis jest przyrostowy: zmienione dokumenty idą ramkami KAFS (KX1) do dziennika `<świat>.kafs` obok migawki `<świat>.kafd`, usunięte jako puste ramki; odczyt = migawka + dziennik. `sync` robi pełną migawkę (z temperaturami) i zeruje dziennik; to samo, gdy dziennik przerośnie migawkę (min. 256 KiB). `KARMAZYN_AUTOSYNC=0` wyłącza |
| trwałość (płyta) | Store zapisywany jako świat DBase (KAFD w kopercie KAFX) w `/data/cynober/worlds/karmazyn.kafd` na ext4 (`/dev/vda` → `/data`); pusty dysk dostaje sam ext3 z dziennikiem JBD2 (po twardym wyłączeniu jądro odtwarza dziennik), inny tylko przez `disk format`; dyski ext2 sprzed dziennika zostają czytelne; klucz węzła `/data/cynober/master.key`; na hoście `KARMAZYN_WORLD=<plik.kafd>` |
| `db` (polecenie shella) | połączenie z Karmin_DB: `db connect <host> [port]`, `db <zapytanie KarminQL>`, `db info`, `db close`, `db kim`, `db znane`, `db zapomnij <host:port|node_id>`; tunel Cynober-Secure-1.3 (ECDH albo HSS `proto`/`standard`/`production`, + podpis węzła Ed25519, HSL, PSK, QKD, media przez ramki KAFS: `kafs=` w `db info`). Nieznany serwer: pytanie o odcisk na terminalu i pin w `/data/cynober/znane_wezly.json`; bez terminala odmowa. Klucz węzła: `/data/cynober/node_key.kafx` (bez dysku — tylko do końca sesji). Na płycie adres z `KARMAZYN_IP` / `KARMAZYN_GW` (grub.cfg, QEMU: host = 10.0.2.2). `KARM_PSK`, `KARM_HSS_PROFILE` i `server_pk` z aktywnego profilu w `/data/cynober/client.json` (obok `master.key`); brak pliku zostawia ECDH. Zmienna środowiska ma pierwszeństwo przed plikiem |
| `servitor` (polecenie shella) | servitor (nie demon) to bąbel kodu w gościu, nie proces. `servitor up <etykieta>` wiąże atom `src` bąbla z korzeniem `servitory` (reach = czy) i daje mu T_INIT; `servitor down` odpina. W każdej epoce servitor robi krok, gdy `src` jest HOT albo WARM (T = kiedy). Grzeje tylko praca: chunk zwraca `true` = pracował (grzeje `src`), nic = bezczynny (nie grzeje: stygnie i zasypia), `false` = skończył (wychodzi z zasięgu); błąd nie grzeje. `karmazyn.code.wake(etykieta)` budzi: podnosi T do T_INIT. Epoki płyną same co `KARMAZYN_TICK_MS` (PID 1: 2000 ms z `grub.cfg`; 0 = tylko `tick`/`settle`), na hoście tylko `tick`/`settle`. Krok servitora nie czyta klawiatury. Samo `servitor` pokazuje stan i T |
| `dziennik [n]` (polecenie shella) | wpisy startu, poleceń i servitorów: atomy (E=`dziennik`) powiązane z korzeniem `dziennik`. Ponad 200 wpisów najstarsze są odpinane i zbiera je vacuum. Wpisy nie budzą autosync; na dysk idą z najbliższym zapisem świata |
| `czas` (polecenie shella) | stempel czasu jako atom `stempel` w korzeniu `czas`, w świecie KAFD: cofnięty zegar to ostrzeżenie i stempel stoi. `KARMAZYN_NTP=host[:port]` dodaje jedno zapytanie SNTP (rozjazd > 2 s to ostrzeżenie, zegar zostaje) |
| `cache.read/write` | mini cache w pamięci sesji |

### Proxy atomu

```lua
local a = karmazyn.get_atom("x")
print(a.id, a.S, a.E, a.state, a.get_T())
a.set_E("nowe")
a.refresh()
a.set_state("HOT")   -- HOT|WARM|COLD|TOMB
a.consolidate()
```

## Zasady

1. **Nie zakładaj** `dofile` / `io.open` / `os.execute` — ich nie ma.
2. I/O użytkownika → `karmazyn.read_line` (host może wstrzyknąć kolejkę).
3. Trwałość między restartami → `consolidate` / bąble-korzenie, nie pliki OS.
4. Na płycie narzędzie to bąbel kodu. Etykieta bez `/`, `\`, `@` i białych znaków. Źródło leży w atomie `src` (E = `lua`). `tool <etykieta>` odpala chunk od nowa; argumenty idą w `...`. Samo `tool` wypisuje etykiety.
5. `require(nazwa)` na płycie szuka po kolei: bąbel kodu widoczny z wołającego (powiązanie albo rodzic), potem `package.preload`, potem katalog projektu. Ziarno `lua_bin` do preloadu nie wchodzi. Wpis z bąbla kodu w `package.loaded` zostaje, dopóki kolejny wołający nadal ten bąbel widzi.
6. Skórka `karmazyn>` na hoście nadal uruchamia plik `lua_bin/<nazwa>.lua` przez `:tool <nazwa>` (chunk, zwrot modułu jest opcjonalny).

## Testy smoke

```bash
cd software
python test_host_tools.py -v
```

## Status

**Macierz live:** [lua_bin_status.md](lua_bin_status.md) · `python software/lua_bin_matrix.py`

| Wynik | Narzędzia |
|-------|-----------|
| **pass** | ls, cat, touch, rm, cp, mv, df, free, du, find, grep, stat, step, whoami, uptime, clear, man, ps, kill, lsh, lsb, kedit, consolidate, ping, recall |
| **skip** | `top`, `nano` (pętla/edytor); `idea` (wycofane 16D); starlink* (osobny seed) |

`generate_from_idea` = wycofane. `ps`/`lsh` = sesja, nie jądro.
