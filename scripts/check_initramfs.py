"""Bramka zawartości initramfs płyty (cpio newc), uruchamiana po spakowaniu.

usage: check_initramfs.py <initramfs.cpio> --lua-bin <katalog>

- `lua_bin/` na płycie zawiera dokładnie pliki z <katalog> (budowa kopiuje tam
  tylko narzędzia `.lua` śledzone w git) — nic lokalnego, ignorowanego przez git,
  nie trafia do obrazu;
- żaden plik obrazu nie zawiera wzorca sekretu (token PyPI/GitHub/AWS/Slack,
  klucz prywatny PEM).

Kod wyjścia 0 = czysto, 1 = coś znaleziono (lista na wyjściu), 2 = zły plik.
Treść znalezionego sekretu nie jest wypisywana, tylko plik i rodzaj.
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

SECRETS = [
    ("token PyPI", re.compile(rb"pypi-AgE[A-Za-z0-9_-]{20,}")),
    ("token GitHub", re.compile(rb"(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,}")),
    ("klucz AWS", re.compile(rb"AKIA[0-9A-Z]{16}")),
    ("token Slack", re.compile(rb"xox[abprs]-[A-Za-z0-9-]{10,}")),
    ("klucz prywatny PEM", re.compile(rb"-----BEGIN (?:RSA |EC |DSA |OPENSSH |ENCRYPTED )?PRIVATE KEY-----")),
]


def entries(data: bytes):
    pos = 0
    while pos + 110 <= len(data):
        h = data[pos:pos + 110]
        if h[:6] not in (b"070701", b"070702"):
            raise ValueError(f"zły nagłówek cpio na {pos}")
        field = lambda i: int(h[6 + 8 * i:14 + 8 * i], 16)  # noqa: E731
        mode, size, nsize = field(1), field(6), field(11)
        name = data[pos + 110:pos + 110 + nsize - 1].decode("utf-8")
        pos = (pos + 110 + nsize + 3) & ~3
        body = data[pos:pos + size]
        pos = (pos + size + 3) & ~3
        if name == "TRAILER!!!":
            return
        yield name, mode, body


def main(argv: list[str]) -> int:
    if len(argv) != 3 or argv[1] != "--lua-bin":
        print(__doc__.strip().splitlines()[2])
        return 2
    cpio, allowed_dir = Path(argv[0]), Path(argv[2])
    allowed = {f"lua_bin/{p.name}" for p in allowed_dir.iterdir() if p.is_file()}
    problems = []
    seen = set()
    try:
        items = list(entries(cpio.read_bytes()))
    except (OSError, ValueError, UnicodeDecodeError) as e:
        print(f"check_initramfs: {cpio}: {e}")
        return 2
    for name, mode, body in items:
        if name.startswith("lua_bin/"):
            seen.add(name)
            if name not in allowed:
                problems.append(f"{name}: spoza listy narzędzi z git")
        for kind, rx in SECRETS:
            if rx.search(body):
                problems.append(f"{name}: {kind}")
    missing = sorted(allowed - seen)
    if missing:
        problems.append(f"brak na płycie: {', '.join(missing)}")
    for p in problems:
        print(f"check_initramfs: {p}")
    if problems:
        return 1
    print(f"check_initramfs: OK ({len(items)} wpisów, lua_bin {len(seen)})")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
