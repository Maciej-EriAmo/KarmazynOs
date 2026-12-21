# Bramka dźwięku płyty (krok D2 w Documents/RADIOZAUR_ASTRAEDIT.md).
#
# Przebieg 1: QEMU z virtio-sound-pci i audiodev wav (wyjście karty trafia do
# pliku). Na serialu: `dzwiek` pokazuje urządzenie, `dzwiek sinus 440 1500`
# gra przez ALSA (ioctl, bez libasound), zły argument daje usage, potem
# `lua return 6*7` = 42. Nagrany WAV musi mieć >= 1,2 s dźwięku o częstotliwości
# 440 Hz (+-10, przejścia przez zero).
# Przebieg 2 (negatywny): bez karty `dzwiek sinus` = czytelny błąd, PID 1 żyje
# (`lua return 6*7` = 42).
#
# Exit 0 = PASS, 1 = FAIL, 2 = brak qemu albo ISO (najpierw scripts\build_linux_shell.ps1).
$ErrorActionPreference = "Stop"
$Repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$iso = Join-Path $Repo "out\KarmazynOS.iso"
if (-not (Test-Path $iso)) {
    Write-Host "Brak $iso"
    exit 2
}
$qemu = $env:QEMU_BIN
if (-not $qemu) {
    $cmd = Get-Command qemu-system-x86_64 -ErrorAction SilentlyContinue
    if ($cmd) { $qemu = $cmd.Source }
}
if (-not $qemu) { $qemu = "C:\Program Files\qemu\qemu-system-x86_64.exe" }
if (-not (Test-Path $qemu)) {
    Write-Host "Brak qemu-system-x86_64."
    exit 2
}
[Console]::OutputEncoding = [Text.Encoding]::UTF8

function Connect-Tcp([int]$port, [int]$seconds) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $deadline) {
        try {
            $c = New-Object System.Net.Sockets.TcpClient
            $c.Connect("127.0.0.1", $port)
            return $c
        } catch {
            Start-Sleep -Milliseconds 200
        }
    }
    return $null
}

# Jeden rozruch: kroki @{ expect = regex; send = linia }; wysyła linię, gdy
# serial pokaże regex. Na końcu `quit` przez monitor QEMU (plik WAV dostaje
# poprawny nagłówek przy zamknięciu). Zwraca tekst serialu.
function Invoke-Board([string[]]$extra, [object[]]$steps, [string]$doneRegex, [int]$seconds) {
    $sport = 45460
    $mport = 45461
    $err = Join-Path $env:TEMP "karmazyn_qemu_audio.err"
    $args = @(
        "-machine", "pc,accel=tcg",
        "-m", "256",
        "-boot", "d",
        "-cdrom", $iso,
        "-no-reboot",
        "-display", "none",
        "-vga", "none",
        "-net", "none",
        "-chardev", "socket,id=ser,host=127.0.0.1,port=${sport},server=on,wait=off",
        "-serial", "chardev:ser",
        "-monitor", "tcp:127.0.0.1:${mport},server=on,wait=off"
    ) + $extra
    $proc = Start-Process -FilePath $qemu -ArgumentList $args -PassThru -NoNewWindow -RedirectStandardError $err
    $client = $null
    $text = ""
    try {
        $client = Connect-Tcp $sport 8
        if (-not $client) {
            Write-Host "QEMU nie otworzył serialu."
            if (Test-Path $err) { Get-Content $err | Write-Host }
            return ""
        }
        $stream = $client.GetStream()
        $buf = New-Object byte[] 4096
        $chars = New-Object char[] 4096
        $dec = [Text.Encoding]::UTF8.GetDecoder()
        $end = (Get-Date).AddSeconds($seconds)
        $i = 0
        $mark = 0
        while ((Get-Date) -lt $end) {
            if (-not $proc.HasExited -and $stream.DataAvailable) {
                $n = $stream.Read($buf, 0, $buf.Length)
                if ($n -gt 0) {
                    $c = $dec.GetChars($buf, 0, $n, $chars, 0)
                    $text += [string]::new($chars, 0, $c)
                }
            } else {
                Start-Sleep -Milliseconds 100
            }
            # regex kroku sprawdzany tylko na tekście po poprzednim wysłaniu
            if ($i -lt $steps.Count -and $text.Substring($mark) -match $steps[$i].expect) {
                $mark = $text.Length
                $payload = [Text.Encoding]::UTF8.GetBytes($steps[$i].send + "`n")
                $stream.Write($payload, 0, $payload.Length)
                $i++
            }
            if ($i -ge $steps.Count -and $text.Substring($mark) -match $doneRegex) { break }
        }
        $mon = Connect-Tcp $mport 2
        if ($mon) {
            $q = [Text.Encoding]::ASCII.GetBytes("quit`n")
            $mon.GetStream().Write($q, 0, $q.Length)
            $proc.WaitForExit(5000) | Out-Null
            $mon.Close()
        }
    } finally {
        if ($client) { $client.Close() }
        if ($proc -and -not $proc.HasExited) {
            Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        }
    }
    return $text
}

# Analiza WAV z QEMU: lewy kanał, odcinek głośny (|x| > 1000), przejścia przez zero.
function Measure-Wav([string]$path) {
    $b = [IO.File]::ReadAllBytes($path)
    if ($b.Length -lt 48) { return $null }
    $rate = [BitConverter]::ToInt32($b, 24)
    $ch = [BitConverter]::ToInt16($b, 22)
    $frames = [int](($b.Length - 44) / (2 * $ch))
    $first = -1
    $last = -1
    for ($f = 0; $f -lt $frames; $f++) {
        $v = [BitConverter]::ToInt16($b, 44 + $f * 2 * $ch)
        if ([Math]::Abs([int]$v) -gt 1000) {
            if ($first -lt 0) { $first = $f }
            $last = $f
        }
    }
    if ($first -lt 0) { return @{ rate = $rate; ch = $ch; sekundy = 0; hz = 0 } }
    $cross = 0
    $prev = [BitConverter]::ToInt16($b, 44 + $first * 2 * $ch)
    for ($f = $first + 1; $f -le $last; $f++) {
        $v = [BitConverter]::ToInt16($b, 44 + $f * 2 * $ch)
        if (($prev -lt 0 -and $v -ge 0) -or ($prev -ge 0 -and $v -lt 0)) { $cross++ }
        $prev = $v
    }
    $sec = ($last - $first + 1) / [double]$rate
    return @{ rate = $rate; ch = $ch; sekundy = $sec; hz = ($cross / 2.0) / $sec }
}

# --- przebieg 1: karta virtio-sound, wyjście do pliku
$wav = Join-Path $Repo "out\karmazyn-audio.wav"
if (Test-Path $wav) { Remove-Item $wav -Force }
$steps1 = @(
    @{ expect = 'k\$ '; send = "dzwiek" },
    @{ expect = 'dzwiek: urz.dzenie /dev/snd/pcmC\d+D\d+p'; send = "dzwiek sinus 440 1500" },
    @{ expect = 'dzwiek: \d+ ramek'; send = "dzwiek sinus 440 0" },
    @{ expect = 'usage: dzwiek sinus'; send = "lua return 6*7" }
)
$audio = @("-audiodev", "wav,id=snd0,path=$wav", "-device", "virtio-sound-pci,audiodev=snd0")
$t1 = Invoke-Board $audio $steps1 '(?m)^42\s*$' 120
Write-Host "=== przebieg 1 (virtio-sound) ==="
Write-Host $t1

# --- przebieg 2: bez karty
$steps2 = @(
    @{ expect = 'k\$ '; send = "dzwiek sinus 440 500" },
    @{ expect = 'dzwiek: brak urz.dzenia'; send = "lua return 6*7" }
)
$t2 = Invoke-Board @() $steps2 '(?m)^42\s*$' 90
Write-Host "=== przebieg 2 (bez karty) ==="
Write-Host $t2

$fail = @()
if ($t1 -notmatch 'dzwiek: urz.dzenie /dev/snd/pcmC\d+D\d+p') { $fail += "brak urządzenia /dev/snd w przebiegu 1" }
if ($t1 -notmatch 'dzwiek: 75 ramek \(1500 ms, 44100x2\)') { $fail += "sinus nie zagrał 75 ramek" }
if ($t1 -notmatch 'usage: dzwiek sinus') { $fail += "zły argument bez usage" }
if ($t1 -notmatch '(?m)^42\s*$') { $fail += "PID 1 nie odpowiada po dźwięku" }
if (-not (Test-Path $wav)) {
    $fail += "QEMU nie zapisał $wav"
} else {
    $m = Measure-Wav $wav
    if (-not $m) {
        $fail += "pusty WAV"
    } else {
        Write-Host ("WAV: {0} Hz x{1}, dźwięk {2:N2} s, częstotliwość {3:N1} Hz" -f $m.rate, $m.ch, $m.sekundy, $m.hz)
        if ($m.sekundy -lt 1.2) { $fail += ("za krótki dźwięk: {0:N2} s" -f $m.sekundy) }
        if ([Math]::Abs($m.hz - 440) -gt 10) { $fail += ("częstotliwość {0:N1} Hz zamiast 440" -f $m.hz) }
    }
}
if ($t2 -notmatch 'dzwiek: brak urz.dzenia') { $fail += "bez karty brak czytelnego błędu" }
if ($t2 -notmatch '(?m)^42\s*$') { $fail += "bez karty PID 1 nie odpowiada" }

if ($fail.Count -eq 0) {
    Write-Host "QEMU_AUDIO_OK"
    exit 0
}
foreach ($f in $fail) { Write-Host "FAIL: $f" }
exit 1
