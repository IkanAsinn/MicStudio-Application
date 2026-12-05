# Bangun paket pemasang MicStudio (D52): exe dan DLL rilis, lalu Inno Setup.
# Hasil: target\installer\MicStudioSetup-<versi>.exe
# Butuh: Rust, CMake + Visual Studio (sama dengan job CI windows), Inno Setup 6.
# Tidak memasang apa pun dan tidak menyentuh audio atau registry.
#
# Tanda tangan kode (D53), opsional: -CertThumbprint <SHA1> memilih sertifikat
# penandatangan kode di Cert:\CurrentUser\My atau Cert:\LocalMachine\My (kunci
# privat tetap di penyimpanan sertifikat; tidak ada kata sandi di skrip).
# MicStudio.exe, MicStudioUi.exe, MicStudioApo.dll, setup, dan pelepas
# ditandatangani SHA-256 dan diberi cap waktu (-TimestampUrl; '' = tanpa cap
# waktu, hanya untuk uji). Tanpa -CertThumbprint paket tidak ditandatangani.
param(
    # Lokasi ISCC.exe; bawaan dicari di tempat pemasangan Inno Setup 6 yang umum.
    [string]$Iscc = '',
    [string]$CertThumbprint = '',
    [string]$TimestampUrl = 'http://timestamp.digicert.com'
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

Step "cargo build --release (MicStudio.exe, MicStudioUi.exe, micstudio_apo.lib) versi $version"
# micstudio_apo.lib (staticlib) ikut dibangun: tanpa ini CMake menautkan
# pustaka lama dan DLL di paket tidak memuat perubahan kode APO terbaru.
cargo build --release -p micstudio-app -p micstudio-ui -p micstudio-apo; Check 'cargo build'

Step 'DLL APO (CMake, Release)'
cmake -S windows/apo/shim -B build/shim -A x64; Check 'cmake configure'
cmake --build build/shim --config Release --target MicStudioApo; Check 'cmake build'

Step 'Menyiapkan berkas'
$stage = Join-Path $repo 'target\installer-stage'
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item target\release\MicStudio.exe, target\release\MicStudioUi.exe, build\shim\Release\MicStudioApo.dll $stage
# Bobot profil Kualitas (D58): dibuat sekali dengan tools/dfn-export (tidak di-commit).
$model = 'target\dfn\dfn3_ll.msdfn'
if (-not (Test-Path $model)) { throw "$model tidak ada; buat dengan tools/dfn-export (lihat DECISIONS.md D57)" }
$want = (Select-String -Path windows\apo\src\model.rs -Pattern 'MODEL_SHA256: &str =\s*"([0-9a-f]{64})"').Matches[0].Groups[1].Value
$got = (Get-FileHash -Algorithm SHA256 $model).Hash.ToLowerInvariant()
if ($got -ne $want) { throw "$model SHA-256 $got tidak cocok dengan MODEL_SHA256 $want" }
Copy-Item $model (Join-Path $stage 'MicStudioDfn.msdfn')
# Lisensi pihak ketiga (dibuat scripts\gen-notices.ps1 dan di-commit).
if (-not (Test-Path THIRD-PARTY-NOTICES.txt)) { throw 'THIRD-PARTY-NOTICES.txt tidak ada; jalankan scripts\gen-notices.ps1' }
Copy-Item THIRD-PARTY-NOTICES.txt $stage
Get-ChildItem $stage | ForEach-Object { '{0,-20} {1,10:N0} byte' -f $_.Name, $_.Length }

$isccSign = @()
if ($CertThumbprint) {
    $thumb = ($CertThumbprint -replace '\s', '').ToUpperInvariant()
    if ($thumb -notmatch '^[0-9A-F]{40}$') { throw '-CertThumbprint harus 40 digit heksadesimal (SHA1)' }
    $cert = @(Get-ChildItem Cert:\CurrentUser\My, Cert:\LocalMachine\My -CodeSigningCert | Where-Object Thumbprint -eq $thumb) | Select-Object -First 1
    if (-not $cert) { throw "sertifikat penandatangan kode $thumb tidak ada di CurrentUser\My atau LocalMachine\My" }
    if (-not $cert.HasPrivateKey) { throw "sertifikat $thumb tidak punya kunci privat" }
    if ($cert.NotAfter -lt (Get-Date)) { throw "sertifikat $thumb kedaluwarsa $($cert.NotAfter)" }
    # SDK terbaru menurut nomor versi folder (bin\10.0.x.y\x64); folder tanpa versi (bin\x64) paling akhir.
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
        Where-Object FullName -match '\\x64\\' |
        Sort-Object { if ($_.FullName -match '\\bin\\(\d+(\.\d+){1,3})\\') { [version]$Matches[1] } else { [version]'0.0' } } -Descending |
        Select-Object -First 1 -ExpandProperty FullName
    if (-not $signtool) { throw 'signtool.exe (Windows SDK) tidak ditemukan' }
    $store = if ($cert.PSParentPath -match 'LocalMachine') { @('/sm') } else { @() }
    $ts = if ($TimestampUrl) { @('/tr', $TimestampUrl, '/td', 'sha256') } else { Write-Warning 'tanpa cap waktu: tanda tangan tidak berlaku lagi setelah sertifikat kedaluwarsa'; @() }
    Step "Tanda tangan: $($cert.Subject) (berlaku sampai $($cert.NotAfter.ToString('yyyy-MM-dd')))"
    $files = 'MicStudio.exe', 'MicStudioUi.exe', 'MicStudioApo.dll' | ForEach-Object { Join-Path $stage $_ }
    & $signtool sign /q /sha1 $thumb @store /fd sha256 @ts /d MicStudio @files; Check 'signtool'
    # Inno Setup menandatangani setup dan pelepas lewat perintah yang sama ($f = berkas, $q = tanda kutip).
    $tsArgs = if ($TimestampUrl) { " /tr $TimestampUrl /td sha256" } else { '' }
    $storeArg = if ($store) { ' /sm' } else { '' }
    $isccSign = @('/DSign', "/Smssign=`$q$signtool`$q sign /q /sha1 $thumb$storeArg /fd sha256$tsArgs /d `$qMicStudio Setup`$q `$f")
}

Step 'Inno Setup'
& $Iscc /Q "/DAppVersion=$version" "/DStageDir=$stage" @isccSign windows\installer\MicStudio.iss; Check 'ISCC'
$out = Join-Path $repo "target\installer\MicStudioSetup-$version.exe"
Get-Item $out | ForEach-Object { '{0} ({1:N1} MB)' -f $_.FullName, ($_.Length / 1MB) }
(Get-FileHash $out -Algorithm SHA256).Hash
# Status tanda tangan. Sertifikat uji yang tidak dipercaya PC ini tampil sebagai
# UnknownError/NotTrusted; itu wajar, tanda tangannya tetap ada.
foreach ($f in @($out) + @(Get-ChildItem $stage -File | ForEach-Object FullName)) {
    $s = Get-AuthenticodeSignature $f
    '{0,-28} {1,-14} {2}' -f (Split-Path -Leaf $f), $s.Status, $(if ($s.SignerCertificate) { $s.SignerCertificate.Subject } else { '-' })
}
