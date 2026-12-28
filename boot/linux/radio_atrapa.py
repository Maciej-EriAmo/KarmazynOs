"""Atrapa stacji radiowej dla bramki qemu_audio.ps1 -Radio (HTTP na 127.0.0.1:<port>).

Płyta widzi ją pod 10.0.2.2:<port> (albo radio.test przez dns_atrapa.py).
  /stacja    302 → /strumien
  /lista.pls PLS (bez typu treści): https (pominięty), /brak (404), /strumien
  /zrywa     pierwsze połączenie: strumień urwany po 3 blokach ICY (ok. 3 s),
             kolejne jak /strumien (servitor radio ma wznowić)
  /strumien  200, audio/mpeg, icy-metaint 8192, icy-name "Atrapa FM";
             plik MP3 w pętli, StreamTitle='Ton 440 Hz' co blok
  /json/stations/search?…codec=MP3…  katalog jak Radio-Browser: jedna
             stacja grywalna (http, MP3 → /stacja) i dwie do pominięcia
             (https, AAC); bez codec=MP3 w zapytaniu — 400
  reszta     404
Tylko biblioteka standardowa. Kończy ją bramka.
"""
import json
import socketserver
import sys

METAINT = 8192
TYTUL = b"StreamTitle='Ton 440 Hz';"


def blok_metadanych():
    m = TYTUL + b"\0" * (-len(TYTUL) % 16)
    return bytes([len(m) // 16]) + m


class Stacja(socketserver.StreamRequestHandler):
    dane = b""
    zerwane = False

    def handle(self):
        linia = self.rfile.readline(2048).decode("latin-1")
        while self.rfile.readline(2048) not in (b"\r\n", b"\n", b""):
            pass
        czesci = linia.split()
        sciezka = czesci[1] if len(czesci) > 1 else ""
        w = self.wfile
        if sciezka == "/lista.pls":
            host = f"radio.test:{self.server.server_address[1]}"
            tresc = (f"[playlist]\nNumberOfEntries=3\nFile1=https://tls.test/s\n"
                     f"File2=http://{host}/brak\nFile3=http://{host}/strumien\nVersion=2\n").encode()
            w.write(b"HTTP/1.1 200 OK\r\nContent-Length: %d\r\n\r\n" % len(tresc))
            w.write(tresc)
            return
        if sciezka == "/stacja":
            w.write(b"HTTP/1.1 302 Found\r\nLocation: /strumien\r\nContent-Length: 0\r\n\r\n")
            return
        if sciezka.startswith("/json/stations/search?"):
            if "codec=MP3" not in sciezka or "name=ton" not in sciezka:
                w.write(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
                return
            host = f"radio.test:{self.server.server_address[1]}"
            stacje = [
                {"name": "Atrapa Ton", "url": f"http://{host}/stacja", "url_resolved": "",
                 "countrycode": "PL", "codec": "MP3", "bitrate": 64},
                {"name": "Tylko TLS", "url_resolved": "https://tls.test/s", "codec": "MP3", "bitrate": 128},
                {"name": "AAC", "url_resolved": f"http://{host}/aac", "codec": "AAC", "bitrate": 64},
            ]
            tresc = json.dumps(stacje).encode()
            w.write(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: %d\r\n\r\n" % len(tresc))
            w.write(tresc)
            return
        limit = None
        if sciezka == "/zrywa":
            if not Stacja.zerwane:
                Stacja.zerwane = True
                limit = 3
            sciezka = "/strumien"
        if sciezka != "/strumien":
            w.write(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
            return
        w.write(
            b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nicy-name: Atrapa FM\r\n"
            b"icy-br: 64\r\nicy-metaint: %d\r\nConnection: close\r\n\r\n" % METAINT
        )
        poz = 0
        blokow = 0
        try:
            while limit is None or blokow < limit:
                blokow += 1
                kawalek = b""
                while len(kawalek) < METAINT:
                    k = self.dane[poz : poz + METAINT - len(kawalek)]
                    kawalek += k
                    poz = (poz + len(k)) % len(self.dane)
                w.write(kawalek + blok_metadanych())
        except (ConnectionError, OSError):
            pass


class Serwer(socketserver.ThreadingTCPServer):
    daemon_threads = True
    allow_reuse_address = True


def main():
    port, plik = int(sys.argv[1]), sys.argv[2]
    with open(plik, "rb") as f:
        Stacja.dane = f.read()
    with Serwer(("127.0.0.1", port), Stacja) as s:
        print(f"RADIO_READY {port}", flush=True)
        s.serve_forever()


if __name__ == "__main__":
    main()
