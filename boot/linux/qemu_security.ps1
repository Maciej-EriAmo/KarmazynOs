# Polityka ochrony (Documents/SECURITY_POLICY.md): tryb zwykły i ścisły.
# Jądro i initramfs z out/ wprost (bez GRUB-a), linia z grub.cfg bez
# KARMAZYN_IP/GW/DISK i KARMAZYN_LUA_BUDGET (pierwszy z dwóch takich samych kluczy wygrywa), z osłabieniami:
#   CYNOBER_TOFU=accept KARMAZYN_FS_MIRROR=1 KARMAZYN_LUA_BUDGET=0
# Trzy rozruchy:
#   zwykły  — [WARN] ochrona wymienia trzy osłabienia, `ochrona` mówi „działa”;
#             pętli Lua nie uruchamiamy (bez limitu wisiałaby).
#   ścisły  — KARMAZYN_SECURITY=strict: [ OK ] ochrona — tryb ścisły, odrzucone: …;
#             `lua while true do end` trafia na limit instrukcji (KARMAZYN_LUA_BUDGET=0
#             zdjęte), następny chunk działa.
#   nieznany — KARMAZYN_SECURITY=xyz: też tryb ścisły (odmowa domyślna).
# Exit 0 = pass, 1 = fail, 2 = brak qemu albo plików płyty.
$ErrorActionPreference = "Stop"
$Repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$kernel = Join-Path $Repo "out\linux-iso-root\boot\vmlinuz"
$initrd = Join-Path $Repo "out\linux-iso-root\boot\initramfs.cpio"
if (-not (Test-Path $kernel) -or -not (Test-Path $initrd)) { Write-Host "Brak $kernel / $initrd (scripts\build_linux_shell.ps1)"; exit 2 }
$qemu = $env:QEMU_BIN
if (-not $qemu) {
    $cmd = Get-Command qemu-system-x86_64 -ErrorAction SilentlyContinue
    if ($cmd) { $qemu = $cmd.Source }
}
if (-not $qemu) { $qemu = "C:\Program Files\qemu\qemu-system-x86_64.exe" }
if (-not (Test-Path $qemu)) { Write-Host "Brak qemu-system-x86_64."; exit 2 }

$grubLine = (Get-Content (Join-Path $Repo "boot\linux\grub.cfg") | Where-Object { $_ -match '^\s*linux\s+/boot/vmlinuz' }) -replace '^\s*linux\s+/boot/vmlinuz\s*', ''
$base = (($grubLine -split '\s+') | Where-Object { $_ -and $_ -notmatch '^KARMAZYN_(IP|GW|DISK|LUA_BUDGET)=' }) -join ' '
$weak = "CYNOBER_TOFU=accept KARMAZYN_FS_MIRROR=1 KARMAZYN_LUA_BUDGET=0"

function Get-FreePort {
    $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $l.Start(); $p = $l.LocalEndpoint.Port; $l.Stop(); return $p
}

# Jeden rozruch: linia jądra $append, polecenia $cmds po kolejnych k$. Zwraca tekst serialu.
function Invoke-Boot([string]$append, [string[]]$cmds) {
    $serPort = Get-FreePort
    $qargs = @(
        "-machine", "pc,accel=tcg", "-m", "256",
        "-kernel", $kernel, "-initrd", $initrd, "-append", "`"$append`"",
        "-no-reboot", "-display", "none", "-vga", "none", "-net", "none",
        "-chardev", "socket,id=ser,host=127.0.0.1,port=${serPort},server=on,wait=off",
        "-serial", "chardev:ser"
    )
    $proc = Start-Process -FilePath $qemu -ArgumentList $qargs -PassThru -NoNewWindow
    $text = ""
    $client = $null
    try {
        for ($i = 0; $i -lt 40 -and -not $client; $i++) {
            try { $client = [Net.Sockets.TcpClient]::new("127.0.0.1", $serPort) } catch { Start-Sleep -Milliseconds 200 }
        }
        if (-not $client) { return "QEMU nie otworzył serialu." }
        $stream = $client.GetStream()
        $buf = New-Object byte[] 8192
        $chars = New-Object char[] 8192
        $dec = [Text.Encoding]::UTF8.GetDecoder()
        $end = (Get-Date).AddSeconds(90)
        $i = 0; $seen = 0; $done = $null
        while ((Get-Date) -lt $end) {
            if ($stream.DataAvailable) {
                $n = $stream.Read($buf, 0, $buf.Length)
                $c = $dec.GetChars($buf, 0, $n, $chars, 0)
                $text += [string]::new($chars, 0, $c)
            } else { Start-Sleep -Milliseconds 100 }
            $prompts = ([regex]::Matches($text, 'k\$ ')).Count
            if ($prompts -gt $seen) {
                $seen = $prompts
                if ($i -lt $cmds.Count) {
                    $p = [Text.Encoding]::UTF8.GetBytes($cmds[$i] + "`n")
                    $stream.Write($p, 0, $p.Length); $i++
                } elseif (-not $done) { $done = (Get-Date).AddSeconds(1) }
            }
            if ($done -and (Get-Date) -gt $done) { break }
        }
    } finally {
        if ($client) { $client.Close() }
        if ($proc -and -not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
    }
    $k = $text.IndexOf("Run /init")
    if ($k -ge 0) { $text.Substring($k) } else { $text }
}

[Console]::OutputEncoding = [Text.Encoding]::UTF8
$listed = 'CYNOBER_TOFU, KARMAZYN_FS_MIRROR, KARMAZYN_LUA_BUDGET'

$normal = Invoke-Boot "$base $weak" @("ochrona", "lua return 6*7")
Write-Host "=== zwykły ==="; Write-Host $normal
$strict = Invoke-Boot "$base $weak KARMAZYN_SECURITY=strict" @("ochrona", "lua while true do end", "lua return 7*8")
Write-Host "=== ścisły ==="; Write-Host $strict
$unknown = Invoke-Boot "$base $weak KARMAZYN_SECURITY=xyz" @("ochrona")
Write-Host "=== nieznany ==="; Write-Host $unknown

$checks = [ordered]@{
    'zwykły: [WARN] ochrona'      = $normal -match ('WARN[^\r\n]*' + [regex]::Escape("ochrona — osłabiona przez środowisko (linia jądra): $listed"))
    'zwykły: ochrona działa'      = $normal -match 'ochrona: tryb zwykły' -and $normal -match 'działa: KARMAZYN_LUA_BUDGET — gość Lua bez limitu instrukcji'
    'zwykły: shell'               = $normal -match '(?m)^42\s*$'
    'ścisły: [ OK ] ochrona'      = $strict -match ('OK[^\r\n]*' + [regex]::Escape("ochrona — tryb ścisły, odrzucone: $listed"))
    'ścisły: brak [WARN] ochrona' = $strict -notmatch 'WARN[^\r\n]*ochrona'
    'ścisły: ochrona odrzuca'     = $strict -match 'ochrona: tryb ścisły' -and $strict -match 'odrzucone: CYNOBER_TOFU — nieznany serwer przyjęty bez pytania'
    'ścisły: limit Lua wrócił'    = $strict -match 'przekroczono limit instrukcji \(\d+\)'
    'ścisły: shell dalej'         = $strict -match '(?m)^56\s*$'
    'nieznany = ścisły'           = $unknown -match ('OK[^\r\n]*' + [regex]::Escape("ochrona — tryb ścisły, odrzucone: $listed"))
}
$checks.GetEnumerator() | Where-Object { -not $_.Value } | ForEach-Object { Write-Host "BRAK: $($_.Key)" }
if (-not ($checks.Values -contains $false)) { Write-Host "LINUX SECURITY PASS"; exit 0 }
Write-Host "LINUX SECURITY FAIL"
exit 1
