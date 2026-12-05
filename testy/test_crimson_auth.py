# -*- coding: utf-8 -*-
"""Uścisk crimson-1.4: tożsamość dowodzi sekret _p2s, nie jawne pola ramki.

Raport bezpieczeństwa (punkty 1–2): dawny commitment liczono z jawnych
phi2_bytes i bubble_id, więc podsłuch odtwarzał go bez sekretu. Teraz tag
HMAC kluczem z _p2s nad transkryptem kroków 0–1 musi się zgadzać, zanim
ruszy rezonans. Test puszcza prawdziwy uścisk `CrimsonNetwork` przez parę
gniazd: ten sam _p2s otwiera kanał, podszywający się z jawnymi polami
ofiary (i podrobionym rezonansem) zostaje odrzucony.
"""
from __future__ import annotations

import builtins
import hashlib
import io
import os
import socket
import sys
import tempfile
import threading
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
for sub in ("archiwum", "extras"):
    p = str(ROOT / sub)
    if p not in sys.path:
        sys.path.insert(0, p)

with redirect_stdout(io.StringIO()):
    import crimson_network as cn  # noqa: E402


def _node(blob: bytes):
    real = os.urandom

    def fake(n: int) -> bytes:
        return blob if n == 32 else real(n)

    with patch.object(os, "urandom", fake), redirect_stdout(io.StringIO()):
        return cn.KarmazynOS()


def _net(node):
    path = os.path.join(tempfile.mkdtemp(prefix="crimson_"), "known_nodes.json")
    with redirect_stdout(io.StringIO()):
        return cn.CrimsonNetwork(node, 0, registry_path=path)


class _PerThreadOut(io.TextIOBase):
    """sys.stdout jest wspólne dla wątków — każdy wątek pisze do swojego bufora."""

    def __init__(self):
        self.bufs: dict[str, io.StringIO] = {}

    def write(self, text):
        name = threading.current_thread().name
        return self.bufs.setdefault(name, io.StringIO()).write(text)

    def get(self, name: str) -> str:
        b = self.bufs.get(name)
        return b.getvalue() if b else ""


def _shake(net_a, net_b):
    """A inicjuje, B odpowiada; zwraca wypisy obu stron."""
    sa, sb = socket.socketpair()
    out = _PerThreadOut()

    def run(net, sock, init):
        net._perform_handshake(sock, init, "test")

    with patch.object(builtins, "input", lambda *_: "t"), redirect_stdout(out):
        ta = threading.Thread(target=run, args=(net_a, sa, True), name="A", daemon=True)
        tb = threading.Thread(target=run, args=(net_b, sb, False), name="B", daemon=True)
        ta.start(); tb.start()
        ta.join(20); tb.join(20)
    logs = {"a": out.get("A"), "b": out.get("B")}
    for n in (net_a, net_b):
        n.crimson_active.clear()
    for s in (sa, sb):
        try:
            s.close()
        except OSError:
            pass
    return logs


class CrimsonAuthHandshake(unittest.TestCase):
    def test_same_p2s_opens_channel(self):
        a, b = _node(b"\x11" * 32), _node(b"\x11" * 32)
        na, nb = _net(a), _net(b)
        logs = _shake(na, nb)
        self.assertIn("Tożsamość potwierdzona", logs["a"], logs)
        self.assertIn("REZONANS OSIĄGNIĘTY", logs["b"], logs)
        self.assertIsNotNone(a.crimson_key)
        self.assertEqual(a.crimson_key, b.crimson_key)

    def _impostor(self, victim_blob: bytes):
        """Węzeł z innym _p2s, który podaje jawne pola ofiary i podrabia rezonans."""
        twin = _node(victim_blob)  # tylko źródło JAWNYCH danych ofiary
        evil = _node(b"\x66" * 32)
        evil.get_phi_id = twin.get_phi_id
        evil.phi.phi2_bytes = twin.phi.phi2_bytes
        evil.get_phi2_vector = twin.get_phi2_vector  # z jawnego phi2_bytes
        return evil

    def test_impostor_with_public_fields_rejected_as_responder(self):
        victim = _node(b"\x22" * 32)
        evil = self._impostor(b"\x22" * 32)
        logs = _shake(_net(evil), _net(victim))
        self.assertNotIn("REZONANS OSIĄGNIĘTY", logs["b"], logs)
        self.assertIn("nie udowodnił", logs["b"], logs)
        self.assertIsNone(victim.crimson_key)

    def test_impostor_with_public_fields_rejected_as_initiator(self):
        victim = _node(b"\x33" * 32)
        evil = self._impostor(b"\x33" * 32)
        logs = _shake(_net(victim), _net(evil))
        self.assertNotIn("REZONANS OSIĄGNIĘTY", logs["a"], logs)
        self.assertIn("nie udowodnił", logs["a"], logs)
        self.assertIsNone(victim.crimson_key)

    def test_frame_carries_no_commitment(self):
        net = _net(_node(b"\x44" * 32))
        frame = net._parse_identity_frame(net._build_identity_frame(b"\x00" * 16))
        self.assertEqual(frame["version"], "crimson-1.4")
        self.assertNotIn("commitment", frame)
        self.assertNotIn("bubble_id", frame)


class CrimsonAuthPrimitives(unittest.TestCase):
    P2S = b"\x55" * 32
    TH = hashlib.sha256(b"th").digest()

    def test_tag_needs_secret_and_transcript(self):
        t = cn.auth_tag(self.P2S, self.TH, "A")
        self.assertEqual(len(t), 32)
        self.assertEqual(t, cn.auth_tag(self.P2S, self.TH, "A"))
        self.assertNotEqual(t, cn.auth_tag(self.P2S, self.TH, "B"))  # role
        self.assertNotEqual(t, cn.auth_tag(b"\x56" * 32, self.TH, "A"))  # sekret
        # zmieniona ramka po drodze = inny transkrypt = inny tag
        self.assertNotEqual(t, cn.auth_tag(self.P2S, hashlib.sha256(b"inny").digest(), "A"))

    def test_session_key_bound_to_transcript(self):
        K = b"K" * 32
        self.assertNotEqual(cn.bind_session_key(K, self.TH),
                            cn.bind_session_key(K, hashlib.sha256(b"x").digest()))

    def test_exchange_auth_rejects_reflection(self):
        # B dostaje tag roli B (odbity) zamiast A
        sent = []
        ok = cn.exchange_auth(sent.append, lambda: cn.auth_tag(self.P2S, self.TH, "B"),
                              self.P2S, self.TH, is_initiator=False)
        self.assertFalse(ok)
        self.assertEqual(sent, [])  # B nie odpowiada na zły tag

    def test_transcript_sock_records_both_directions(self):
        a, b = socket.socketpair()
        try:
            ta = cn.TranscriptSock(a)
            ta.sendall(b"xy")
            b.sendall(b"z")
            self.assertEqual(ta.recv(1), b"z")
            self.assertEqual(bytes(ta.log), b"xyz")
        finally:
            a.close(); b.close()


if __name__ == "__main__":
    unittest.main()
