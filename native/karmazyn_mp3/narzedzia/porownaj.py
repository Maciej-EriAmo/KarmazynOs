"""Porównanie dekodera karmazyn_mp3 z dekoderem wzorcowym (WAV z mpv/ffmpeg).

usage: python -I porownaj.py <nasz.wav> <wzorzec.wav>

Wyrównuje przesunięcie (opóźnienie kodera, pominięta ramka Xing) w zakresie
±4000 próbek na kanale 0, potem liczy SNR każdego kanału na wspólnym
odcinku: 10·log10(Σ wzorzec² / Σ (wzorzec − nasz)²) i największą różnicę.
Wypisuje jedną linię: `SNR k0=… dB k1=… dB maxdiff=… lag=…`.
"""
import sys
import wave

import numpy as np


def czytaj(p):
    with wave.open(p, "rb") as w:
        k = w.getnchannels()
        f = w.getframerate()
        if w.getsampwidth() != 2:
            sys.exit(f"{p}: tylko 16 bit")
        x = np.frombuffer(w.readframes(w.getnframes()), dtype="<i2").astype(np.float64)
    return f, x.reshape(-1, k)


fa, a = czytaj(sys.argv[1])
fb, b = czytaj(sys.argv[2])
if fa != fb or a.shape[1] != b.shape[1]:
    sys.exit(f"format: {fa}x{a.shape[1]} vs {fb}x{b.shape[1]}")

# lag: a[n + lag] ≈ b[n]
n = min(len(a), len(b), fa * 4)
ka, kb = a[:n, 0], b[:n, 0]
best, lag = None, 0
for l in range(-4000, 4001):
    if l >= 0:
        x, y = ka[l:], kb[: n - l]
    else:
        x, y = ka[: n + l], kb[-l:]
    m = min(len(x), len(y))
    if m < fa // 4:
        continue
    e = np.sum((x[:m] - y[:m]) ** 2) / m
    if best is None or e < best:
        best, lag = e, l

if lag >= 0:
    a2, b2 = a[lag:], b
else:
    a2, b2 = a, b[-lag:]
m = min(len(a2), len(b2))
a2, b2 = a2[:m], b2[:m]
snr = []
for k in range(a.shape[1]):
    sig = np.sum(b2[:, k] ** 2)
    szum = np.sum((b2[:, k] - a2[:, k]) ** 2)
    snr.append(99.0 if szum == 0 else 10 * np.log10(max(sig, 1e-9) / szum))
print("SNR " + " ".join(f"k{k}={s:.1f} dB" for k, s in enumerate(snr))
      + f" maxdiff={np.max(np.abs(b2 - a2)):.0f} lag={lag} probek={m}")
