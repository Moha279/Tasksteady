# Collects the licence texts of all packages in the Windows build: tools/licences.ps1 <file.txt>
param([Parameter(Mandatory)][string]$Path)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
# Only what ends up in the program: no build tools, no other systems.
$used = cargo tree --locked --manifest-path "$root\Cargo.toml" --target $target -e normal --prefix none -f '{p}' |
    ForEach-Object { ($_ -split ' ')[0, 1] -join ' ' } | Sort-Object -Unique
$packages = (cargo metadata --locked --format-version 1 --manifest-path "$root\Cargo.toml" --filter-platform $target | ConvertFrom-Json).packages |
    Where-Object { $_.source -and "$($_.name) v$($_.version)" -in $used } | Sort-Object name
if ($packages.Count -lt 20) { throw "Only $($packages.Count) packages found." }
# A few packages name their licence but ship no text of it.
$mit = @'
MIT License

Copyright (c) {0}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
'@
function Get-StandardText($p) {
    $authors = ($p.authors -replace ' <.*>') -join ', '
    if (-not $authors) { $authors = "The $($p.name) authors" }
    if ($p.license -match '\bMIT\b') { return $mit -f $authors }
    # This licence names nobody, so the text of another package with it will do.
    $same = $packages | Where-Object license -eq $p.license | ForEach-Object { "$(Split-Path $_.manifest_path)\LICENSE" } |
        Where-Object { Test-Path $_ } | Select-Object -First 1
    if ($p.license -ne 'BSL-1.0' -or -not $same) { throw "No licence text for $($p.name) $($p.version) ($($p.license))." }
    Get-Content $same -Raw
}
$text = foreach ($p in $packages) {
    "`n$('=' * 78)`n$($p.name) $($p.version)`nLicence: $($p.license)`n$($p.repository)`n"
    $files = Get-ChildItem (Split-Path $p.manifest_path) -Recurse -Depth 1 -File |
        Where-Object Name -match '^(licen[cs]e|copying|notice|copyright|unlicense|GPL-3|apache|mit|bsd|third[_-]party)'
    if ($files) { $files | ForEach-Object { "--- $($_.Name)`n"; Get-Content $_ -Raw } } else { "--- Standard text`n"; Get-StandardText $p }
}
"Tasksteady contains these packages. Slint is used under GPL-3.0.", $text | Set-Content $Path -Encoding utf8
"$($packages.Count) packages"
