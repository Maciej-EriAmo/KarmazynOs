# karmazyn_mp3 — własny dekoder MP3

Minister dekodowania KarmazynOS: Layer III (MPEG-1, MPEG-2 i MPEG-2.5), Rust bez `unsafe` i bez obcych crate'ów (Tor B). Nie zna Store ani wyjścia dźwięku. Atomy dźwięku robi z niego `karmazyn_dzwiek` (`zrodlo::Mp3`).

```rust
let mut d = karmazyn_mp3::Dekoder::new();
d.dopisz(&bajty);              // kawałkami: plik, sieć
while let Some(r) = d.ramka()? {
    // r.czestotliwosc, r.kanaly, r.probki (i16 przeplatane; 1152 na kanał
    // w MPEG-1, 576 w MPEG-2/2.5)
}
```

## Stan

| Jest | Jeszcze nie |
|------|-------------|
| MPEG-1: 32 / 44,1 / 48 kHz, 32–320 kb/s, CBR i VBR | format wolny (bitrate 0, pomijany jak śmieci) |
| MPEG-2 LSF: 16 / 22,05 / 24 kHz; MPEG-2.5: 8 / 11,025 / 12 kHz | przycinanie opóźnienia kodera z tagu LAME (gapless) |
| mono, stereo, dual, joint stereo MS | |
| bloki długie, krótkie, start/stop | |
| rezerwuar bitów, CRC (pomijane), ID3v2, Xing/Info/VBRI | |

Stereo intensywnościowe (MPEG-1 i LSF) oraz bloki mieszane są zaimplementowane według norm, ale niesprawdzone na wektorach, bo LAME ich nie używa.

Granica pierwszego regionu Huffmana dla bloków krótkich to 3·s[3] (pasma krótkie). Dekoder referencyjny ISO wpisuje tu stałe 36, co jest prawdą wszędzie poza 8 kHz (72). Wektory 8 kHz bez tej poprawki miały 3–6 dB SNR.

## Zgodność

Porównanie z dekoderem wzorcowym (ffmpeg w mpv) na sygnale syntetycznym (tony, glissando, szum, uderzenia wymuszające bloki krótkie, różne L/R):

| Wektor | SNR (kanał 0 / 1) | Największa różnica |
|--------|-------------------|--------------------|
| 44,1 kHz joint stereo 128 kb/s | 99,1 / 98,0 dB | 1 LSB |
| 44,1 kHz stereo 320 kb/s | 99,2 / 98,5 dB | 1 LSB |
| 44,1 kHz mono 64 kb/s | 98,5 dB | 1 LSB |
| 48 kHz 192 kb/s | 99,3 / 98,3 dB | 1 LSB |
| 32 kHz 96 kb/s | 98,4 / 97,6 dB | 1 LSB |
| 44,1 kHz VBR (q4) | 99,2 / 98,3 dB | 1 LSB |
| MPEG-2 22,05 kHz stereo 64 / mono 32 / VBR | 97,8–98,3 dB | 1 LSB |
| MPEG-2 22,05 kHz joint (MS) 48 kb/s | 99,0 / 98,6 dB | 1 LSB |
| MPEG-2 24 kHz 96 / 16 kHz 48 kb/s | 97,3–98,3 dB | 1 LSB |
| MPEG-2.5 11,025 kHz 32 / 12 kHz 40 kb/s | 97,1–98,6 dB | 1 LSB |
| MPEG-2.5 8 kHz 16 kb/s / joint 24 kb/s | 97,4–98,9 dB | 1 LSB |

Stałe przesunięcie względem wzorca to opóźnienie kodera, które mpv przycina z tagu LAME: 1105 próbek w MPEG-1 i 576 w LSF.

Przy LSF porównanie pomija początek wzorca (`porownaj.py --pomin 2304`). ffmpeg przy przycinaniu bez przerw wycisza dla części strumieni (24, 16, 8 kHz) pierwszą ramkę dźwięku. Rozstrzygnęło porównanie obu dekoderów z oryginalnym sygnałem przed kodowaniem: nasz dekoder ma w pierwszych ramkach jakość kodeka (ok. 26 dB względem źródła, jak dalej w pliku), a wzorzec ma tam 0,2 i 14 dB. Dekodowanie jest 350–800× szybsze niż czas rzeczywisty (release, jeden rdzeń).

`tests/wektory.rs` trzyma skróty wyjścia dla czterech krótkich wektorów (`tests/dane/`: MPEG-1 joint i mono, MPEG-2 22,05 kHz joint, MPEG-2.5 8 kHz), zapisane po porównaniu z wzorcem. Zmiana skrótu oznacza zmianę wyjścia. Trzeba wtedy powtórzyć porównanie:

```powershell
mpv --no-config --o=w.mp3 --oac=libmp3lame --oacopts=b=128k sygnal.wav
mpv --no-config --ao=pcm --ao-pcm-file=wzor.wav --audio-format=s16 --ao-pcm-waveheader=yes w.mp3
cargo run --release --bin mp3 -- w.mp3 nasz.wav
python -I narzedzia/porownaj.py nasz.wav wzor.wav
```

## Dane z normy

`src/huffman_tablice.rs` (ISO/IEC 11172-3, tabela B.7) i `src/okno_syntezy.rs` (tabela B.3) generują skrypty z `narzedzia/` z dekodera PDMP3 (Unlicense, domena publiczna). Skrypty tylko czytają tekst źródła i przy generowaniu sprawdzają:

- tablice Huffmana: komplet wartości, kod prefiksowy, równość Krafta, tablica 33 zgodna z normą;
- okno: 512 wartości, D[256] = 1,144989014, antysymetria, krok 2⁻¹⁶.

Pozostałe stałe są w `src/warstwa3.rs` wprost z norm: pasma czynników skali, `pretab`, `slen`, `nr_of_sfb` LSF, współczynniki antyaliasingu. Tablice pasm LSF (MPEG-2: ISO 13818-3 B.2; MPEG-2.5: rozszerzenie spoza ISO, takie jak w libmad i minimp3) sprawdza zgodność wektorów na wszystkich sześciu częstotliwościach.

## Bezpieczeństwo (SECURITY_POLICY §5 pkt 6)

Dane z sieci są obce, więc:
- `#![forbid(unsafe_code)]`;
- bufor wejścia ma najwyżej 64 KiB (nadmiar odrzucany), a rezerwuar 2 KiB;
- znacznik ID3 jest pomijany bez alokacji;
- zły kod Huffmana, przekroczona długość granuli albo zakazana kombinacja pól dają ciszę zamiast paniki;
- testy: losowe bajty, ramki z losową treścią, 200 przebiegów losowych uszkodzeń i ucięć prawdziwego strumienia.
