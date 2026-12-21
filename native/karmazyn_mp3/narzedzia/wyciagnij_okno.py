"""Wyciąga okno syntezy D[512] (ISO 11172-3, Annex B, tabela B.3) z pdmp3.c (Unlicense).

Czyta plik tylko jako tekst. Sprawdza: 512 wartości, D[0] = 0, szczyt
D[256] = 1.144989014, antysymetria D[512 - i] = -D[i] poza wielokrotnościami 64
(tam znak zgodny), wartości są wielokrotnościami 2^-16 (tabela normy ma 9 cyfr
po przecinku z kroku 1/65536).

usage: python -I wyciagnij_okno.py <pdmp3.c> <okno_syntezy.rs>
"""
import re
import sys

src = open(sys.argv[1], encoding="utf-8", errors="replace").read()
i = src.index("g_synth_dtbl[512] = {")
blok = src[i: src.index("}", i)]
d = [float(x) for x in re.findall(r"-?\d+\.\d+", blok)]
if len(d) != 512:
    sys.exit(f"{len(d)} wartości zamiast 512")
if d[0] != 0.0 or abs(d[256] - 1.144989014) > 1e-9:
    sys.exit(f"D[0]={d[0]} D[256]={d[256]}")
for k in range(1, 256):
    a, b = d[k], d[512 - k]
    if k % 64 == 0:
        if abs(a - b) > 1e-9:
            sys.exit(f"D[{k}] i D[{512 - k}]: oczekiwana równość")
    elif abs(a + b) > 1e-9:
        sys.exit(f"D[{k}]={a} D[{512 - k}]={b}: brak antysymetrii")
for k, v in enumerate(d):
    if abs(v * 65536 - round(v * 65536)) > 1e-3:
        sys.exit(f"D[{k}]={v} nie jest wielokrotnością 2^-16")

out = open(sys.argv[2], "w", encoding="utf-8", newline=chr(10))
out.write("//! Okno syntezy D[512]: ISO/IEC 11172-3, Annex B, tabela B.3.\n")
out.write("//!\n")
out.write("//! Wygenerowane skryptem `narzedzia/wyciagnij_okno.py` z PDMP3 (Unlicense)\n")
out.write("//! i sprawdzone: 512 wartości, D[256] = 1.144989014, antysymetria\n")
out.write("//! D[512 - i] = -D[i] (równość dla wielokrotności 64), krok 2^-16.\n")
out.write("//! Wartość = całkowita liczba kroków 1/65536. Nie edytować ręcznie.\n\n")
out.write("pub const D_KROKI: [i32; 512] = [\n")
kroki = [round(v * 65536) for v in d]
for k in range(0, 512, 12):
    out.write("    " + " ".join(f"{x}," for x in kroki[k:k + 12]) + "\n")
out.write("];\n")
print("okno: 512 wartości sprawdzone, szczyt", max(kroki), file=sys.stderr)
