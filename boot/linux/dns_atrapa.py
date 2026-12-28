"""Atrapa serwera DNS dla bramki qemu_net.ps1 (UDP na 127.0.0.1:<port>).

Płyta widzi ją pod 10.0.2.2:<port> (sieć użytkownika QEMU).
  karmin.test        A     10.0.2.2   TTL 60
  radio.test         A     10.0.2.2   TTL 60 (qemu_audio.ps1 -Radio)
  alias.karmin.test  CNAME karmin.test (z kompresją) + A
  reszta             NXDOMAIN
Tylko biblioteka standardowa. Kończy ją bramka.
"""
import socket
import struct
import sys

ZONE = {"karmin.test": "10.0.2.2", "radio.test": "10.0.2.2"}
ALIAS = {"alias.karmin.test": "karmin.test"}


def read_qname(p, at):
    labels = []
    while True:
        n = p[at]
        if n == 0:
            return ".".join(labels).lower(), at + 1
        labels.append(p[at + 1 : at + 1 + n].decode("ascii", "replace"))
        at += 1 + n


def answer(q):
    qid, _flags, qd = struct.unpack(">HHH", q[:6])
    if qd != 1:
        return None
    name, end = read_qname(q, 12)
    qtype, qclass = struct.unpack(">HH", q[end : end + 4])
    question = q[12 : end + 4]
    records = b""
    count = 0
    target = ALIAS.get(name, name)
    if qtype == 1 and qclass == 1 and target in ZONE:
        if target != name:
            # CNAME: właściciel = pytanie (0xC00C), cel = sufiks pytania
            suffix = 12 + len(name.split(".")[0]) + 1
            rdata = struct.pack(">H", 0xC000 | suffix)
            records += struct.pack(">HHHIH", 0xC00C, 5, 1, 300, len(rdata)) + rdata
            owner = 12 + len(question) + 12  # dane CNAME
            count += 1
        else:
            owner = 12
        ip = socket.inet_aton(ZONE[target])
        records += struct.pack(">HHHIH", 0xC000 | owner, 1, 1, 60, 4) + ip
        count += 1
        rcode = 0
    else:
        rcode = 3
    header = struct.pack(">HHHHHH", qid, 0x8180 | rcode, 1, count, 0, 0)
    return header + question + records


def main():
    port = int(sys.argv[1])
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.bind(("127.0.0.1", port))
    print(f"DNS_READY {port}", flush=True)
    while True:
        q, peer = s.recvfrom(512)
        try:
            r = answer(q)
        except (IndexError, struct.error):
            r = None
        if r:
            s.sendto(r, peer)


if __name__ == "__main__":
    main()
