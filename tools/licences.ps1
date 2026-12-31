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
$text = foreach ($p in $packages) {
    "`n$('=' * 78)`n$($p.name) $($p.version)`nLicence: $($p.license)`n$($p.repository)`n"
    Get-ChildItem (Split-Path $p.manifest_path) -Recurse -Depth 1 -File |
        Where-Object Name -match '^(licen[cs]e|copying|notice|copyright|unlicense|GPL-3|apache|mit|bsd|third[_-]party)' | ForEach-Object { "--- $($_.Name)`n"; Get-Content $_ -Raw }
}
"Tasksteady contains these packages. Slint is used under GPL-3.0.", $text | Set-Content $Path -Encoding utf8
"$($packages.Count) packages"
