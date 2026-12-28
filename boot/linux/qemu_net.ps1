# Sieć + Cynober: płyta łączy się z Karmin_DB (DBase cynober_server.py na hoście).
# QEMU: sieć użytkownika z virtio-net; host widziany z płyty jako 10.0.2.2.
# Shell podnosi eth0 z KARMAZYN_IP/KARMAZYN_GW (grub.cfg), potem przez serial:
#   db connect 10.0.2.2 <port> (TOFU: odpowiedź „t”) · db ZDROWIE · db info · db kim
#   · db znane · db close · db connect (już przypięty) · db LISTA ŚWIATÓW
#   · db zapomnij 10.0.2.2:<port> (potwierdzenie „t”) · db znane
#   · net · net down · net status · db connect (bez sieci: błąd) · net up
#   · net status · db connect (znowu TOFU, bo zapomniany)
#   · net dns (KARMAZYN_DNS z grub.cfg) · net dns serwer 10.0.2.2:<port> (atrapa
#   dns_atrapa.py na hoście) · net dns karmin.test · alias.karmin.test (CNAME)
#   · karmin.test (z pamięci) · nie.ma.test (NXDOMAIN) · db connect karmin.test
#   (TOFU pod nazwą) · net dns (wpisy pamięci) · net dns serwer -
#   · radio dodaj rmf … · radio udostepnij rmf (do Karmin_DB, świat karmin_radio)
#   · radio usun rmf · radio domyslne (lista z Karmin_DB) · radio dodaj rmf w1 · radio
# Cynober-Secure-1.3: serwer podpisuje się kluczem węzła, płyta go przypina.
# PSK i profil HSS nie są na linii jądra (plik: /data/cynober/client.json).
# Ta bramka nie podkłada dysku, więc tunel zostaje ECDH.
# -Dhcp: jądro i initramfs z out/ (bez GRUB-a), linia jądra z grub.cfg bez
#   KARMAZYN_IP/GW/DISK/DNS, z KARMAZYN_NET=dhcp — adres daje DHCP QEMU (slirp).
#   Kolejka: net · net dhcp pokaż · db connect · db close · net down · net up
#   (znowu DHCP) · net dhcp · net status · db connect (już przypięty)
#   · net dns (serwer z dzierżawy) · czekanie · servitor · dziennik · net dhcp pokaż. KARMAZYN_DHCP_T1=6:
#   po 6 s PID 1 budzi servitor dhcp, który odnawia dzierżawę (RENEWING).
# Element kolejki `@wait N` czeka N s bez wysyłania.
# Exit 0 = pass, 1 = fail, 2 = brak qemu, ISO, Pythona albo DBase.
param([switch]$Dhcp)
$ErrorActionPreference = "Stop"
$Repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$iso = Join-Path $Repo "out\KarmazynOS.iso"
$dbase = if ($env:KARMAZYN_DBASE) { $env:KARMAZYN_DBASE } else { "C:\Users\drwis\DBase" }
if (-not (Test-Path $iso)) { Write-Host "Brak $iso"; exit 2 }
if (-not (Test-Path (Join-Path $dbase "cynober_server.py"))) { Write-Host "Brak DBase: $dbase"; exit 2 }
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
$dnsPort = Get-FreePort

# serwer DBase na hoście, własny katalog danych (inny node_id niż płyta)
$srvHome = Join-Path $env:TEMP ("karmazyn_net_srv_" + $PID)
$psi = [Diagnostics.ProcessStartInfo]::new("python", "cynober_server.py 127.0.0.1 $dbPort")
$psi.WorkingDirectory = $dbase
$psi.UseShellExecute = $false
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
foreach ($k in @("KARM_HSS_PROFILE", "KARM_PSK", "KARM_QKD_SEED", "CYNOBER_MIN_CRYPTO")) { $psi.Environment.Remove($k) | Out-Null }
$psi.Environment["CYNOBER_DATA_HOME"] = $srvHome
$psi.Environment["PYTHONIOENCODING"] = "utf-8"
$srv = [Diagnostics.Process]::Start($psi)
$srvOut = $srv.StandardOutput.ReadToEndAsync()

# atrapa DNS (UDP 127.0.0.1:$dnsPort = 10.0.2.2:$dnsPort z płyty)
$dnsSrv = Start-Process -FilePath "python" -ArgumentList "`"$(Join-Path $PSScriptRoot 'dns_atrapa.py')`" $dnsPort" -PassThru -NoNewWindow -RedirectStandardOutput (Join-Path $env:TEMP "karmazyn_dns_$PID.txt")

$boot = @("-boot", "d", "-cdrom", $iso)
if ($Dhcp) {
    $kernel = Join-Path $Repo "out\linux-iso-root\boot\vmlinuz"
    $initrd = Join-Path $Repo "out\linux-iso-root\boot\initramfs.cpio"
    if (-not (Test-Path $kernel) -or -not (Test-Path $initrd)) { Write-Host "Brak $kernel / $initrd"; exit 2 }
    $grubLine = (Get-Content (Join-Path $Repo "boot\linux\grub.cfg") | Where-Object { $_ -match '^\s*linux\s+/boot/vmlinuz' }) -replace '^\s*linux\s+/boot/vmlinuz\s*', ''
    $append = (($grubLine -split '\s+') | Where-Object { $_ -and $_ -notmatch '^KARMAZYN_(IP|GW|DISK|DNS)=' }) -join ' '
    $append += " KARMAZYN_NET=dhcp KARMAZYN_DHCP_T1=6"
    $boot = @("-kernel", $kernel, "-initrd", $initrd, "-append", "`"$append`"")
}
$args = @(
    "-machine", "pc,accel=tcg", "-m", "256") + $boot + @(
    "-no-reboot", "-display", "none", "-vga", "none",
    "-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0",
    "-chardev", "socket,id=ser,host=127.0.0.1,port=${serPort},server=on,wait=off",
    "-serial", "chardev:ser"
)
$proc = Start-Process -FilePath $qemu -ArgumentList $args -PassThru -NoNewWindow
$cmds = if ($Dhcp) { @("net", "net dhcp pokaż", "db connect 10.0.2.2 $dbPort", "db close",
    "net down", "net up", "net dhcp", "net status", "db connect 10.0.2.2 $dbPort",
    "net dns", "@wait 16", "servitor", "dziennik 60", "net dhcp pokaż") } else { @("db connect 10.0.2.2 $dbPort", "db ZDROWIE", "db info", "db kim", "db znane",
    "db close", "db connect 10.0.2.2 $dbPort", "db LISTA ŚWIATÓW",
    "db zapomnij 10.0.2.2:$dbPort", "db znane",
    "net", "net down", "net status", "db connect 10.0.2.2 $dbPort",
    "net up", "net status", "db connect 10.0.2.2 $dbPort", "db close",
    "net dns", "net dns serwer 10.0.2.2:$dnsPort", "net dns karmin.test", "net dns alias.karmin.test",
    "net dns karmin.test", "net dns nie.ma.test", "db connect karmin.test $dbPort", "net dns",
    "net dns serwer -", "net dns",
    "radio dodaj rmf http://195.150.20.242:8000/rmf_fm", "radio udostepnij rmf", "radio usun rmf", "radio",
    "radio domyslne", "radio dodaj rmf w1", "radio") }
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
    $end = (Get-Date).AddSeconds(180)
    $i = 0; $seen = 0; $done = $null; $answered = 0; $ready = $false; $waitUntil = $null
    while ((Get-Date) -lt $end) {
        if ($stream.DataAvailable) {
            $n = $stream.Read($buf, 0, $buf.Length)
            $c = $dec.GetChars($buf, 0, $n, $chars, 0)
            $text += [string]::new($chars, 0, $c)
        } else { Start-Sleep -Milliseconds 100 }
        # pytania TOFU / zapomnij — odpowiedź „t”
        $questions = ([regex]::Matches($text, '\[t/N\]: ')).Count
        if ($questions -gt $answered) {
            $answered = $questions
            $p = [Text.Encoding]::UTF8.GetBytes("t`n")
            $stream.Write($p, 0, $p.Length)
        }
        $prompts = ([regex]::Matches($text, 'k\$ ')).Count
        if ($prompts -gt $seen) { $seen = $prompts; $ready = $true }
        if ($ready -and $i -lt $cmds.Count -and $cmds[$i] -match '^@wait (\d+)$') {
            if (-not $waitUntil) { $waitUntil = (Get-Date).AddSeconds([int]$Matches[1]) }
            if ((Get-Date) -ge $waitUntil) { $i++; $waitUntil = $null }
        } elseif ($ready -and $i -lt $cmds.Count) {
            $p = [Text.Encoding]::UTF8.GetBytes($cmds[$i] + "`n")
            $stream.Write($p, 0, $p.Length); $i++; $ready = $false
        } elseif ($ready -and -not $done) { $done = (Get-Date).AddSeconds(1) }
        if ($done -and (Get-Date) -gt $done) { break }
    }
} finally {
    if ($client) { $client.Close() }
    if ($proc -and -not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
    if (-not $srv.HasExited) { $srv.Kill() }
    if ($dnsSrv -and -not $dnsSrv.HasExited) { Stop-Process -Id $dnsSrv.Id -Force -ErrorAction SilentlyContinue }
}
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$k = $text.IndexOf("Run /init")
Write-Host $(if ($k -ge 0) { $text.Substring($k) } else { $text })
$kcmd = [regex]::Match($text, 'Kernel command line: ([^\r\n]+)').Groups[1].Value
$checks = if ($Dhcp) { [ordered]@{
    'net eth0 z DHCP'   = $text -match 'net — eth0 10\.0\.2\.15/24 gw 10\.0\.2\.2 \(dhcp 10\.0\.2\.2, dzierżawa \d+ s\)'
    'net status'        = $text -match 'net eth0 stan=włączony łącze=tak adres=10\.0\.2\.15/24 gw=10\.0\.2\.2 mac=52:54:00:12:34:56'
    'dzierżawa w świecie' = $text -match 'iface=eth0\s+adres=10\.0\.2\.15/24\s+brama=10\.0\.2\.2\s+dns=10\.0\.2\.3'
    'tunel (tofu)'      = $text -match "db: 10\.0\.2\.2:$dbPort ecdh hsl=true [0-9a-f]{32} k1:[0-9a-f-]{24} \(tofu\)"
    'net down'          = $text -match 'net down: eth0 wyłączony'
    'net up = DHCP'     = $text -match 'net up: eth0 10\.0\.2\.15/24 gw 10\.0\.2\.2 \(dhcp 10\.0\.2\.2'
    'net dhcp'          = $text -match 'net dhcp: eth0 10\.0\.2\.15/24 gw 10\.0\.2\.2 \(dhcp 10\.0\.2\.2'
    'db po DHCP'        = $text -match "db: 10\.0\.2\.2:$dbPort ecdh hsl=true [0-9a-f]{32} k1:[0-9a-f-]{24} \(znany\)"
    'bez KARMAZYN_IP'   = [bool]($kcmd -and $kcmd -notmatch 'KARMAZYN_IP' -and $kcmd -match 'KARMAZYN_NET=dhcp')
    'servitor w zasięgu' = $text -match 'odnowienie po 6 s' -and $text -match '(?m)^\s+\S+\s+[\d.]+\s+dhcp\s*$'
    'odnowiona RENEWING' = $text -match 'servitor:dhcp odnowiona \(RENEWING\) eth0 10\.0\.2\.15/24 gw 10\.0\.2\.2'
    'bez błędu odnowienia' = $text -notmatch 'servitor:dhcp (odnowienie nieudane|błąd)'
    'zapis odnowienia'  = $text -match 'odnowienie=6\s+od=\d+'
    'dns z dzierżawy'   = $text -match 'net dns: 10\.0\.2\.3:53 \(dzierżawa DHCP\)'
} } else { [ordered]@{
    'net eth0'          = $text -match 'net — eth0 10\.0\.2\.15/24 gw 10\.0\.2\.2'
    'pytanie TOFU'      = $text -match '\[Φ-ID\] Nieznany serwer 10\.0\.2\.2'
    'tunel (tofu)'      = $text -match "db: 10\.0\.2\.2:$dbPort ecdh hsl=true [0-9a-f]{32} k1:[0-9a-f-]{24} \(tofu\)"
    'ZDROWIE'           = $text -match '"action":"HEALTH"' -and $text -match '"protocol":"Cynober-Secure-1\.3"'
    'db info'           = $text -match 'db Cynober-Secure-1\.3 ecdh hsl=true .* k1:[0-9a-f-]{24} \(tofu\)'
    'db kim'            = $text -match 'db kim: ten węzeł k1:[0-9a-f-]{24} node_id [0-9a-f]{32}'
    'db znane'          = $text -match "db znane: k1:[0-9a-f-]{24} node_id [0-9a-f]{32} tofu od .*\[10\.0\.2\.2:$dbPort\]"
    'drugie połączenie' = $text -match "db: 10\.0\.2\.2:$dbPort ecdh hsl=true [0-9a-f]{32} k1:[0-9a-f-]{24} \(znany\)"
    'LISTA ŚWIATÓW'     = $text -match '"action":"LIST_WORLDS"'
    'db zapomnij'       = $text -match 'db zapomnij: [0-9a-f]{32} zapomniany' -and $text -match 'db znane: brak przypiętych węzłów'
    'net status'        = $text -match 'net eth0 stan=włączony łącze=tak adres=10\.0\.2\.15/24 gw=10\.0\.2\.2 mac=52:54:00:12:34:56 mtu=1500' -and $text -match 'net lo stan=włączony łącze=tak adres=127\.0\.0\.1/8'
    'net down'          = $text -match 'net down: eth0 wyłączony' -and $text -match 'net eth0 stan=wyłączony łącze=nie adres=10\.0\.2\.15/24 mac='
    'db bez sieci'      = $text -match "db: 10\.0\.2\.2:${dbPort}: "
    'net up'            = $text -match 'net up: eth0 10\.0\.2\.15/24 gw 10\.0\.2\.2'
    'db po net up'      = ([regex]::Matches($text, "db: 10\.0\.2\.2:$dbPort ecdh hsl=true [0-9a-f]{32} k1:[0-9a-f-]{24} \(tofu\)")).Count -ge 2
    'linia jądra'       = [bool]$kcmd
    'sekret poza linią' = [bool]($kcmd -and $kcmd -notmatch 'KARM_PSK' -and $kcmd -notmatch 'KARM_HSS_PROFILE')
    'dns z linii jądra' = $text -match 'net dns: 10\.0\.2\.3:53 \(KARMAZYN_DNS\)'
    'dns serwer w świecie' = $text -match "net dns serwer: 10\.0\.2\.2:$dnsPort"
    'dns A'             = $text -match "net dns: karmin\.test → 10\.0\.2\.2 \(ttl 60 s, z 10\.0\.2\.2:$dnsPort\)"
    'dns CNAME'         = $text -match "net dns: alias\.karmin\.test → 10\.0\.2\.2 \(ttl 60 s, z 10\.0\.2\.2:$dnsPort\)"
    'dns z pamięci'     = $text -match 'net dns: karmin\.test → 10\.0\.2\.2 \(ttl \d+ s, z pamięci\)'
    'dns NXDOMAIN'      = $text -match 'net dns: nie\.ma\.test: nie ma takiej nazwy'
    'db po nazwie'      = $text -match "db: karmin\.test:$dbPort ecdh hsl=true [0-9a-f]{32} k1:[0-9a-f-]{24} \((tofu|znany)\)"
    'pamięć dns w T'    = $text -match '(?m)^\s+karmin\.test → 10\.0\.2\.2 \(\d+ s, (HOT|WARM|COLD)\)'
    'radio udostepnij'  = $text -match 'radio: rmf → Karmin_DB karmin_radio/radio_rmf'
    'radio usun'        = $text -match 'radio: usunięto rmf' -and $text -match 'radio: brak stacji'
    'radio domyslne'    = $text -match 'w1\. rmf  http://195\.150\.20\.242:8000/rmf_fm' -and $text -match 'radio: 1 stacji domyślnych z Karmin_DB karmin_radio'
    'stacja z Karmin_DB' = $text -match '(?m)^\s+1\. rmf  http://195\.150\.20\.242:8000/rmf_fm'
    'dns serwer -'      = $text -match 'net dns serwer: usunięty; teraz 10\.0\.2\.3:53 \(KARMAZYN_DNS\)'
} }
$checks.GetEnumerator() | Where-Object { -not $_.Value } | ForEach-Object { Write-Host "BRAK: $($_.Key)" }
Remove-Item $srvHome -Recurse -Force -ErrorAction SilentlyContinue
$tag = if ($Dhcp) { "LINUX NET DHCP" } else { "LINUX NET" }
if (-not ($checks.Values -contains $false)) { Write-Host "$tag PASS"; exit 0 }
Write-Host "serwer DBase:"; Write-Host (($srvOut.Result -split "`n") | Select-Object -Last 8)
Write-Host "$tag FAIL"
exit 1
