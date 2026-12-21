# Faza 1 mapy Documents/linux_hss_roadmap.md
# Statyczny shell + jądro virt + GRUB. Wynik: out/KarmazynOS.iso
# Nie jest płytą kentry i nie jest obrazem do promptu karmazyn>.
$ErrorActionPreference = "Stop"
$Repo = Split-Path -Parent $PSScriptRoot
$shellDir = Join-Path $Repo "native\karmazyn_shell"
$target = "x86_64-unknown-linux-musl"
$elf = Join-Path $shellDir "target\$target\release\karmazyn_shell"

$cache = Join-Path $env:LOCALAPPDATA "KarmazynOs"
New-Item -ItemType Directory -Force -Path $cache | Out-Null

# Skrypty build.rs hosta: MSVC bez link.exe w PATH (zwykły PowerShell) → toolchain GNU.
if (-not $env:RUSTUP_TOOLCHAIN -and -not (Get-Command link.exe -ErrorAction SilentlyContinue)) {
    $gnu = "stable-x86_64-pc-windows-gnu"
    if ((rustup toolchain list) -match [regex]::Escape($gnu)) {
        Write-Host "Brak link.exe, host = $gnu"
        $env:RUSTUP_TOOLCHAIN = $gnu
    }
}
rustup target add $target
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$lld = Join-Path $env:USERPROFILE ".rustup\toolchains\stable-x86_64-pc-windows-msvc\lib\rustlib\x86_64-pc-windows-msvc\bin\rust-lld.exe"
if (-not (Test-Path $lld)) {
    Write-Host "Brak rust-lld: $lld"
    exit 2
}
$env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = $lld

# mlua (vendored) kompiluje Lua z C. Potrzebny cc dla x86_64-linux-musl: zig cc.
$zig = $env:ZIG
if (-not $zig) {
    $zigVer = "0.17.0"
    $zigSha = "b5663f69581dcf391293fbf16c06cb80d81d806545ce618b4d0bab7f0eb8c428"
    $zigDir = Join-Path $cache "zig-x86_64-windows-$zigVer"
    $zig = Join-Path $zigDir "zig.exe"
    if (-not (Test-Path $zig)) {
        $zip = "$zigDir.zip"
        $u = "https://ziglang.org/download/$zigVer/zig-x86_64-windows-$zigVer.zip"
        Write-Host "GET $u"
        & curl.exe -fL --retry 2 -o $zip $u
        if ($LASTEXITCODE -ne 0) { Write-Host "Nie pobrano zig."; exit 2 }
        if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $zigSha) {
            Remove-Item $zip -Force
            Write-Host "Zła suma SHA-256 zig."
            exit 2
        }
        Expand-Archive $zip -DestinationPath $cache -Force
        Remove-Item $zip -Force
    }
}
if (-not (Test-Path $zig)) {
    Write-Host "Brak zig: $zig (ustaw ZIG)"
    exit 2
}
$wrap = Join-Path $cache "musl-cc"
New-Item -ItemType Directory -Force -Path $wrap | Out-Null
$cc = Join-Path $wrap "x86_64-linux-musl-cc.cmd"
$ar = Join-Path $wrap "x86_64-linux-musl-ar.cmd"
Set-Content -Encoding ascii $cc ("@`"$zig`" cc -target x86_64-linux-musl -O2 -fPIC " +
    "-ffunction-sections -fdata-sections -fno-sanitize=undefined %*")
Set-Content -Encoding ascii $ar "@`"$zig`" ar %*"
# cc-rs dopisuje --target=x86_64-unknown-linux-musl (triple Rusta), którego zig nie zna.
# Bez domyślnych flag; potrzebne (-O2, -fPIC, sekcje) są w wrapperze.
$env:CRATE_CC_NO_DEFAULTS = "1"
$env:CC_x86_64_unknown_linux_musl = $cc
$env:AR_x86_64_unknown_linux_musl = $ar

cargo build --release --target $target --manifest-path (Join-Path $shellDir "Cargo.toml")
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if (-not (Test-Path $elf)) {
    Write-Host "Brak ELF: $elf"
    exit 1
}

# Wejścia budowy przypięte SHA-256 (podpis Alpine i datahash sprawdzone 2026-12-11
# kluczami z minirootfs, którego sumę publikuje Alpine). Zła suma = stop, plik do
# usunięcia ręcznie. Alpine usuwa stare wydania z v3.24: nazwy w cache mają wersję
# (%LOCALAPPDATA%\KarmazynOs), a podbicie = nowe pobranie, podpis, nowa suma.
function Assert-Sha256([string]$path, [string]$sha, [string]$name) {
    $h = (Get-FileHash $path -Algorithm SHA256).Hash
    if ($h -ne $sha) {
        Write-Host "Zła suma SHA-256 $name ($path): $h, oczekiwano $sha"
        exit 2
    }
}

# Jądro i moduły z jednego apk: moduł ładuje się tylko na swoim vermagic.
$kApk = Join-Path $cache "linux-virt-6.18.67-r0.apk"
if (-not (Test-Path $kApk) -or (Get-Item $kApk).Length -lt 1000000) {
    $u = "https://dl-cdn.alpinelinux.org/alpine/v3.24/main/x86_64/linux-virt-6.18.67-r0.apk"
    Write-Host "GET $u"
    & curl.exe -fL --retry 2 -o $kApk $u
    if ($LASTEXITCODE -ne 0) { Write-Host "Nie pobrano linux-virt."; exit 2 }
}
Assert-Sha256 $kApk "4B03CEC8FCFACEAB1F1FCAE958E0D3B2502318554D2C44B990B012A834C9284F" "linux-virt-6.18.67-r0"
$vmlinuz = Join-Path $cache "vmlinuz-virt-6.18.67"
$mods = Join-Path $Repo "out\linux-modules"
# virtio_blk (dysk), ext4 z zależnościami (świat KAFD jako plik) i virtio_net
# z zależnościami (połączenie Cynober z Karmin_DB), dźwięk: snd, snd-timer,
# snd-pcm i virtio_snd (wyjście ministra dźwięku, polecenie dzwiek)
python (Join-Path $Repo "scripts\extract_virt_kernel.py") $kApk $vmlinuz $mods virtio_blk crc16 mbcache jbd2 ext4 failover net_failover virtio_net snd snd-timer snd-pcm virtio_snd
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# Font konsoli VGA z polskimi literami: Lat2-Terminus16 z kbd-misc (GPL-2.0+).
# PID 1 wczytuje go na /dev/tty1; bez niego jądro pokazuje „e” zamiast „ę”.
$fApk = Join-Path $cache "kbd-misc-2.8.0-r0.apk"
$fSha = "90d3a5a897b803ae907458083b767e2afc37b06c2a504f2e81fcff2eab8693b4"
if (-not (Test-Path $fApk)) {
    $u = "https://dl-cdn.alpinelinux.org/alpine/v3.24/main/x86_64/kbd-misc-2.8.0-r0.apk"
    Write-Host "GET $u"
    & curl.exe -fL --retry 2 -o $fApk $u
    if ($LASTEXITCODE -ne 0) { Write-Host "Nie pobrano kbd-misc."; exit 2 }
}
if ((Get-FileHash $fApk -Algorithm SHA256).Hash -ne $fSha) {
    Remove-Item $fApk -Force
    Write-Host "Zła suma SHA-256 kbd-misc."
    exit 2
}
$font = Join-Path $Repo "out\linux-font"
python (Join-Path $Repo "scripts\extract_console_font.py") $fApk $font
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$out = Join-Path $Repo "out"
New-Item -ItemType Directory -Force -Path $out | Out-Null
# Narzędzia na płytę: tylko pliki .lua śledzone w git. Katalog lua_bin bywa
# miejscem na lokalne, ignorowane pliki (np. notatki z tokenami) — pakowanie
# go wprost wnosiło je do obrazu.
$luaStage = Join-Path $out "linux-lua-bin"
if (Test-Path $luaStage) { Remove-Item $luaStage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $luaStage | Out-Null
$tracked = @(git -C $Repo ls-files -- "lua_bin/*.lua")
if ($LASTEXITCODE -ne 0 -or $tracked.Count -eq 0) {
    Write-Host "Brak listy narzędzi z git (git ls-files lua_bin/*.lua)."
    exit 2
}
foreach ($f in $tracked) { Copy-Item (Join-Path $Repo $f) $luaStage }
$initrd = Join-Path $out "initramfs.cpio"
python (Join-Path $Repo "scripts\pack_initramfs.py") $elf $initrd --dir "lua_bin=$luaStage" --dir "lib/modules=$mods" --dir "font=$font"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
# bramka: lua_bin = dokładnie lista z git, żadnego wzorca sekretu w obrazie
python (Join-Path $Repo "scripts\check_initramfs.py") $initrd --lua-bin $luaStage
if ($LASTEXITCODE -ne 0) {
    Remove-Item $initrd -Force
    Write-Host "Initramfs odrzucony (check_initramfs)."
    exit 1
}

$grub = $env:GRUB_DIR
if (-not $grub) { $grub = Join-Path $cache "grub-2.12-for-windows" }
$mkimage = Join-Path $grub "grub-mkimage.exe"
if (-not (Test-Path $mkimage)) {
    Write-Host "Brak grub-mkimage (GRUB 2.12). Ustaw GRUB_DIR."
    exit 2
}
$xorriso = $env:XORRISO
if (-not $xorriso) { $xorriso = "C:\msys64\usr\bin\xorriso.exe" }
if (-not (Test-Path $xorriso)) {
    Write-Host "Brak xorriso."
    exit 2
}

$stage = Join-Path $out "linux-iso-root"
$iso = Join-Path $out "KarmazynOS.iso"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $stage "boot\grub") | Out-Null
Copy-Item (Join-Path $Repo "boot\linux\grub.cfg") (Join-Path $stage "boot\grub\grub.cfg")
Copy-Item $vmlinuz (Join-Path $stage "boot\vmlinuz")
Copy-Item $initrd (Join-Path $stage "boot\initramfs.cpio")
Copy-Item (Join-Path $grub "i386-pc") (Join-Path $stage "boot\grub\i386-pc") -Recurse
$elt = Join-Path $stage "boot\grub\i386-pc\eltorito.img"
& $mkimage -O i386-pc-eltorito -o $elt -p "/boot/grub" -d (Join-Path $grub "i386-pc") `
    biosdisk boot iso9660 normal configfile linux serial
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

function To-MsysPath([string]$path) {
    $full = [IO.Path]::GetFullPath($path)
    if ($full -match "^([A-Za-z]):\\(.*)$") {
        return "/" + $Matches[1].ToLower() + "/" + ($Matches[2] -replace "\\", "/")
    }
    return ($full -replace "\\", "/")
}
if (Test-Path $iso) { Remove-Item $iso -Force }
$env:Path = "C:\msys64\usr\bin;" + $env:Path
$env:MSYS2_ARG_CONV_EXCL = "*"
& $xorriso -as mkisofs -iso-level 3 -R -J -volid "KARMAZYN_LINUX" `
    -o (To-MsysPath $iso) `
    -c boot/grub/boot.cat `
    -b boot/grub/i386-pc/eltorito.img `
    -no-emul-boot -boot-load-size 4 -boot-info-table `
    --grub2-boot-info `
    (To-MsysPath $stage)
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$old = Join-Path $out "karmazyn-linux.iso"
if (Test-Path $old) { Remove-Item $old -Force }
Write-Host "OK iso=$iso size=$((Get-Item $iso).Length) elf=$((Get-Item $elf).Length)"
