# Buat THIRD-PARTY-NOTICES.txt: lisensi komponen pihak ketiga yang ikut di
# binary rilis (MicStudio.exe, MicStudioUi.exe, MicStudioApo.dll) dan bobot
# DeepFilterNet. Hanya membaca `cargo metadata` dan berkas lisensi di cache
# crate lokal (tanpa jaringan bila crate sudah diunduh). Jalankan ulang setiap
# dependensi berubah, lalu commit hasilnya.
param([string]$Out = 'THIRD-PARTY-NOTICES.txt')
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

$meta = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata gagal' }
# Paket yang benar-benar ditautkan ke binary Windows: dependensi normal, tanpa
# proc-macro dan dependensinya (hanya berjalan saat kompilasi).
$linked = cargo tree --locked -e normal,no-proc-macro --target x86_64-pc-windows-msvc `
    -p micstudio-app -p micstudio-ui -p micstudio-apo --prefix none -f '{p}' |
    ForEach-Object { ($_ -replace ' \(\*\)$', '' -replace ' \([^)]*\)$', '').Trim() } |
    Where-Object { $_ } | Sort-Object -Unique
if ($LASTEXITCODE -ne 0) { throw 'cargo tree gagal' }
$want = @{}; foreach ($l in $linked) { $want[$l] = $true }

$third = $meta.packages | Where-Object {
    $dir = Split-Path -Parent $_.manifest_path
    $want.ContainsKey("$($_.name) v$($_.version)") -and
    # Kode sendiri dilewati; salinan di third_party tetap dicatat.
    ($null -ne $_.source -or $dir -like "$repo\third_party\*")
} | Sort-Object name, version

$groups = [ordered]@{}   # hash teks -> @{ text; crates }
$noFile = @()
foreach ($p in $third) {
    $dir = Split-Path -Parent $p.manifest_path
    $files = Get-ChildItem -LiteralPath $dir -File | Where-Object { $_.Name -match '^(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT|UNLICENSE)' } | Sort-Object Name
    $label = "$($p.name) $($p.version) ($($p.license))"
    if (-not $files) { $noFile += $p; continue }
    foreach ($f in $files) {
        $t = (Get-Content -LiteralPath $f.FullName -Raw -Encoding utf8).Trim() -replace "`r`n", "`n"
        $h = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($t)))
        if (-not $groups.Contains($h)) { $groups[$h] = @{ text = $t; crates = [System.Collections.Generic.List[string]]::new() } }
        $groups[$h].crates.Add("$label [$($f.Name)]")
    }
}

$dfnMit = @'
The MIT License (MIT)
Copyright (c) 2021 Hendrik Schröter

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
'@

$sep = '=' * 78
$sb = [System.Text.StringBuilder]::new()
[void]$sb.AppendLine('MicStudio - third-party notices')
[void]$sb.AppendLine('')
[void]$sb.AppendLine('MicStudio includes the third-party components listed below. Each is used')
[void]$sb.AppendLine('under its license, reproduced in full in this file. Where a component is')
[void]$sb.AppendLine('offered under a choice of licenses (for example "MIT OR Apache-2.0"),')
[void]$sb.AppendLine('MicStudio uses it under any one of them; all license files shipped with the')
[void]$sb.AppendLine('component are reproduced. The UI uses Slint under the Slint Royalty-free')
[void]$sb.AppendLine('Desktop, Mobile, and Web Applications License 2.0.')
[void]$sb.AppendLine('')
[void]$sb.AppendLine($sep)
[void]$sb.AppendLine('DeepFilterNet (Quality noise suppression)')
[void]$sb.AppendLine('https://github.com/Rikorose/DeepFilterNet, version 0.5.6')
[void]$sb.AppendLine('MicStudioDfn.msdfn holds the DeepFilterNet3 low-latency model weights,')
[void]$sb.AppendLine('converted from the project''s ONNX export. The inference code in MicStudio is')
[void]$sb.AppendLine('a port of libDF. Licensed under MIT OR Apache-2.0 (Apache-2.0: Copyright 2021')
[void]$sb.AppendLine('Hendrik Schröter; the Apache License 2.0 text appears below with the Rust')
[void]$sb.AppendLine('components that use it).')
[void]$sb.AppendLine($sep)
[void]$sb.AppendLine($dfnMit.Trim())
[void]$sb.AppendLine('')
foreach ($g in $groups.Values) {
    [void]$sb.AppendLine($sep)
    foreach ($c in $g.crates) { [void]$sb.AppendLine($c) }
    [void]$sb.AppendLine($sep)
    [void]$sb.AppendLine($g.text)
    [void]$sb.AppendLine('')
}
if ($noFile) {
    [void]$sb.AppendLine($sep)
    [void]$sb.AppendLine('Components whose package has no license file. They are used under the')
    [void]$sb.AppendLine('license shown (from the package metadata); the license texts follow.')
    [void]$sb.AppendLine($sep)
    foreach ($p in $noFile) {
        $who = if ($p.authors) { $p.authors -join ', ' } else { "the $($p.name) authors" }
        [void]$sb.AppendLine("$($p.name) $($p.version) ($($p.license))")
        [void]$sb.AppendLine("  Copyright (c) $who")
        if ($p.repository) { [void]$sb.AppendLine("  $($p.repository)") }
    }
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('MIT License (applies, with the copyright lines above, to the components')
    [void]$sb.AppendLine('above that are offered under MIT):')
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine(($dfnMit -split "`n" | Select-Object -Skip 3) -join "`n")
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('Apache License 2.0: see the full text earlier in this file.')
    [void]$sb.AppendLine('Boost Software License 1.0: https://www.boost.org/LICENSE_1_0.txt')
    [void]$sb.AppendLine('Slint (GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR')
    [void]$sb.AppendLine('LicenseRef-Slint-Software-3.0): MicStudio uses Slint under the Slint')
    [void]$sb.AppendLine('Royalty-free Desktop, Mobile, and Web Applications License 2.0,')
    [void]$sb.AppendLine('https://slint.dev/terms-and-conditions#royalty-free (Copyright SixtyFPS GmbH).')
}
$text = $sb.ToString() -replace "`r`n", "`n"
[IO.File]::WriteAllText((Join-Path $repo $Out), $text, [Text.UTF8Encoding]::new($false))
Write-Host "${Out}: $($third.Count) komponen, $($groups.Count) teks lisensi unik, $($noFile.Count) tanpa berkas lisensi"
if ($noFile) { $noFile | ForEach-Object { Write-Host "  tanpa berkas: $($_.name) $($_.version) ($($_.license))" } }
