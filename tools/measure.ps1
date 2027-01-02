# Measures the release build with a year of sample data: memory and CPU in each situation.
# Takes a little more than a minute. Uses a temporary data file and stops only the program it started.
# First: cargo build --release
# -Pictures <folder> also saves a picture of each situation, as proof that the clicks arrived.
# -Online also looks for a new version once. Without it, nothing contacts the internet.
# -EyeBreak also measures two eye breaks. They turn every screen black for a few seconds each.
param([int]$Seconds = 5, [string]$Pictures, [switch]$Online, [switch]$EyeBreak)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$root = Split-Path $PSScriptRoot
$exe = "$root\target\release\tasksteady.exe"
$folder = Join-Path $env:TEMP "tasksteady-measure-$PID"
$null = New-Item -ItemType Directory $folder
$before = $env:TASKSTEADY_DB
$env:TASKSTEADY_DB = "$folder\tasksteady.db"

Add-Type -Namespace Measure -Name Win -MemberDefinition @'
public struct Rect { public int Left, Top, Right, Bottom; }
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
public delegate bool Each(IntPtr h, IntPtr l);
[DllImport("user32.dll")] public static extern bool EnumWindows(Each each, IntPtr l);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
[DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("kernel32.dll")] public static extern bool QueryProcessCycleTime(IntPtr h, out ulong cycles);
public static IntPtr Find(uint id, string title) {
    var found = IntPtr.Zero;
    EnumWindows((h, l) => {
        uint p; GetWindowThreadProcessId(h, out p);
        var s = new System.Text.StringBuilder(99); GetWindowTextW(h, s, 99);
        if (p == id && s.ToString() == title) { found = h; return false; }
        return true;
    }, IntPtr.Zero);
    return found;
}
'@

# Real pixels. Otherwise Windows rescales the click positions.
$null = [Measure.Win]::SetThreadDpiAwarenessContext([IntPtr]-4)

function Get-AppWindow([string]$title) {
    foreach ($try in 1..100) {
        $h = [Measure.Win]::Find($app.Id, $title)
        if ($h -ne [IntPtr]::Zero) {
            if ($try -gt 1) { Start-Sleep -Milliseconds 500 }
            return $h
        }
        Start-Sleep -Milliseconds 100
    }
    throw "The window '$title' did not appear."
}

function Send-Click([string]$title, [int]$x, [int]$y) {
    $h = Get-AppWindow $title
    $scale = [Measure.Win]::GetDpiForWindow($h) / 96
    $at = [IntPtr](([int]($y * $scale) -shl 16) -bor [int]($x * $scale))
    # Without a pause, or the real mouse pointer can take the click away in between.
    foreach ($step in @(0x200, 0), @(0x201, 1), @(0x202, 0)) {
        $null = [Measure.Win]::PostMessageW($h, $step[0], [IntPtr]$step[1], $at)
    }
    Start-Sleep -Milliseconds 120
}

function Save-Picture([string]$title, [string]$name) {
    if (!$Pictures) { return }
    $h = Get-AppWindow $title
    $r = New-Object Measure.Win+Rect
    $null = [Measure.Win]::GetWindowRect($h, [ref]$r)
    $picture = New-Object Drawing.Bitmap ($r.Right - $r.Left), ($r.Bottom - $r.Top)
    $graphics = [Drawing.Graphics]::FromImage($picture)
    $target = $graphics.GetHdc()
    $null = [Measure.Win]::PrintWindow($h, $target, 2)
    $graphics.ReleaseHdc($target)
    $picture.Save("$Pictures\$name.png")
}

function Measure-App([string]$situation, [double]$memory, [double]$cpu, [int]$Seconds = $Seconds) {
    Start-Sleep -Milliseconds 1200
    # Cycles, because Windows counts processor time in steps of 15.6 ms: too coarse for a few seconds.
    $start = $end = [uint64]0
    $null = [Measure.Win]::QueryProcessCycleTime($app.Handle, [ref]$start)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep $Seconds
    $null = [Measure.Win]::QueryProcessCycleTime($app.Handle, [ref]$end)
    $percent = [math]::Round(100 * ($end - $start) / ($megahertz * 1000) / $clock.Elapsed.TotalMilliseconds, 2)
    $app.Refresh()
    $private = $app.PrivateMemorySize64 / 1MB
    [pscustomobject]@{
        Situation = $situation
        'Private MB' = [math]::Round($private, 1)
        'CPU % of one core' = $percent
        Limit = "$memory MB, $cpu %"
        Met = $private -lt $memory -and $percent -le $cpu
    }
}

# On the Focus page: opens the times and clicks "Preview".
function Start-EyeBreak {
    Send-Click 'Tasksteady' 230 386
    Start-Sleep -Milliseconds 400
    Send-Click 'Tasksteady' 305 528
}

function Measure-EyeBreak([string]$situation, [double]$memory) {
    $null = Get-AppWindow 'Tasksteady eye break'
    # The warning stays for 5 seconds.
    Measure-App "$situation, eye break warning" $memory 1 2
    $null = Get-AppWindow 'Tasksteady dark screen'
    Measure-App "$situation, screens black" $memory 1
    Send-Click 'Tasksteady dark screen' 9 9
}

$megahertz = (Get-CimInstance Win32_Processor | Select-Object -First 1).MaxClockSpeed
$app = $null
try {
    & "$env:USERPROFILE\.cargo\bin\cargo.exe" run -q --manifest-path "$root\Cargo.toml" --example seed -- $env:TASKSTEADY_DB large
    if ($LASTEXITCODE) { throw 'The sample data could not be made.' }
    $app = Start-Process $exe '--quiet' -PassThru
    $null = Get-AppWindow 'Tasksteady timer'
    Measure-App 'Timer, idle' 15 0
    Send-Click 'Tasksteady timer' 151 28
    Measure-App 'Timer running' 15 0.5
    Save-Picture 'Tasksteady timer' 'timer'
    # Starting it again opens the main window of the running one.
    Start-Process $exe -Wait
    $null = Get-AppWindow 'Tasksteady'
    foreach ($tab in @('Home', 40), @('Tasks', 186), @('Focus', 253), @('Routines', 332), @('Goals', 411), @('Review', 481), @('Notes', 557), @('Settings', 950), @('Today', 118)) {
        Send-Click 'Tasksteady' $tab[1] 24
        Measure-App "Timer running, $($tab[0]) open" 25 1
        Save-Picture 'Tasksteady' $tab[0]
        if ($tab[0] -eq 'Home') {
            Send-Click 'Tasksteady' 918 154
            Measure-App 'Timer running, Home with the month open' 25 1
            Save-Picture 'Tasksteady' 'Month'
        }
        # Tasks opens with the priorities. The list below them is the long one.
        if ($tab[0] -eq 'Tasks') {
            Send-Click 'Tasksteady' 120 118
            Measure-App 'Timer running, Inbox open' 25 1
            Save-Picture 'Tasksteady' 'Inbox'
        }
        if ($Online -and $tab[0] -eq 'Settings') {
            Send-Click 'Tasksteady' 100 165
            Send-Click 'Tasksteady' 940 137
            Start-Sleep 2
            Measure-App 'Timer running, after looking for a new version' 25 1
            Save-Picture 'Tasksteady' 'Updates'
        }
        # Every later row runs with eye breaks switched on.
        if ($tab[0] -eq 'Focus') {
            Send-Click 'Tasksteady' 280 92
            if ($EyeBreak) { Start-EyeBreak; Measure-EyeBreak 'Focus open' 25 }
        }
        # Floats the first note.
        if ($tab[0] -eq 'Notes') { Send-Click 'Tasksteady' 604 123; $null = Get-AppWindow 'Tasksteady note' }
    }
    # "Pin on screen" sits beside the date label, whose width varies across months (e.g. "Friday, 1 May" vs "Wednesday, 28 September").
    foreach ($x in 200, 265, 330) {
        Send-Click 'Tasksteady' $x 78
        foreach ($wait in 1..6) {
            if ([Measure.Win]::Find($app.Id, 'Tasksteady list') -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 100
        }
        if ([Measure.Win]::Find($app.Id, 'Tasksteady list') -ne [IntPtr]::Zero) { break }
    }
    $null = Get-AppWindow 'Tasksteady list'
    if ($EyeBreak) { Send-Click 'Tasksteady' 253 24; Start-EyeBreak }
    $null = [Measure.Win]::PostMessageW((Get-AppWindow 'Tasksteady'), 0x10, [IntPtr]0, [IntPtr]0)
    if ($EyeBreak) { Measure-EyeBreak 'Main closed' 15 }
    Measure-App 'Timer running, list and note floating, main closed' 15 0.5
    Save-Picture 'Tasksteady list' 'list'
    Save-Picture 'Tasksteady note' 'note'
    Send-Click 'Tasksteady timer' 235 28
    Send-Click 'Tasksteady list' 247 22
    Send-Click 'Tasksteady note' 225 17
    Measure-App 'Timer running, all three put away as lines' 15 0.5
}
finally {
    if ($app -and -not $app.HasExited) { Stop-Process $app.Id; $app.WaitForExit() }
    $env:TASKSTEADY_DB = $before
    Remove-Item -Recurse $folder
}
