//! Interfejs do agenta Karmin_Ae przez Karmin_DB (Cynober).
//!
//! agent pytaj <tekst>   — wyślij zapytanie do Karmin_Ae; zapisuje id w Store
//! agent czytaj          — odczytaj odpowiedź z Karmin_DB (jeśli gotowa)
//! agent status          — pokaż stan ze Store (bez połączenia z DB)
//! agent czyść           — usuń swoją wiadomość z Karmin_DB po przeczytaniu
//!
//! Szyna wiadomości: bąbel "km_<id>" w Karmin_DB z polami:
//!   typ       = "karmazyn_zapytanie"
//!   tekst     = <treść pytania>
//!   status    = "oczekuje" → "przetwarza" → "gotowe" / "błąd"
//!   odpowiedź = <tekst odpowiedzi>  (pojawia się, gdy gotowe)
//!   czas      = <unix timestamp>
//!
//! Bąbel leży we wspólnym świecie Karmin_DB (`KARMAZYN_AGENT_WORLD`, domyślnie
//! `karmin_ae`; listener: `KM_WORLD`). Bez świata każde połączenie TCP ma własny,
//! efemeryczny magazyn i listener nie widzi pytań płyty. Przed każdą kwerendą
//! agent wysyła osobne `WYBIERZ ŚWIAT` (serwer nie przyjmuje go jako linii
//! skryptu), więc sesja `db` płyty zostaje potem w tym świecie.
//!
//! Lokalny Store: bąbel `agent`, powiązania:
//!   id        → ostatnie wysłane id (E=`agent_id`)
//!   pytanie   → treść pytania (E=`agent_q`)
//!   odpowiedź → odebrana odpowiedź (E=`agent_a`)
//!   stan      → "oczekuje"/"gotowe"/"błąd" (E=`agent_stan`)

use crate::Outcome;
use karmazyn_substrate::{BubbleId, Store, T_INIT};
use std::cell::RefCell;
use std::time::{SystemTime, UNIX_EPOCH};

pub const LABEL: &str = "agent";
const E_ID: &str = "agent_id";
const E_Q: &str = "agent_q";
const E_A: &str = "agent_a";
const E_STAN: &str = "agent_stan";

// ── Store ────────────────────────────────────────────────────────────────────

fn bubble(store: &Store) -> Option<BubbleId> {
    store
        .bubble_ids()
        .into_iter()
        .filter(|b| store.bubble_label(*b).as_deref() == Some(LABEL))
        .max()
}

fn ensure_bubble(store: &Store) -> BubbleId {
    bubble(store).unwrap_or_else(|| {
        let b = store.bubble_new(LABEL, None);
        store.set_root(b);
        b
    })
}

fn read_binding(store: &Store, bid: BubbleId, name: &str) -> Option<String> {
    let bindings = store.bubble_bindings(bid)?;
    let aid = bindings.into_iter().find(|(n, _)| n == name)?.1;
    let payload = store.atom_payload(aid)?;
    String::from_utf8(payload).ok()
}

fn write_binding(store: &Store, bid: BubbleId, name: &str, e: &str, text: &str) {
    store.unbind(bid, name);
    let aid = store.atom_new(LABEL, e, T_INIT);
    store.atom_set_guest(aid, 0, Some(text.as_bytes().to_vec()));
    let _ = store.bind(bid, name, aid);
}

// ── KarminQL ─────────────────────────────────────────────────────────────────

pub(crate) fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\n', '\r'], " ")
}

/// Odwrotność `esc`: KarminQL zostawia `\"` i `\\` w zapisanej wartości dosłownie.
pub(crate) fn unesc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some(n @ ('"' | '\\')) => out.push(n),
                Some(n) => {
                    out.push('\\');
                    out.push(n);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Pole bąbla z wyniku `WYPISZ "…" Z "bąbel"` (akcja PROJECT: pola są w `data`;
/// `status` na poziomie wyniku to stan zapytania, nie pole bąbla).
fn project_field(rows: &[serde_json::Value], name: &str) -> Option<String> {
    rows.iter()
        .filter_map(|r| r.get("data"))
        .find_map(|d| d.get(name).and_then(|v| v.as_str()))
        .map(unesc)
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Identyfikator wiadomości: 128 losowych bitów (hex). Wcześniej czas w ns
/// + 16 bitów — dało się go odgadnąć i podłożyć odpowiedź pod cudze pytanie.
fn new_msg_id() -> Result<String, String> {
    let mut r = [0u8; 16];
    getrandom::getrandom(&mut r).map_err(|e| format!("agent: losowość: {e}"))?;
    Ok(r.iter().map(|b| format!("{b:02x}")).collect())
}

/// Tekst z Karmin_DB do terminala: znaki sterujące (ESC i reszta C0 poza
/// `\n` i `\t`, DEL, C1) zamienione na U+FFFD. Odpowiedź pisze ktoś spoza
/// płyty; sekwencje ANSI/OSC mogłyby przestawić terminal, podmienić tytuł
/// albo ukryć tekst.
fn safe(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\n' | '\t' => c,
            c if c.is_control() => '\u{fffd}',
            c => c,
        })
        .collect()
}

// ── podpis odpowiedzi ────────────────────────────────────────────────────────
//
// Listener (Karmin_Ae) podpisuje odpowiedź kluczem swojego węzła (Ed25519) i
// zapisuje w bąblu pola `klucz` (pk hex) i `podpis` (hex). Płyta przyjmuje
// stan końcowy tylko z ważnym podpisem zaufanego węzła: bez tego każdy klient
// świata szyny mógł wpisać "gotowe" i dowolną odpowiedź.

const ANSWER_DOMAIN: &[u8] = b"karmazyn-agent-answer-v1\0";

/// Treść podpisu: domena, potem pola z długością (u32 BE) w UTF-8 — jak
/// `answer_message` w `karmazyn_listener.py`. Nazwa bąbla i pytanie wiążą
/// odpowiedź z tym jednym zapytaniem.
fn answer_message(world: &str, bubble: &str, question: &str, status: &str, answer: &str) -> Vec<u8> {
    let mut out = ANSWER_DOMAIN.to_vec();
    for f in [world, bubble, question, status, answer] {
        out.extend((f.len() as u32).to_be_bytes());
        out.extend_from_slice(f.as_bytes());
    }
    out
}

/// Pytanie tak, jak listener je odczytał: `esc` zamienia końce linii na spacje.
fn wire_question(q: &str) -> String {
    q.replace(['\n', '\r'], " ")
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()))
        .collect()
}

/// Węzeł, którego podpis przyjmujemy: `KARMAZYN_AGENT_NODE` (node_id hex),
/// inaczej uwierzytelniony (przypięty) serwer Karmin_DB tej sesji — listener
/// działa na węźle serwera i dzieli jego klucz.
fn trusted_node(db: &RefCell<Option<karmazyn_cynober::Client>>) -> Option<String> {
    if let Some(n) = std::env::var("KARMAZYN_AGENT_NODE")
        .ok()
        .map(|v| v.trim().to_lowercase())
        .filter(|v| !v.is_empty())
    {
        return Some(n);
    }
    db.borrow()
        .as_ref()
        .and_then(|c| c.info.server.as_ref().map(|p| p.node_id.clone()))
}

/// Sprawdza podpis odpowiedzi. `Err` z powodem do pokazania.
fn verify_answer(
    trusted: Option<&str>,
    pk_hex: Option<&str>,
    sig_hex: Option<&str>,
    msg: &[u8],
) -> Result<(), String> {
    let trusted = trusted.ok_or(
        "brak zaufanego węzła (serwer bez uwierzytelnienia 1.3; ustaw KARMAZYN_AGENT_NODE)",
    )?;
    let (Some(pk_hex), Some(sig_hex)) = (pk_hex, sig_hex) else {
        return Err("odpowiedź bez podpisu".into());
    };
    let pk: [u8; 32] = unhex(pk_hex)
        .and_then(|b| b.try_into().ok())
        .ok_or("zły klucz w odpowiedzi")?;
    let sig = unhex(sig_hex).ok_or("zły podpis w odpowiedzi")?;
    if karmazyn_cynober::identity::node_id_of(&pk) != trusted {
        return Err("odpowiedź podpisana przez inny węzeł niż zaufany".into());
    }
    if !karmazyn_cynober::identity::verify(&pk, msg, &sig) {
        return Err("podpis nie zgadza się z odpowiedzią".into());
    }
    Ok(())
}

/// Wspólny świat szyny (płyta i listener muszą go wybrać oba).
fn agent_world() -> String {
    std::env::var("KARMAZYN_AGENT_WORLD")
        .ok()
        .map(|w| w.trim().to_string())
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| "karmin_ae".into())
}

fn db_query(
    db: &RefCell<Option<karmazyn_cynober::Client>>,
    kql: &str,
) -> Result<Vec<serde_json::Value>, String> {
    // Serwer rozpoznaje WYBIERZ ŚWIAT tylko jako osobne zapytanie, nie linię skryptu.
    let attach = format!("WYBIERZ ŚWIAT \"{}\"", esc(&agent_world()));
    run_query(db, &attach)?;
    run_query(db, kql)
}

fn run_query(
    db: &RefCell<Option<karmazyn_cynober::Client>>,
    kql: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let res = db
        .borrow_mut()
        .as_mut()
        .ok_or("agent: brak połączenia z Karmin_DB (`db connect`)")?
        .query(kql)
        .map_err(|e| format!("agent: db: {e}"))?;
    if let Some(err) = res.get("error") {
        return Err(format!("agent: KQL error: {err}"));
    }
    let results: Vec<serde_json::Value> = res
        .get("results")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default();
    // np. brak uprawnień do świata albo zła składnia — nie udawaj sukcesu
    if let Some(e) = results
        .iter()
        .find(|r| r.get("status").and_then(|s| s.as_str()) == Some("error"))
    {
        let msg = e.get("message").and_then(|m| m.as_str()).unwrap_or("błąd");
        return Err(format!("agent: Karmin_DB: {msg}"));
    }
    Ok(results)
}

fn db_exec(db: &RefCell<Option<karmazyn_cynober::Client>>, kql: &str) -> Result<(), String> {
    db_query(db, kql)?;
    Ok(())
}

// ── polecenia ─────────────────────────────────────────────────────────────────

pub fn agent_cmd(
    store: &Store,
    db: &RefCell<Option<karmazyn_cynober::Client>>,
    parts: &[&str],
) -> Outcome {
    let sub = parts.get(1).copied().unwrap_or("");
    match sub {
        "pytaj" => cmd_pytaj(store, db, parts),
        "czytaj" => cmd_czytaj(store, db),
        "status" => cmd_status(store),
        "czyść" | "czysć" | "czysc" => cmd_czysć(store, db),
        "" | "pomoc" | "help" => {
            println!("agent pytaj <tekst>   — wyślij zapytanie do Karmin_Ae");
            println!("agent czytaj          — odczytaj odpowiedź");
            println!("agent status          — pokaż stan ze Store");
            println!("agent czyść           — usuń wiadomość z Karmin_DB");
            Outcome::Ok
        }
        _ => {
            println!("agent: nieznana komenda `{sub}` (pomoc: agent)");
            Outcome::Err
        }
    }
}

fn cmd_pytaj(
    store: &Store,
    db: &RefCell<Option<karmazyn_cynober::Client>>,
    parts: &[&str],
) -> Outcome {
    let tekst = parts[2..].join(" ");
    if tekst.is_empty() {
        println!("usage: agent pytaj <tekst pytania>");
        return Outcome::Err;
    }
    let msg_id = match new_msg_id() {
        Ok(id) => id,
        Err(e) => {
            println!("{e}");
            return Outcome::Err;
        }
    };
    let bname = format!("km_{msg_id}");
    let czas = now_unix();
    let kql = format!(
        "UTRWAL \"{bn}\"\n\
         WSTRZYKNIJ \"typ\" = \"karmazyn_zapytanie\" DO \"{bn}\"\n\
         WSTRZYKNIJ \"tekst\" = \"{t}\" DO \"{bn}\"\n\
         WSTRZYKNIJ \"status\" = \"oczekuje\" DO \"{bn}\"\n\
         WSTRZYKNIJ \"czas\" = \"{czas}\" DO \"{bn}\"",
        bn = esc(&bname),
        t = esc(&tekst),
        czas = czas
    );
    if let Err(e) = db_exec(db, &kql) {
        println!("{e}");
        return Outcome::Err;
    }
    let bid = ensure_bubble(store);
    write_binding(store, bid, "id", E_ID, &msg_id);
    write_binding(store, bid, "pytanie", E_Q, &tekst);
    write_binding(store, bid, "stan", E_STAN, "oczekuje");
    store.unbind(bid, "odpowiedź");
    println!("agent: wysłano [{msg_id}] — czekaj na odpowiedź (`agent czytaj`)");
    Outcome::Ok
}

fn cmd_czytaj(
    store: &Store,
    db: &RefCell<Option<karmazyn_cynober::Client>>,
) -> Outcome {
    let Some(bid) = bubble(store) else {
        println!("agent: brak oczekującego zapytania");
        return Outcome::Ok;
    };
    let Some(msg_id) = read_binding(store, bid, "id") else {
        println!("agent: brak oczekującego zapytania");
        return Outcome::Ok;
    };
    let stan = read_binding(store, bid, "stan").unwrap_or_default();
    if stan == "gotowe" {
        if let Some(odp) = read_binding(store, bid, "odpowiedź") {
            println!("{}", safe(&odp));
            return Outcome::Ok;
        }
    }
    let bname = format!("km_{msg_id}");
    let kql = format!(
        "WYPISZ \"status\", \"odpowiedź\", \"klucz\", \"podpis\" Z \"{}\"",
        esc(&bname)
    );
    let rows = match db_query(db, &kql) {
        Ok(r) => r,
        Err(e) => {
            println!("{e}");
            return Outcome::Err;
        }
    };
    let status = project_field(&rows, "status");
    let odpowiedź = project_field(&rows, "odpowiedź");

    // stan końcowy tylko z ważnym podpisem zaufanego węzła
    if let Some(st @ ("gotowe" | "błąd" | "blad")) = status.as_deref() {
        let pytanie = read_binding(store, bid, "pytanie").unwrap_or_default();
        let msg = answer_message(
            &agent_world(),
            &bname,
            &wire_question(&pytanie),
            st,
            odpowiedź.as_deref().unwrap_or(""),
        );
        let trusted = trusted_node(db);
        if let Err(why) = verify_answer(
            trusted.as_deref(),
            project_field(&rows, "klucz").as_deref(),
            project_field(&rows, "podpis").as_deref(),
            &msg,
        ) {
            println!("agent: {why} — odpowiedź odrzucona");
            return Outcome::Err;
        }
    }

    match status.as_deref() {
        Some("gotowe") => {
            let odp = odpowiedź.unwrap_or_else(|| "(brak treści odpowiedzi)".into());
            write_binding(store, bid, "odpowiedź", E_A, &odp);
            write_binding(store, bid, "stan", E_STAN, "gotowe");
            println!("{}", safe(&odp));
            Outcome::Ok
        }
        Some("błąd") | Some("blad") => {
            write_binding(store, bid, "stan", E_STAN, "błąd");
            println!("agent: odpowiedź zwróciła błąd");
            Outcome::Err
        }
        Some(s) => {
            println!("agent: status = {} — odpowiedź jeszcze nie gotowa", safe(s));
            Outcome::Ok
        }
        None => {
            println!("agent: bąbel `{bname}` nieznany lub pusty — sprawdź połączenie");
            Outcome::Err
        }
    }
}

fn cmd_status(store: &Store) -> Outcome {
    let Some(bid) = bubble(store) else {
        println!("agent: brak danych w Store");
        return Outcome::Ok;
    };
    let id = read_binding(store, bid, "id").unwrap_or_else(|| "(brak)".into());
    let stan = read_binding(store, bid, "stan").unwrap_or_else(|| "(brak)".into());
    let pytanie = read_binding(store, bid, "pytanie").unwrap_or_else(|| "(brak)".into());
    println!("id    = {}", safe(&id));
    println!("stan  = {}", safe(&stan));
    println!("pytanie = {}", safe(&pytanie));
    if let Some(odp) = read_binding(store, bid, "odpowiedź") {
        println!("odpowiedź = {}", safe(&odp));
    }
    Outcome::Ok
}

fn cmd_czysć(
    store: &Store,
    db: &RefCell<Option<karmazyn_cynober::Client>>,
) -> Outcome {
    let Some(bid) = bubble(store) else {
        println!("agent: nic do czyszczenia");
        return Outcome::Ok;
    };
    let Some(msg_id) = read_binding(store, bid, "id") else {
        println!("agent: nic do czyszczenia");
        return Outcome::Ok;
    };
    let bname = format!("km_{msg_id}");
    let kql = format!("USUŃ BĄBEL \"{}\"", esc(&bname));
    if let Err(e) = db_exec(db, &kql) {
        println!("{e}");
        return Outcome::Err;
    }
    store.unbind(bid, "id");
    store.unbind(bid, "pytanie");
    store.unbind(bid, "odpowiedź");
    store.unbind(bid, "stan");
    println!("agent: usunięto [{msg_id}]");
    Outcome::Ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Wektor z Pythona: `karmazyn_identity.NodeIdentity(bytes([7] * 32))`
    /// podpisuje `answer_message` z `karmazyn_listener.py` (Ed25519 jest
    /// deterministyczny). Ta sama treść po obu stronach co do bajtu.
    const VEC_PK: &str = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";
    const VEC_NODE: &str = "ab65b667f16a9a4209f9eebb3e71363d";
    const VEC_SIG: &str = "fc22db350fa75749424279b162b78150f5944f1cd0e311b07e30bc62c85cf034\
                           321cfb61f669415d6c6dcb423bf2902008550a26945d262603d67e9fda16450c";
    const VEC_BUBBLE: &str = "km_0123456789abcdef0123456789abcdef";
    const VEC_Q: &str = "co to jest \"substrat\" T×reach?";
    const VEC_A: &str = "zażółć \\ gęślą \"cytat\"";

    #[test]
    fn answer_message_matches_python_listener() {
        let m = answer_message("karmin_ae", VEC_BUBBLE, VEC_Q, "gotowe", VEC_A);
        let hex: String = m.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "6b61726d617a796e2d6167656e742d616e737765722d763100000000096b61726d696e5f61650000\
             00236b6d5f30313233343536373839616263646566303132333435363738396162636465660000\
             001f636f20746f206a65737420227375627374726174222054c39772656163683f000000066\
             76f746f77650000001d7a61c5bcc3b3c582c487205c2067c499c59b6cc4852022637974617422"
        );
        assert_eq!(karmazyn_cynober::identity::node_id_of(&unhex(VEC_PK).unwrap().try_into().unwrap()), VEC_NODE);
    }

    #[test]
    fn signed_answer_verifies_and_tampering_is_rejected() {
        let ok = |q: &str, st: &str, a: &str, b: &str, node: Option<&str>, pk: Option<&str>, sig: Option<&str>| {
            verify_answer(node, pk, sig, &answer_message("karmin_ae", b, q, st, a))
        };
        let good = (Some(VEC_NODE), Some(VEC_PK), Some(VEC_SIG));
        assert_eq!(ok(VEC_Q, "gotowe", VEC_A, VEC_BUBBLE, good.0, good.1, good.2), Ok(()));
        // podmieniona odpowiedź, status, pytanie albo bąbel
        assert!(ok(VEC_Q, "gotowe", "PODROBIONE", VEC_BUBBLE, good.0, good.1, good.2).is_err());
        assert!(ok(VEC_Q, "błąd", VEC_A, VEC_BUBBLE, good.0, good.1, good.2).is_err());
        assert!(ok("inne pytanie", "gotowe", VEC_A, VEC_BUBBLE, good.0, good.1, good.2).is_err());
        assert!(ok(VEC_Q, "gotowe", VEC_A, "km_ffff", good.0, good.1, good.2).is_err());
        // bez podpisu, obcy węzeł, brak zaufanego węzła
        assert!(ok(VEC_Q, "gotowe", VEC_A, VEC_BUBBLE, good.0, None, None).unwrap_err().contains("bez podpisu"));
        let other = "00000000000000000000000000000000";
        assert!(ok(VEC_Q, "gotowe", VEC_A, VEC_BUBBLE, Some(other), good.1, good.2).unwrap_err().contains("inny węzeł"));
        assert!(ok(VEC_Q, "gotowe", VEC_A, VEC_BUBBLE, None, good.1, good.2).unwrap_err().contains("zaufanego"));
        assert_eq!(wire_question("a\nb\r\nc"), "a b  c");
    }

    #[test]
    fn answers_cannot_drive_the_terminal() {
        let evil = "ok\x1b]0;tytuł\x07\x1b[2J\x1b[8mukryte\u{9b}31m\x7f";
        let out = safe(evil);
        assert!(!out.chars().any(|c| c.is_control() && c != '\n' && c != '\t'), "{out:?}");
        assert!(out.starts_with("ok") && out.contains("ukryte"));
        assert_eq!(safe("zażółć\n\tgęślą"), "zażółć\n\tgęślą");
    }

    #[test]
    fn message_ids_are_random_128_bit() {
        let a = new_msg_id().unwrap();
        let b = new_msg_id().unwrap();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn esc_unesc_roundtrip() {
        for s in ["zwykły", r#"z "cytatem""#, r"back\slash", r#"\" oba \\"#] {
            assert_eq!(unesc(&esc(s)), s);
        }
        // nieznana sekwencja zostaje dosłownie
        assert_eq!(unesc(r"a\nb"), r"a\nb");
    }

    /// Kształt odpowiedzi `WYPISZ "status", "odpowiedź" Z "km_…"` z serwera DBase.
    #[test]
    fn project_reads_bubble_fields_not_query_status() {
        let rows = vec![json!({
            "status": "ok", "action": "PROJECT", "target": "km_1",
            "data": {"status": "gotowe", "odpowiedź": "zażółć \\\"cytat\\\" gęślą"}
        })];
        assert_eq!(project_field(&rows, "status").as_deref(), Some("gotowe"));
        assert_eq!(project_field(&rows, "odpowiedź").as_deref(), Some(r#"zażółć "cytat" gęślą"#));
        let deleted = vec![json!({"status": "ok", "action": "PROJECT", "data": {"status": null}})];
        assert_eq!(project_field(&deleted, "status"), None);
    }
}
