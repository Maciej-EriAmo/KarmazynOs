//! Klawisze: bajty z terminala (UTF-8, sekwencje ESC) → [`Key`].
//!
//! Strzałki, Home/End, PgUp/PgDn, Backspace, Delete, Enter, Tab, ^S zapis,
//! ^Q wyjście, ^K usuń linię, ^L odśwież. Inne skóry (okno graficzne) mogą
//! podawać [`Key`] wprost.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Save,
    Quit,
    KillLine,
    Redraw,
    /// ^F: szukaj.
    Find,
    /// ^N albo F3: następne wystąpienie.
    FindNext,
    /// ^G: idź do linii.
    GotoLine,
    /// ^_ (Ctrl+/ w większości terminali): komentarz linii.
    Comment,
    /// ^C: anuluj pytanie w pasku.
    Cancel,
    Ignore,
}

/// Bajty z terminala → klawisze. Niedokończony znak UTF-8 albo sekwencja ESC
/// na końcu porcji zostaje w `pending` do następnego odczytu. Samotny ESC
/// na końcu porcji jest pomijany.
pub fn parse_keys(chunk: &[u8], pending: &mut Vec<u8>) -> Vec<Key> {
    pending.extend_from_slice(chunk);
    let buf = std::mem::take(pending);
    let mut keys = Vec::new();
    let mut i = 0;
    while i < buf.len() {
        let b = buf[i];
        match b {
            0x1b => {
                let rest = &buf[i + 1..];
                if rest.is_empty() {
                    i += 1;
                    continue;
                }
                if rest[0] != b'[' && rest[0] != b'O' {
                    keys.push(Key::Ignore);
                    i += 1;
                    continue;
                }
                // ESC [ <cyfry> <litera albo ~>
                let mut j = 1;
                while j < rest.len() && (rest[j].is_ascii_digit() || rest[j] == b';') {
                    j += 1;
                }
                if j >= rest.len() {
                    // sekwencja przecięta między odczytami
                    pending.extend_from_slice(&buf[i..]);
                    return keys;
                }
                let params = std::str::from_utf8(&rest[1..j]).unwrap_or("");
                let key = match (rest[j], params) {
                    (b'R', "") if rest[0] == b'O' => Key::FindNext,
                    (b'A', _) => Key::Up,
                    (b'B', _) => Key::Down,
                    (b'C', _) => Key::Right,
                    (b'D', _) => Key::Left,
                    (b'H', _) => Key::Home,
                    (b'F', _) => Key::End,
                    (b'~', "1") | (b'~', "7") => Key::Home,
                    (b'~', "4") | (b'~', "8") => Key::End,
                    (b'~', "3") => Key::Delete,
                    (b'~', "5") => Key::PageUp,
                    (b'~', "6") => Key::PageDown,
                    _ => Key::Ignore,
                };
                keys.push(key);
                i += 1 + j + 1;
            }
            b'\r' | b'\n' => {
                keys.push(Key::Enter);
                // \r\n z terminala to jeden Enter
                if b == b'\r' && buf.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
                i += 1;
            }
            0x7f | 0x08 => {
                keys.push(Key::Backspace);
                i += 1;
            }
            b'\t' => {
                keys.push(Key::Tab);
                i += 1;
            }
            0x13 => {
                keys.push(Key::Save);
                i += 1;
            }
            0x11 => {
                keys.push(Key::Quit);
                i += 1;
            }
            0x0c => {
                keys.push(Key::Redraw);
                i += 1;
            }
            0x0b => {
                keys.push(Key::KillLine);
                i += 1;
            }
            0x06 | 0x0e | 0x07 | 0x1f | 0x03 => {
                keys.push(match b {
                    0x06 => Key::Find,
                    0x0e => Key::FindNext,
                    0x07 => Key::GotoLine,
                    0x1f => Key::Comment,
                    _ => Key::Cancel,
                });
                i += 1;
            }
            0x00..=0x1f => {
                keys.push(Key::Ignore);
                i += 1;
            }
            _ => {
                let len = match b {
                    0xc0..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf7 => 4,
                    _ => 1,
                };
                if i + len > buf.len() {
                    pending.extend_from_slice(&buf[i..]);
                    return keys;
                }
                match std::str::from_utf8(&buf[i..i + len]) {
                    Ok(s) => keys.extend(s.chars().map(Key::Char)),
                    Err(_) => keys.push(Key::Ignore),
                }
                i += len;
            }
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_arrows_utf8_and_controls() {
        let mut p = Vec::new();
        let keys = parse_keys(b"a\x1b[A\x1b[3~\x1bOH\r\n\x7f\x13\x11", &mut p);
        assert_eq!(
            keys,
            vec![
                Key::Char('a'),
                Key::Up,
                Key::Delete,
                Key::Home,
                Key::Enter,
                Key::Backspace,
                Key::Save,
                Key::Quit
            ]
        );
        // ą = C4 85, przecięte między odczytami; tak samo ESC [
        assert_eq!(parse_keys(b"\xc4", &mut p), vec![]);
        assert_eq!(parse_keys(b"\x85\x1b[", &mut p), vec![Key::Char('ą')]);
        assert_eq!(parse_keys(b"B", &mut p), vec![Key::Down]);
        assert!(p.is_empty());
        assert_eq!(
            parse_keys(b"\x06\x0e\x1bOR\x07\x1f\x03", &mut p),
            vec![Key::Find, Key::FindNext, Key::FindNext, Key::GotoLine, Key::Comment, Key::Cancel]
        );
    }
}
