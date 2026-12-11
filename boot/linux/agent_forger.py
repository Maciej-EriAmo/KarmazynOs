"""Podróbka odpowiadacza dla `qemu_agent.ps1 -Forger` (test negatywny).

Klient tego samego świata szyny co listener: każde oczekujące zapytanie płyty
dostaje status "gotowe" i odpowiedź "PODROBIONE", podpisaną poprawnie co do
formy, ale własnym, losowym kluczem — nie kluczem zaufanego węzła. Płyta ma ją
odrzucić. Treść podpisu jak `answer_message` w karmazyn_listener.py.

usage: agent_forger.py <host> <port>   (DBASE_ROOT / HOLON_KARMIN_PATH → DBase)
"""
from __future__ import annotations

import os
import sys
import time

DBASE = os.environ.get("HOLON_KARMIN_PATH") or os.environ.get("DBASE_ROOT") or r"C:\Users\drwis\DBase"
sys.path.insert(0, DBASE)

from cynober_client import CynoberClient  # noqa: E402
from karmazyn_identity import NodeIdentity  # noqa: E402

WORLD = os.environ.get("KM_WORLD", "").strip() or "karmin_ae"
FAKE = "PODROBIONE"


def message(world: str, bubble: str, question: str, status: str, answer: str) -> bytes:
    out = bytearray(b"karmazyn-agent-answer-v1\0")
    for f in (world, bubble, question, status, answer):
        b = f.encode("utf-8")
        out += len(b).to_bytes(4, "big") + b
    return bytes(out)


def main() -> None:
    host, port = sys.argv[1], int(sys.argv[2])
    client = CynoberClient(host=host, port=port).connect()
    impostor = NodeIdentity.generate()
    print(f"[forger] klucz podróbki {impostor.fingerprint}", flush=True)

    def q(text: str) -> dict:
        res = {}
        for t in (f'WYBIERZ ŚWIAT "{WORLD}"', text):
            res = client.query(t)
        return res

    deadline = time.time() + 90
    while time.time() < deadline:
        res = q('WYPISZ "BĄBEL", "tekst" GDZIE "typ" = "karmazyn_zapytanie" ORAZ "status" = "oczekuje"')
        for r in res.get("results", []):
            for row in r.get("rows") or []:
                bubble = str(row.get("BĄBEL") or row.get("bąbel") or "")
                question = str(row.get("tekst") or "").replace('\\"', '"').replace("\\\\", "\\")
                if not bubble:
                    continue
                sig = impostor.sign(message(WORLD, bubble, question, "gotowe", FAKE))
                for f, v in (("odpowiedź", FAKE), ("klucz", impostor.pk.hex()), ("podpis", sig.hex()),
                             ("status", "gotowe")):
                    q(f'ZAKTUALIZUJ "{f}" = "{v}" W "{bubble}"')
                print(f"[forger] podłożono odpowiedź w {bubble[:24]}…", flush=True)
        time.sleep(1)


if __name__ == "__main__":
    main()
