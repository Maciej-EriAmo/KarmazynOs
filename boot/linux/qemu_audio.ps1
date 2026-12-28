# Bramka dźwięku płyty (krok D2 w Documents/RADIOZAUR_ASTRAEDIT.md).
#
# Przebieg 1: QEMU z virtio-sound-pci i audiodev wav (wyjście karty trafia do
# pliku). Na serialu: `dzwiek` pokazuje urządzenie, `dzwiek sinus 440 1500`
# gra w tle przez ALSA (ioctl, bez libasound) i konsola od razu odpowiada
# (`lua return 6*7` = 42 w trakcie), po chwili `dzwiek` = koniec 1500 ms.
# Potem `dzwiek sinus 880 60000` i `dzwiek stop` po ok. 1 s. Zły argument daje
# usage. Nagrany WAV: pierwszy odcinek >= 1,2 s i 440 +-10 Hz (przejścia przez
# zero), drugi odcinek 880 +-20 Hz i krótszy niż 5 s (stop działa).
# Przebieg 2 (negatywny): bez karty `dzwiek sinus` = czytelny błąd, PID 1 żyje
# (`lua return 6*7` = 42).
#
# -Radio (krok R1): tylko przebieg radia. Sieć użytkownika QEMU + karta;
# na hoście atrapa DNS (dns_atrapa.py: radio.test → 10.0.2.2) i atrapa stacji
# (radio_atrapa.py: 302 → strumień MP3 z ICY, ton 440 Hz z
# native/karmazyn_radio/tests/dane/ton440.mp3 w pętli). Na serialu:
# net dns serwer · radio dodaj atrapa http://radio.test:<port>/stacja · radio
# katalog radio.test:<port> · radio szukaj ton (katalog jak Radio-Browser: 1
# wynik, 2 pominięte) · radio dodaj ton w1 · radio · radio graj w1 · lua
# (konsola odpowiada) · radio stan (tytuł ICY) · radio stop · radio glosnosc 50
# · radio graj …/lista.pls (PLS: https pominięty, 404, strumień) · radio stan
# (głośność, playlista) · radio glosnosc +10 (na żywo) · radio stop · radio graj
# …/zrywa (pierwsze połączenie urwane po ok. 3 s) · po 14 s radio stan (gra znowu)
# i dziennik (servitor:radio wznowione) · radio stop ·
# radio stop · https (odmowa: TLS) · 404 · lua. Nagranie: ton 440 +-10 Hz,
# łącznie >= 3 s; szczyt ostatnich 1,5 s (głośność 60) <= 0,35 szczytu
# pierwszych 2 s (głośność 100; krzywa sześcienna: 0,216). Wynik QEMU_AUDIO_RADIO_OK.
#
# Exit 0 = PASS, 1 = FAIL, 2 = brak qemu albo ISO (najpierw scripts\build_linux_shell.ps1).
param([switch]$Radio)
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

# Jeden rozruch: kroki @{ expect = regex; send = linia; wait = s }; wysyła
# linię, gdy serial pokaże regex (po `wait` sekundach, jeśli podane). Na końcu `quit` przez monitor QEMU (plik WAV dostaje
# poprawny nagłówek przy zamknięciu). Zwraca tekst serialu.
$script:NetArgs = @("-net", "none")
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
        "-chardev", "socket,id=ser,host=127.0.0.1,port=${sport},server=on,wait=off",
        "-serial", "chardev:ser",
        "-monitor", "tcp:127.0.0.1:${mport},server=on,wait=off"
    ) + $script:NetArgs + $extra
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
                if ($steps[$i].wait) { Start-Sleep -Seconds $steps[$i].wait }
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

# Analiza WAV z QEMU. Wyjście wav zapisuje tylko czas, gdy strumień gra
# (cisza między odtworzeniami znika), więc tony dzielimy po częstotliwości:
# okna 50 ms lewego kanału, w każdym przejścia przez zero; kolejne głośne
# okna o podobnej częstotliwości (+-15%) to jeden odcinek, odcinki krótsze
# niż 2 okna (przejścia) odpadają.
# Szczyt lewego kanału w pierwszych $s1 s i w ostatnich $s2 s nagrania.
function Get-Peaks([string]$path, [double]$s1, [double]$s2) {
    $b = [IO.File]::ReadAllBytes($path)
    $rate = [BitConverter]::ToInt32($b, 24)
    $ch = [BitConverter]::ToInt16($b, 22)
    $frames = [int](($b.Length - 44) / (2 * $ch))
    $peak = {
        param($od, $do)
        $m = 0
        for ($f = $od; $f -lt $do; $f++) {
            $v = [Math]::Abs([int][BitConverter]::ToInt16($b, 44 + $f * 2 * $ch))
            if ($v -gt $m) { $m = $v }
        }
        $m
    }
    $n1 = [Math]::Min($frames, [int]($rate * $s1))
    $n2 = [Math]::Max(0, $frames - [int]($rate * $s2))
    return @{ poczatek = (& $peak 0 $n1); koniec = (& $peak $n2 $frames) }
}

function Measure-Wav([string]$path) {
    $b = [IO.File]::ReadAllBytes($path)
    if ($b.Length -lt 48) { return @() }
    $rate = [BitConverter]::ToInt32($b, 24)
    $ch = [BitConverter]::ToInt16($b, 22)
    $frames = [int](($b.Length - 44) / (2 * $ch))
    $win = [int]($rate / 20)
    $okna = @()
    for ($o = 0; $o + $win -le $frames; $o += $win) {
        $cross = 0
        $peak = 0
        # od ostatniej próbki poprzedniego okna: przejście na styku też się liczy
        $prev = [BitConverter]::ToInt16($b, 44 + [Math]::Max($o - 1, 0) * 2 * $ch)
        for ($f = $o; $f -lt $o + $win; $f++) {
            $v = [BitConverter]::ToInt16($b, 44 + $f * 2 * $ch)
            if ([Math]::Abs([int]$v) -gt $peak) { $peak = [Math]::Abs([int]$v) }
            if (($prev -lt 0 -and $v -ge 0) -or ($prev -ge 0 -and $v -lt 0)) { $cross++ }
            $prev = $v
        }
        $okna += , @{ glosne = ($peak -gt 1000); hz = $cross / 2.0 * 20 }
    }
    $segs = @()
    $cur = $null
    foreach ($w in $okna + @(@{ glosne = $false; hz = 0 })) {
        $same = $cur -and $w.glosne -and [Math]::Abs($w.hz - $cur.hz) -le 0.15 * $cur.hz
        if ($same) {
            $cur.n++
            $cur.suma += $w.hz
            continue
        }
        if ($cur -and $cur.n -ge 2) {
            $segs += , @{ rate = $rate; ch = $ch; sekundy = $cur.n / 20.0; hz = $cur.suma / $cur.n }
        }
        $cur = if ($w.glosne) { @{ n = 1; hz = $w.hz; suma = $w.hz } } else { $null }
    }
    return $segs
}

function Get-FreePort {
    $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $l.Start(); $p = $l.LocalEndpoint.Port; $l.Stop(); return $p
}

if ($Radio) {
    $wav = Join-Path $Repo "out\karmazyn-radio.wav"
    if (Test-Path $wav) { Remove-Item $wav -Force }
    $dnsPort = Get-FreePort
    $httpPort = Get-FreePort
    $mp3 = Join-Path $Repo "native\karmazyn_radio\tests\dane\ton440.mp3"
    $dnsSrv = Start-Process -FilePath "python" -ArgumentList "`"$(Join-Path $PSScriptRoot 'dns_atrapa.py')`" $dnsPort" -PassThru -NoNewWindow -RedirectStandardOutput (Join-Path $env:TEMP "karmazyn_radio_dns_$PID.txt")
    $radioSrv = Start-Process -FilePath "python" -ArgumentList "`"$(Join-Path $PSScriptRoot 'radio_atrapa.py')`" $httpPort `"$mp3`"" -PassThru -NoNewWindow -RedirectStandardOutput (Join-Path $env:TEMP "karmazyn_radio_http_$PID.txt")
    $script:NetArgs = @("-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0")
    $stepsR = @(
        @{ expect = 'k\$ '; send = "net dns serwer 10.0.2.2:$dnsPort" },
        @{ expect = 'net dns serwer: '; send = "radio dodaj atrapa http://radio.test:$httpPort/stacja" },
        @{ expect = 'radio: atrapa = '; send = "radio katalog radio.test:$httpPort" },
        @{ expect = 'radio: katalog: '; send = "radio szukaj ton" },
        @{ expect = 'radio: [^\r\n]+'; send = "radio dodaj ton w1" },
        @{ expect = 'radio: [^\r\n]+'; send = "radio" },
        @{ expect = '2\. ton'; send = "radio graj w1" },
        @{ expect = 'radio: [^\r\n]+'; send = "lua return 6*7" },
        @{ expect = '(?m)^42\s*$'; send = "radio stan"; wait = 6 },
        @{ expect = 'radio: [^\r\n]+'; send = "radio stop"; wait = 1 },
        @{ expect = 'radio: [^\r\n]+'; send = "radio glosnosc 50" },
        @{ expect = 'radio: [^\r\n]+'; send = "radio graj http://radio.test:$httpPort/lista.pls" },
        @{ expect = 'radio: [^\r\n]+'; send = "radio stan"; wait = 3 },
        @{ expect = 'radio: [^\r\n]+'; send = "radio glosnosc +10" },
        @{ expect = 'radio: [^\r\n]+'; send = "radio stop"; wait = 3 },
        @{ expect = 'radio: [^\r\n]+'; send = "radio graj http://radio.test:$httpPort/zrywa" },
        @{ expect = 'radio: [^\r\n]+'; send = "radio stan"; wait = 14 },
        @{ expect = 'radio: [^\r\n]+'; send = "dziennik 40" },
        @{ expect = 'k\$ '; send = "radio stop" },
        @{ expect = 'radio: [^\r\n]+'; send = "radio graj https://radio.test/s" },
        @{ expect = 'radio: [^\r\n]+'; send = "radio graj http://radio.test:$httpPort/brak" },
        @{ expect = 'radio: [^\r\n]+'; send = "lua return 7*8" }
    )
    $audio = @("-audiodev", "wav,id=snd0,path=$wav", "-device", "virtio-sound-pci,audiodev=snd0")
    try {
        $tR = Invoke-Board $audio $stepsR '(?m)^56\s*$' 180
    } finally {
        foreach ($p in @($dnsSrv, $radioSrv)) { if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } }
    }
    Write-Host "=== radio ==="
    Write-Host $tR
    $fail = @()
    if ($tR -notmatch "radio: atrapa = http://radio\.test:$httpPort/stacja") { $fail += "stacja nie dodana" }
    if ($tR -notmatch "w1\. Atrapa Ton \[PL MP3 64 kb/s\]  http://radio\.test:$httpPort/stacja") { $fail += "radio szukaj bez wyniku z katalogu" }
    if ($tR -notmatch "radio: 1 wyników z radio\.test:$httpPort, pominięte 2") { $fail += "katalog: zła liczba wyników albo pominiętych" }
    if ($tR -notmatch "radio: ton = http://radio\.test:$httpPort/stacja") { $fail += "radio dodaj w1 nie zapisał stacji" }
    if ($tR -notmatch 'radio: gra Atrapa Ton «Atrapa FM» \(44100x\d, 64 kb/s\)') { $fail += "radio nie ruszyło (wynik katalogu, przekierowanie, ICY, MP3)" }
    if ($tR -notmatch '(?m)^42\s*$') { $fail += "konsola nie odpowiada, gdy gra radio" }
    if ($tR -notmatch 'radio: Atrapa Ton — tytuł: Ton 440 Hz; gra: \d+ ms') { $fail += "radio stan bez tytułu ICY albo nie gra" }
    if ($tR -notmatch 'radio: głośność 50') { $fail += "radio glosnosc 50 bez odpowiedzi" }
    if ($tR -notmatch "radio: gra http://radio\.test:$httpPort/lista\.pls «Atrapa FM» \(44100x\d, 64 kb/s, z playlisty\)") { $fail += "playlista PLS nie rozwinięta" }
    if ($tR -notmatch "głośność 50; http://radio\.test:$httpPort/strumien \(z http://radio\.test:$httpPort/lista\.pls\)") { $fail += "radio stan bez głośności albo playlisty" }
    if ($tR -notmatch 'radio: głośność 60') { $fail += "radio glosnosc +10 nie zadziałało" }
    if ($tR -notmatch "radio: gra http://radio\.test:$httpPort/zrywa [^\r\n]*; servitor radio wznowi po zerwaniu") { $fail += "servitor radio nie wszedł w zasięg przy radio graj" }
    if ($tR -notmatch "servitor:radio wznowione po: serwer zamknął strumień; gra http://radio\.test:$httpPort/zrywa") { $fail += "servitor radio nie wznowił zerwanego strumienia" }
    if ($tR -notmatch "radio: http://radio\.test:$httpPort/zrywa — tytuł: Ton 440 Hz; gra: \d+ ms") { $fail += "po wznowieniu radio nie gra" }
    if ($tR -notmatch "radio: http://radio\.test:$httpPort/zrywa zatrzymane po \d+ ms") { $fail += "radio stop po wznowieniu nie zatrzymał" }
    if ($tR -notmatch "http://radio\.test:$httpPort/strumien") { $fail += "brak adresu po przekierowaniu" }
    if ($tR -notmatch 'radio: Atrapa Ton zatrzymane po \d+ ms') { $fail += "radio stop nie zatrzymał" }
    if ($tR -notmatch 'radio: [^\r\n]*https wymaga TLS') { $fail += "https bez czytelnej odmowy" }
    if ($tR -notmatch 'radio: [^\r\n]*/brak: HTTP 404') { $fail += "404 bez czytelnego błędu" }
    if ($tR -notmatch '(?m)^56\s*$') { $fail += "PID 1 nie odpowiada po radiu" }
    if (-not (Test-Path $wav)) {
        $fail += "QEMU nie zapisał $wav"
    } else {
        $segs = @(Measure-Wav $wav)
        $suma = 0.0
        foreach ($m in $segs) {
            Write-Host ("WAV: {0} Hz x{1}, odcinek {2:N2} s, częstotliwość {3:N1} Hz" -f $m.rate, $m.ch, $m.sekundy, $m.hz)
            if ([Math]::Abs($m.hz - 440) -le 10) { $suma += $m.sekundy }
        }
        if ($suma -lt 3) { $fail += ("tonu 440 Hz w nagraniu {0:N2} s zamiast >= 3 s" -f $suma) }
        $pk = Get-Peaks $wav 2.0 1.5
        Write-Host ("WAV szczyt: początek {0}, koniec {1}" -f $pk.poczatek, $pk.koniec)
        if ($pk.poczatek -lt 1000) { $fail += "początek nagrania za cichy ($($pk.poczatek))" }
        if ($pk.koniec -le 0 -or $pk.koniec -gt 0.35 * $pk.poczatek) { $fail += "głośność nie ściszyła wyjścia (szczyt końca $($pk.koniec) przy początku $($pk.poczatek))" }
    }
    if ($fail.Count -eq 0) { Write-Host "QEMU_AUDIO_RADIO_OK"; exit 0 }
    foreach ($f in $fail) { Write-Host "FAIL: $f" }
    exit 1
}

# --- przebieg 1: karta virtio-sound, wyjście do pliku
$wav = Join-Path $Repo "out\karmazyn-audio.wav"
if (Test-Path $wav) { Remove-Item $wav -Force }
$steps1 = @(
    @{ expect = 'k\$ '; send = "dzwiek" },
    @{ expect = 'dzwiek: urz.dzenie /dev/snd/pcmC\d+D\d+p; cisza'; send = "dzwiek sinus 440 1500" },
    # konsola odpowiada, gdy dźwięk gra
    @{ expect = 'dzwiek: gra sinus 440 Hz'; send = "lua return 6*7" },
    @{ expect = '(?m)^42\s*$'; send = "dzwiek"; wait = 4 },
    @{ expect = 'dzwiek: urz.dzenie [^;]+; koniec: 1500 ms'; send = "dzwiek sinus 880 60000" },
    @{ expect = 'dzwiek: gra sinus 880 Hz'; send = "dzwiek stop"; wait = 1 },
    @{ expect = 'dzwiek: zatrzymano po \d+ ms'; send = "dzwiek sinus 440 0" },
    @{ expect = 'usage: dzwiek sinus'; send = "lua return 7*8" }
)
$audio = @("-audiodev", "wav,id=snd0,path=$wav", "-device", "virtio-sound-pci,audiodev=snd0")
$t1 = Invoke-Board $audio $steps1 '(?m)^56\s*$' 150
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
if ($t1 -notmatch 'dzwiek: urz.dzenie /dev/snd/pcmC\d+D\d+p; cisza') { $fail += "brak urządzenia /dev/snd w przebiegu 1" }
if ($t1 -notmatch 'dzwiek: gra sinus 440 Hz, 1500 ms \(44100x2\)') { $fail += "sinus nie ruszył w tle" }
if ($t1 -notmatch '(?m)^42\s*$') { $fail += "konsola nie odpowiada, gdy gra dźwięk" }
if ($t1 -notmatch 'koniec: 1500 ms, atomów 2,') { $fail += "sinus nie skończył po 1500 ms (2 atomy)" }
if ($t1 -notmatch 'dzwiek: zatrzymano po \d+ ms') { $fail += "dzwiek stop nie zatrzymał" }
if ($t1 -notmatch 'usage: dzwiek sinus') { $fail += "zły argument bez usage" }
if ($t1 -notmatch '(?m)^56\s*$') { $fail += "PID 1 nie odpowiada po dźwięku" }
if (-not (Test-Path $wav)) {
    $fail += "QEMU nie zapisał $wav"
} else {
    $segs = @(Measure-Wav $wav)
    foreach ($m in $segs) {
        Write-Host ("WAV: {0} Hz x{1}, odcinek {2:N2} s, częstotliwość {3:N1} Hz" -f $m.rate, $m.ch, $m.sekundy, $m.hz)
    }
    if ($segs.Count -ne 2) {
        $fail += "w nagraniu $($segs.Count) odcinków dźwięku zamiast 2"
    } else {
        if ($segs[0].sekundy -lt 1.2) { $fail += ("za krótki pierwszy ton: {0:N2} s" -f $segs[0].sekundy) }
        if ([Math]::Abs($segs[0].hz - 440) -gt 10) { $fail += ("pierwszy ton {0:N1} Hz zamiast 440" -f $segs[0].hz) }
        if ([Math]::Abs($segs[1].hz - 880) -gt 20) { $fail += ("drugi ton {0:N1} Hz zamiast 880" -f $segs[1].hz) }
        if ($segs[1].sekundy -ge 5) { $fail += ("stop nie uciął drugiego tonu: {0:N2} s" -f $segs[1].sekundy) }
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
