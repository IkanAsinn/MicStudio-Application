# Bangun paket pemasang MicStudio (D52): exe dan DLL rilis, lalu Inno Setup.
# Hasil: target\installer\MicStudioSetup-<versi>.exe
# Butuh: Rust, CMake + Visual Studio (sama dengan job CI windows), Inno Setup 6.
# Tidak memasang apa pun dan tidak menyentuh audio atau registry.
param(
    # Lokasi ISCC.exe; bawaan dicari di tempat pemasangan Inno Setup 6 yang umum.
    [string]$Iscc = ''
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

function Step([string]$s) { Write-Host "== $s" }
function Check([string]$what) { if ($LASTEXITCODE -ne 0) { throw "$what gagal (exit $LASTEXITCODE)" } }

if (-not $Iscc) {
    $Iscc = @(
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $Iscc -or -not (Test-Path $Iscc)) { throw 'ISCC.exe (Inno Setup 6) tidak ditemukan; isi -Iscc' }

# Versi dari [workspace.package] di Cargo.toml.
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw 'versi workspace tidak ditemukan di Cargo.toml' }

Step "cargo build --release (MicStudio.exe, MicStudioUi.exe) versi $version"
cargo build --release -p micstudio-app -p micstudio-ui; Check 'cargo build'

Step 'DLL APO (CMake, Release)'
cmake -S windows/apo/shim -B build/shim -A x64; Check 'cmake configure'
cmake --build build/shim --config Release --target MicStudioApo; Check 'cmake build'

Step 'Menyiapkan berkas'
$stage = Join-Path $repo 'target\installer-stage'
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item target\release\MicStudio.exe, target\release\MicStudioUi.exe, build\shim\Release\MicStudioApo.dll $stage
Get-ChildItem $stage | ForEach-Object { '{0,-20} {1,10:N0} byte' -f $_.Name, $_.Length }

Step 'Inno Setup'
& $Iscc /Q "/DAppVersion=$version" "/DStageDir=$stage" windows\installer\MicStudio.iss; Check 'ISCC'
$out = Join-Path $repo "target\installer\MicStudioSetup-$version.exe"
Get-Item $out | ForEach-Object { '{0} ({1:N1} MB)' -f $_.FullName, ($_.Length / 1MB) }
(Get-FileHash $out -Algorithm SHA256).Hash
