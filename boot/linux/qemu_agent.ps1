# Agent end to end: płyta ↔ Karmin_DB (DBase cynober_server.py na hoście) ↔ listener Karmin_Ae.
#   db connect 10.0.2.2 <port> (TOFU „t”) · agent status · agent pytaj <pytanie z "cytatem">
#   · agent czytaj (jeszcze oczekuje) · po 6 s agent czytaj (odpowiedź) · agent status · agent czyść
# Serwer i listener dzielą tymczasowy CYNOBER_DATA_HOME (ten sam węzeł, listener ufa serwerowi 1.3).
# Listener: HOLON_LLM_BACKEND=mock (bez zewnętrznego LLM), poll co 1 s, świat szyny karmin_ae.
# Listener leży poza repo: KARMIN_AE (domyślnie C:\Users\drwis\Karmin_Ae\karmazyn_listener.py).
# Odpowiedź jest podpisana kluczem węzła listenera; płyta ufa przypiętemu serwerowi.
# -Forger: zamiast listenera boot/linux/agent_forger.py podkłada odpowiedź podpisaną
# obcym kluczem — płyta ma ją odrzucić (test negatywny).
# Exit 0 = pass, 1 = fail, 2 = brak qemu, ISO, DBase albo listenera.
param([switch]$Forger)
$ErrorActionPreference = "Stop"
$Repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$iso = Join-Path $Repo "out\KarmazynOS.iso"
$dbase = if ($env:KARMAZYN_DBASE) { $env:KARMAZYN_DBASE } else { "C:\Users\drwis\DBase" }
$karminAe = if ($env:KARMIN_AE) { $env:KARMIN_AE } else { "C:\Users\drwis\Karmin_Ae" }
if (-not (Test-Path $iso)) { Write-Host "Brak $iso"; exit 2 }
if (-not (Test-Path (Join-Path $dbase "cynober_server.py"))) { Write-Host "Brak DBase: $dbase"; exit 2 }
if (-not (Test-Path (Join-Path $karminAe "karmazyn_listener.py"))) { Write-Host "Brak listenera: $karminAe"; exit 2 }
$qemu = $env:QEMU_BIN
if (-not $qemu) {
    $cmd = Get-Command qemu-system-x86_64 -ErrorAction SilentlyContinue
    if ($cmd) { $qemu = $cmd.Source }
}
if (-not $qemu) { $qemu = "C:\Program Files\qemu\qemu-system-x86_64.exe" }
if (-not (Test-Path $qemu)) { Write-Host "Brak qemu-system-x86_64."; exit 2 }

function Get-FreePort {
    $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $l.Start(); $p = $l.LocalEndpoint.Port; $l.Stop(); return $p
}
$dbPort = Get-FreePort
$serPort = Get-FreePort
# serwer i listener: ten sam katalog danych = ten sam węzeł (listener ufa serwerowi jako "self")
$home_ = Join-Path $env:TEMP ("karmazyn_agent_" + $PID)

function Start-Py($script, $argline, $dir, $extra) {
    $psi = [Diagnostics.ProcessStartInfo]::new("python", "$script $argline")
    $psi.WorkingDirectory = $dir
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    foreach ($k in @("KARM_HSS_PROFILE", "KARM_PSK", "KARM_QKD_SEED", "CYNOBER_MIN_CRYPTO", "CYNOBER_SERVER_PK")) { $psi.Environment.Remove($k) | Out-Null }
    $psi.Environment["CYNOBER_DATA_HOME"] = $home_
    $psi.Environment["PYTHONIOENCODING"] = "utf-8"
    foreach ($kv in $extra.GetEnumerator()) { $psi.Environment[$kv.Key] = $kv.Value }
    $p = [Diagnostics.Process]::Start($psi)
    return @{ p = $p; out = $p.StandardOutput.ReadToEndAsync(); err = $p.StandardError.ReadToEndAsync() }
}

$srv = Start-Py "cynober_server.py" "127.0.0.1 $dbPort" $dbase @{}
$ready = $false
for ($i = 0; $i -lt 60 -and -not $ready; $i++) {
    try { $c = [Net.Sockets.TcpClient]::new("127.0.0.1", $dbPort); $c.Close(); $ready = $true } catch { Start-Sleep -Milliseconds 250 }
}
Start-Sleep -Milliseconds 400
if ($Forger) {
    $lst = Start-Py (Join-Path $PSScriptRoot "agent_forger.py") "127.0.0.1 $dbPort" $dbase @{ DBASE_ROOT = $dbase }
} else {
    $lst = Start-Py "karmazyn_listener.py" "--host 127.0.0.1 --port $dbPort" $karminAe @{ HOLON_LLM_BACKEND = "mock"; KM_POLL_SEC = "1" }
}

$args = @(
    "-machine", "pc,accel=tcg", "-m", "256", "-boot", "d", "-cdrom", $iso,
    "-no-reboot", "-display", "none", "-vga", "none",
    "-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0",
    "-chardev", "socket,id=ser,host=127.0.0.1,port=${serPort},server=on,wait=off",
    "-serial", "chardev:ser"
)
$proc = Start-Process -FilePath $qemu -ArgumentList $args -PassThru -NoNewWindow
$question = 'co to jest "substrat" T×reach?'
# "@wait N" = odczekaj N s i wyślij pustą linię (nowy prompt)
$cmds = @("db connect 10.0.2.2 $dbPort", "agent status", "agent pytaj $question", "agent czytaj",
    "@wait 6", "agent czytaj", "agent status", "agent czyść", "agent status")
$text = ""
$client = $null
try {
    for ($i = 0; $i -lt 40 -and -not $client; $i++) {
        try { $client = [Net.Sockets.TcpClient]::new("127.0.0.1", $serPort) } catch { Start-Sleep -Milliseconds 200 }
    }
    if (-not $client) { Write-Host "QEMU nie otworzył serialu."; exit 1 }
    $stream = $client.GetStream()
    $buf = New-Object byte[] 8192
    $chars = New-Object char[] 8192
    $dec = [Text.Encoding]::UTF8.GetDecoder()
    $end = (Get-Date).AddSeconds(150)
    $i = 0; $seen = 0; $done = $null; $answered = 0; $waitUntil = $null
    while ((Get-Date) -lt $end) {
        if ($stream.DataAvailable) {
            $n = $stream.Read($buf, 0, $buf.Length)
            $c = $dec.GetChars($buf, 0, $n, $chars, 0)
            $text += [string]::new($chars, 0, $c)
        } else { Start-Sleep -Milliseconds 100 }
        $questions = ([regex]::Matches($text, '\[t/N\]: ')).Count
        if ($questions -gt $answered) {
            $answered = $questions
            $p = [Text.Encoding]::UTF8.GetBytes("t`n"); $stream.Write($p, 0, $p.Length)
        }
        if ($waitUntil -and (Get-Date) -gt $waitUntil) {
            $waitUntil = $null
            $p = [Text.Encoding]::UTF8.GetBytes("`n"); $stream.Write($p, 0, $p.Length)
        }
        $prompts = ([regex]::Matches($text, 'k\$ ')).Count
        if ($prompts -gt $seen -and -not $waitUntil) {
            $seen = $prompts
            if ($i -lt $cmds.Count) {
                $cmd = $cmds[$i]; $i++
                if ($cmd -match '^@wait (\d+)$') {
                    $waitUntil = (Get-Date).AddSeconds([int]$Matches[1])
                } else {
                    $p = [Text.Encoding]::UTF8.GetBytes($cmd + "`n"); $stream.Write($p, 0, $p.Length)
                }
            } elseif (-not $done) { $done = (Get-Date).AddSeconds(1) }
        }
        if ($done -and (Get-Date) -gt $done) { break }
    }
} finally {
    if ($client) { $client.Close() }
    if ($proc -and -not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
    foreach ($x in @($lst, $srv)) { if (-not $x.p.HasExited) { $x.p.Kill() } }
}
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$k = $text.IndexOf("karmazyn_shell")
Write-Host $(if ($k -ge 0) { $text.Substring($k) } else { $text })
Write-Host "----- listener:"; Write-Host $lst.out.Result; Write-Host $lst.err.Result
Write-Host "----- serwer (ostatnie):"; Write-Host (($srv.out.Result -split "`n") | Select-Object -Last 12)
if ($Forger) {
    $checks = [ordered]@{
        'tunel'            = $text -match "db: 10\.0\.2\.2:$dbPort ecdh hsl=true"
        'pytanie wysłane'  = $text -match 'agent: wysłano \[[0-9a-f]+\]'
        'podróbka podana'  = $lst.out.Result -match '\[forger\] podłożono'
        'podróbka odrzucona' = $text -match 'agent: odpowiedź podpisana przez inny węzeł niż zaufany — odpowiedź odrzucona'
        'bez podróbki'     = ($text -notmatch '(?m)^PODROBIONE') -and ($text -notmatch 'odpowiedź = PODROBIONE')
        'stan nie gotowe'  = $text -notmatch 'stan  = gotowe'
    }
} else {
    $checks = [ordered]@{
        'tunel'           = $text -match "db: 10\.0\.2\.2:$dbPort ecdh hsl=true"
        'pytanie wysłane' = $text -match 'agent: wysłano \[[0-9a-f]+\]'
        'odpowiedź'       = $text -match ([regex]::Escape("Ostatni user: $question"))
        'status gotowe'   = $text -match 'stan  = gotowe'
        'podpisane'       = $lst.out.Result -match 'podpisane'
        'czyść'           = $text -match 'agent: usunięto \[[0-9a-f]+\]'
    }
}
$checks.GetEnumerator() | ForEach-Object { Write-Host ("{0} {1}" -f $(if ($_.Value) { "OK  " } else { "BRAK" }), $_.Key) }
Remove-Item $home_ -Recurse -Force -ErrorAction SilentlyContinue
if (-not ($checks.Values -contains $false)) { Write-Host "AGENT E2E PASS"; exit 0 }
Write-Host "AGENT E2E FAIL"; exit 1
