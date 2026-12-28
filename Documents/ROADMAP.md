# Mapa drogowa — KarmazynOs (płyta)

**Stan:** 2026-12-28 · `main` @ `2993c2f` · **Kolejka sesji i szczegóły:** [`SESSION_CONTINUE.md`](SESSION_CONTINUE.md) · **Kanon:** [`KANON.md`](KANON.md) · **Bezpieczeństwo:** [`SECURITY_POLICY.md`](SECURITY_POLICY.md)

Jedna strona kierunku: co dalej, w jakiej kolejności, od czego zależy i jaka bramka zamyka etap. Szczegóły są w planach, do których odsyła. Etap jest zamknięty dopiero z zieloną bramką (KANON §9).

---

## Gdzie jesteśmy

Płyta `out/KarmazynOS.iso` startuje jądro Linuksa jako nośnik, a PID 1 to `karmazyn_shell` ze Store (T×reach). Świat KAFD jest szyfrowany na dysku, a klucz chroni hasło. Karmin_DB jest dostępny przez Cynober-Secure-1.3. Agent Karmin_Ae ma podpisane odpowiedzi. Sieć ma adres statyczny albo DHCP z odnowieniem przez servitor. Działa polityka bezpieczeństwa z trybem ścisłym. PID 1 rozwiązuje nazwy (DNS). Płyta gra radio internetowe (HTTP/ICY, własny MP3, katalog Radio-Browser, stacje domyślne z Karmin_DB, wznawianie przez servitor), a edytor `edit` jest crate'em AstraEdit z kolorami składni (PR #154). Wszystkie bramki QEMU są zielone.

---

## Teraz — domknąć to, co zaczęte

| # | Etap | Zależy od | Bramka | Plan |
|---|------|-----------|--------|------|
| T1 | **Sieć: reszta faz 1–2.** DNS ✅ (2026-12-28: resolver PID 1 `dns.rs`, `net dns`, `db connect <nazwa>`). Zostało: `net route` (netlink `RTM_GETROUTE`, bez `/proc`), `net status <iface>` | — | `qemu_net.ps1`, `qemu_net.ps1 -Dhcp` | [`net_stack_plan.md`](net_stack_plan.md) |
| T2 | **Bramka dla ścieżek DHCP bez testu.** Gdy serwer milczy przy odnowieniu, płyta przechodzi do DISCOVER i czeka 60 s przed kolejną próbą. Potrzebny jest serwer DHCP, który milknie (slirp zawsze odpowiada) | T1 | nowy wariant `qemu_net.ps1` | `net_stack_plan.md` |
| T3 | **Decyzje otwarte:** domyślne DHCP bez `KARMAZYN_IP`; `KARMAZYN_SECURITY=strict` w `grub.cfg` płyty; `*_MASTER_KEY_FILE` jako osłabienie (§5.1 polityki) | użytkownik | — | `SESSION_CONTINUE.md` § Do decyzji |
| T4 | **Agent z modelem konwersacyjnym.** Potrzebny backend (Ollama `gemma3:4b` albo klucz do chmury). Do sprawdzenia: długie odpowiedzi, polskie znaki, role w świecie `karmin_ae` | instalacja poza repo | `qemu_agent.ps1` z prawdziwym LLM | `SESSION_CONTINUE.md` pkt 0 |

## Następnie — fundamenty pod kolejne warstwy

| # | Etap | Zależy od | Bramka | Plan |
|---|------|-----------|--------|------|
| N1 | **Obserwatorzy — fundament w substracie.** `max_age` w natywnym prawie Store (rozpad po wieku w epokach, niezależny od T) i widok w dół od korzenia `B_u`. Tożsamości i logowanie przychodzą później | — | testy substratu, `stage1_verify`, `stage2_verify` | [`obserwatorzy.md`](obserwatorzy.md) |
| N2 | **Python czyta dziennik świata** (`.kafs` w DBase `load_documents`). Bez tego zmiany zrobione po ostatnim `sync` są niewidoczne dla Pythona | — | `cross_check.py`, testy DBase | `SESSION_CONTINUE.md` pkt 4 |
| N3 | **Bramki zgodności w CI:** `cross_check.py` i `live_check.py` z checkoutem DBase | dostęp CI do DBase | `gate.yml` | `SESSION_CONTINUE.md` pkt 6 |
| N4 | **Media z `k$`.** Polecenia `db put` / `db get` dla atomów. Najpierw trzeba ustalić źródło i cel w pojęciach Karmazyna | — | `qemu_net.ps1` z put/get | `SESSION_CONTINUE.md` pkt 3 |
| N5 | **Radiozaur i AstraEdit jako ministrowie.** Dźwięk na atomach (ramka PCM = atom) ✅ D1; wyjście ALSA na płycie ✅ D2; atom 1 s, gra w tle, świat tylko z osiągalnych ✅ D3; własny dekoder MP3 (MPEG-1/2/2.5) ✅ D4; radio HTTP/ICY ✅ R1; R2: Radio-Browser, playlisty, głośność, servitor `radio`, stacje domyślne z Karmin_DB ✅ — zostały skóra Lua (decyzja o prymitywach z argumentami) i kliknięcia katalogu; edytor: A1 crate `karmazyn_astra` ✅, A2a składnia/szukanie (PR #154), dalej A2b, A3; R3 TLS — decyzja | DNS ✅ | `cargo test` crate'ów, `qemu_audio.ps1`, `qemu_audio.ps1 -Radio` | [`RADIOZAUR_ASTRAEDIT.md`](RADIOZAUR_ASTRAEDIT.md) |

## Później — duże etapy

| # | Etap | Zależy od | Bramka | Plan |
|---|------|-----------|--------|------|
| P1 | **Faza 3 HSS — servitor `hss`.** Droga pytania: `/dev/hss` → PID 1 → atom pytania → `code.wake('hss')` → krok servitora → odpowiedź do modułu | decyzje: długość epoki, API hosta (HMAC z keyringu); wzór prymitywu: `host_fn` (Z5 polityki) | zgodny hint przechodzi, zły hint i brak sesji nie | [`linux_hss_roadmap.md`](linux_hss_roadmap.md) |
| P2 | **Obserwatorzy — tryby i tożsamości:** obserwator i superobserwator, tryb nadzwyczajny jako warunek przestrzeni Φ z twardym `max_age`, mapowanie na role Karmin_DB | N1 + decyzje w planie | do ustalenia w planie | `obserwatorzy.md` |
| P3 | **Kompilacja Rusta z płyty** zgodnie z kontraktem substratu: `rustc` i sysroot na płycie, biblioteka prawa poza statycznym `/init`, wynik w tym samym Store | — | program Rust z płyty woła Store PID 1; `qemu_disk` po restarcie | `SESSION_CONTINUE.md` pkt 2, [`rust_roadmap_tech.md`](rust_roadmap_tech.md) |
| P4 | **WiFi** (`mac80211_hwsim`, servitor `wifi`), potem **Bluetooth PAN** | T1 | `wifi scan/connect`, Cynober przez `wlan0`; `bnep0` z DHCP | `net_stack_plan.md` fazy 3–4 |
| P5 | **Audyt reszty:** `holo/holoPhiHss.c`, `holo_lsm.c` (netlink), serwer DBase, `toolchain/kcc` | — | poprawki z bramkami negatywnymi (§5.7 polityki) | `SECURITY_POLICY.md` §4 |

## Poza mapą (świadomie odłożone)

- Zaufany rozruch: Secure Boot, podpis obrazu, hasło GRUB. Bez tego tryb ścisły chroni tylko przed dopisaniem zmiennej, a nie przed podmianą obrazu.
- Licznik poza dyskiem do wykrywania cofnięcia świata. Samobudowa ISO na płycie, własne jądro, faza G (Store bez nośnika).
- Prawdziwy sprzęt: DHCP, klawiatura USB, firmware WiFi.
- Hybryda podpisów `ed25519+mldsa65` w Cynober 1.3.x ([`POSTQUANTUM.pl.md`](POSTQUANTUM.pl.md)).

---

## Zasady prowadzenia

- Każdy etap to osobna gałąź z PR. Przegląd i połączenie są na prośbę. Bramka QEMU idzie przed PR.
- Zmiana w płycie przechodzi listę z §5 polityki bezpieczeństwa.
- Konstrukcja według KANON: element systemu jest bąblem i atomami, życiem rządzi T×reach. Demon to servitor, a zdarzenie nośnika działa przez T.
- Ta mapa zmienia się, gdy etap się zamyka albo zmienia się kolejność. Kolejka jednej sesji żyje w `SESSION_CONTINUE.md`.
