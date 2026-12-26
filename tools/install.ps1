# Installs the release build for this user: program folder, icon and Start menu entry. No admin rights needed.
# Run it again after a new build to update. The data in %APPDATA%\Tasksteady is not touched.
# First: cargo build --release
$ErrorActionPreference = 'Stop'
$source = "$(Split-Path $PSScriptRoot)\target\release\tasksteady.exe"
$folder = "$env:LOCALAPPDATA\Programs\Tasksteady"
$exe = "$folder\tasksteady.exe"
if (-not (Test-Path $source)) { throw 'No release build yet. Run: cargo build --release' }
if (Get-Process tasksteady -ErrorAction Ignore | Where-Object Path -eq $exe) {
    throw 'Tasksteady is running. Choose Quit in its tray menu, then run this again.'
}
$null = New-Item -ItemType Directory -Force $folder
Copy-Item $source $exe -Force

& "$PSScriptRoot\icon.ps1" "$folder\tasksteady.ico"

$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut("$([Environment]::GetFolderPath('Programs'))\Tasksteady.lnk")
$shortcut.TargetPath = $exe
$shortcut.WorkingDirectory = $folder
$shortcut.IconLocation = "$folder\tasksteady.ico"
$shortcut.Description = 'Tasks, routines, goals and focus'
$shortcut.Save()
"Installed in $folder. Open Tasksteady from the Start menu."
