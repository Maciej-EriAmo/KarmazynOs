"""Wyciąga tablice Huffmana Layer III (ISO 11172-3, Annex B) z pdmp3.c (Unlicense).

Czyta plik tylko jako tekst (nic nie wykonuje). Drzewa w formacie dist10
zamienia na listy (kod, długość, x, y), sprawdza każdą tablicę:
liczba liści, kod prefiksowy, równość Krafta (kod pełny), zakres wartości.
Zapisuje moduł Rusta do pliku z drugiego argumentu.

usage: python -I wyciagnij_huffman.py <pdmp3.c> <huffman_tablice.rs>
"""
import re
import sys
from fractions import Fraction

src = open(sys.argv[1], encoding="utf-8", errors="replace").read()
# UTF-8 i LF niezależnie od konsoli (tryb -I pomija PYTHONIOENCODING)
sys.stdout = open(sys.argv[2], "w", encoding="utf-8", newline=chr(10))
blok = src[src.index("static const unsigned short g_huffman_table[] = {"):]
blok = blok[: blok.index("};")]

# kawałki po komentarzach //g_huffman_table_N[len]
czesci = re.split(r"//\}?,?g_huffman_table_(\d+)\[(\d+)\] = \{", blok)
tablice = {}
for i in range(1, len(czesci), 3):
    nr, dl, tresc = int(czesci[i]), int(czesci[i + 1]), czesci[i + 2]
    liczby = [int(x, 16) for x in re.findall(r"0x[0-9a-fA-F]{4}", tresc)]
    if len(liczby) != dl:
        sys.exit(f"tablica {nr}: {len(liczby)} wpisów zamiast {dl}")
    tablice[nr] = liczby

oczekiwane = [1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15, 16, 24, 32, 33]
if sorted(tablice) != oczekiwane:
    sys.exit(f"tablice: {sorted(tablice)}")


def kody(t):
    """Przejście drzewa jak w dist10: bit 0 = lewo (starszy bajt), 1 = prawo."""
    out = []

    def idz(p, kod, dl):
        if dl > 24:
            sys.exit("za długi kod")
        if (t[p] & 0xFF00) == 0:
            out.append((kod, dl, (t[p] >> 4) & 0xF, t[p] & 0xF))
            return
        for bit in (0, 1):
            q = p
            if bit:
                while (t[q] & 0xFF) >= 250:
                    q += t[q] & 0xFF
                q += t[q] & 0xFF
            else:
                while (t[q] >> 8) >= 250:
                    q += t[q] >> 8
                q += t[q] >> 8
            if q >= len(t):
                sys.exit("wyjście poza tablicę")
            idz(q, (kod << 1) | bit, dl + 1)

    idz(0, 0, 0)
    return out


wymiar = {1: 2, 2: 3, 3: 3, 5: 4, 6: 4, 7: 6, 8: 6, 9: 6, 10: 8, 11: 8, 12: 8,
          13: 16, 15: 16, 16: 16, 24: 16, 32: 4, 33: 4}
wynik = {}
for nr, t in tablice.items():
    k = kody(t)
    if nr >= 32:
        # tablice count1: wartość 4-bitowa (v w x y) w y, x = 0
        wart = sorted(y for (_, _, x, y) in k)
        if wart != list(range(16)) or any(x for (_, _, x, _) in k):
            sys.exit(f"tablica {nr}: zły zbiór wartości")
    else:
        n = wymiar[nr]
        wart = sorted((x, y) for (_, _, x, y) in k)
        if wart != [(x, y) for x in range(n) for y in range(n)]:
            sys.exit(f"tablica {nr}: zły zbiór wartości ({len(wart)} liści)")
    kraft = sum(Fraction(1, 2 ** d) for (_, d, _, _) in k)
    if kraft != 1:
        sys.exit(f"tablica {nr}: Kraft {kraft}")
    slowa = sorted(format(c, f"0{d}b") for (c, d, _, _) in k)
    for a, b in zip(slowa, slowa[1:]):
        if b.startswith(a):
            sys.exit(f"tablica {nr}: kod nie jest prefiksowy")
    wynik[nr] = sorted(k, key=lambda e: (e[1], e[0]))

# tablica 33 (count1 B) z normy: 4 bity, wartość = zanegowane bity
b = sorted((15 - v, 4, 0, v) for v in range(16))
if sorted(wynik[33], key=lambda e: e[3]) != sorted(b, key=lambda e: e[3]):
    sys.exit("tablica 33 różni się od normy (4 bity zanegowane)")

print("//! Tablice Huffmana Layer III: ISO/IEC 11172-3, Annex B, tabela B.7.")
print("//!")
print("//! Wygenerowane skryptem z drzew dekodera PDMP3 (Unlicense, domena publiczna)")
print("//! i sprawdzone przy generowaniu: komplet wartości, kod prefiksowy, równość")
print("//! Krafta (kod pełny); tablica 33 zgodna z normą (4 bity zanegowane).")
print("//! Wpis: (kod, długość w bitach, x, y); dla tablic 32 i 33 wartość vwxy w `y`.")
print("//! Nie edytować ręcznie.")
print()
print("pub type Kod = (u32, u8, u8, u8);")
print()
for nr in oczekiwane:
    k = wynik[nr]
    print(f"pub const T{nr}: [Kod; {len(k)}] = [")
    linia = "   "
    for (c, d, x, y) in k:
        kawalek = f" ({c:#x}, {d}, {x}, {y}),"
        if len(linia) + len(kawalek) > 96:
            print(linia)
            linia = "   "
        linia += kawalek
    print(linia)
    print("];")
    print()
dl = max(d for k in wynik.values() for (_, d, _, _) in k)
print(f"/// Najdłuższy kod we wszystkich tablicach (bitów).")
print(f"pub const MAX_DLUGOSC: u8 = {dl};")
print("pub fn tablica(nr: usize) -> Option<&'static [Kod]> {")
print("    Some(match nr {")
for nr in oczekiwane:
    print(f"        {nr} => &T{nr},")
print("        _ => return None,")
print("    })")
print("}")
print("sprawdzono:", {n: len(k) for n, k in wynik.items()}, "max", dl, file=sys.stderr)
