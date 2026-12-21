# karmazyn_mp3 — własny dekoder MP3

Minister dekodowania KarmazynOS: MPEG-1 Layer III, Rust bez `unsafe` i bez obcych crate'ów (Tor B). Nie zna Store ani wyjścia dźwięku. Atomy dźwięku robi z niego `karmazyn_dzwiek` (`zrodlo::Mp3`).

```rust
let mut d = karmazyn_mp3::Dekoder::new();
d.dopisz(&bajty);              // kawałkami: plik, sieć
while let Some(r) = d.ramka()? {
    // r.czestotliwosc, r.kanaly, r.probki (i16 przeplatane, 1152 na kanał)
}
```

## Stan

| Jest | Jeszcze nie |
|------|-------------|
| MPEG-1: 32 / 44,1 / 48 kHz, 32–320 kb/s, CBR i VBR | MPEG-2 / 2.5 (LSF, 8–24 kHz): zwraca `Blad::Nieobslugiwane` |
| mono, stereo, dual, joint stereo MS | format wolny (bitrate 0) |
| bloki długie, krótkie, start/stop | przycinanie opóźnienia kodera z tagu LAME (gapless) |
| rezerwuar bitów, CRC (pomijane), ID3v2, Xing/Info/VBRI | |

Stereo intensywnościowe i bloki mieszane są zaimplementowane według normy, ale niesprawdzone na wektorach, bo LAME ich nie używa.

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

Stałe przesunięcie 1105 próbek względem wzorca to opóźnienie kodera (576 + 529), które mpv przycina z tagu LAME. Dekodowanie jest 350–800× szybsze niż czas rzeczywisty (release, jeden rdzeń).

`tests/wektory.rs` trzyma skróty wyjścia dla dwóch krótkich wektorów (`tests/dane/`), zapisane po porównaniu z wzorcem. Zmiana skrótu oznacza zmianę wyjścia. Trzeba wtedy powtórzyć porównanie:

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

Pozostałe stałe (pasma czynników skali, `pretab`, `slen`, współczynniki antyaliasingu) są w `src/warstwa3.rs` wprost z normy.

## Bezpieczeństwo (SECURITY_POLICY §5 pkt 6)

Dane z sieci są obce, więc:
- `#![forbid(unsafe_code)]`;
- bufor wejścia ma najwyżej 64 KiB (nadmiar odrzucany), a rezerwuar 2 KiB;
- znacznik ID3 jest pomijany bez alokacji;
- zły kod Huffmana, przekroczona długość granuli albo zakazana kombinacja pól dają ciszę zamiast paniki;
- testy: losowe bajty, ramki z losową treścią, 200 przebiegów losowych uszkodzeń i ucięć prawdziwego strumienia.
