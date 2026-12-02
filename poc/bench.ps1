# Phase 0 benchmark: drives either PoC exe and reports startup time, idle
# RAM (own process vs engine processes), per-site RAM, and screenshots.
#
#   powershell -File poc/bench.ps1 -Exe target/release/zurfer-poc-wry.exe -Name wry
#   powershell -File poc/bench.ps1 -Exe poc/servo/target/release/zurfer-poc-servo.exe -Name servo
#
# RAM = private working set (what Task Manager shows as "Memory").
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Name,
    [int] $StartupRuns = 5,
    [int] $SiteSeconds = 12,
    [string[]] $ExtraArgs = @(),
    [int] $ReadyTimeoutSec = 30,
    [string] $OutDir = ''
)
$ErrorActionPreference = 'Stop'
# $PSScriptRoot is empty in param defaults on Windows PowerShell 5.1.
if (-not $OutDir) { $OutDir = Join-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) 'results' }
$Exe = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force "$OutDir/shots" | Out-Null

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Win {
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
'@

function Get-Tree([int] $RootPid) {
    $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
    $ids = [System.Collections.Generic.List[int]]::new(); $ids.Add($RootPid)
    for ($i = 0; $i -lt $ids.Count; $i++) {
        $all | Where-Object ParentProcessId -eq $ids[$i] | ForEach-Object { $ids.Add([int]$_.ProcessId) }
    }
    $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process |
        Where-Object { $ids -contains [int]$_.IDProcess }
    $perf | ForEach-Object {
        [pscustomobject]@{ Pid = [int]$_.IDProcess; Name = $_.Name; MB = [math]::Round($_.WorkingSetPrivate / 1MB, 1) }
    }
}

function Split-Ram($tree, [int] $RootPid) {
    $own = ($tree | Where-Object Pid -eq $RootPid | Measure-Object MB -Sum).Sum
    $eng = ($tree | Where-Object Pid -ne $RootPid | Measure-Object MB -Sum).Sum
    [pscustomobject]@{ OwnMB = [math]::Round($own, 1); EngineMB = [math]::Round($eng, 1);
        EngineProcs = @($tree | Where-Object Pid -ne $RootPid).Count; TotalMB = [math]::Round($own + $eng, 1) }
}

function Start-Poc([string[]] $PocArgs) {
    $psi = [System.Diagnostics.ProcessStartInfo]::new($Exe, ($PocArgs + $ExtraArgs) -join ' ')
    $psi.RedirectStandardOutput = $true; $psi.UseShellExecute = $false
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $p = [System.Diagnostics.Process]::Start($psi)
    # $null ReadyMs = the page never finished loading within the timeout.
    $ready = $null
    while ($sw.Elapsed.TotalSeconds -lt $ReadyTimeoutSec) {
        $read = $p.StandardOutput.ReadLineAsync()
        $left = [int](($ReadyTimeoutSec - $sw.Elapsed.TotalSeconds) * 1000)
        if ($left -le 0 -or -not $read.Wait($left) -or $null -eq $read.Result) { break }
        if ($read.Result -like 'READY*') { $ready = $sw.ElapsedMilliseconds; break }
    }
    [pscustomobject]@{ Proc = $p; ReadyMs = $ready }
}

function Save-Shot($proc, [string] $Path) {
    $proc.Refresh(); $h = $proc.MainWindowHandle
    if ($h -eq [IntPtr]::Zero) { return }
    $r = New-Object Win+RECT; [Win]::GetWindowRect($h, [ref]$r) | Out-Null
    $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
    $g = [System.Drawing.Graphics]::FromImage($bmp); $dc = $g.GetHdc()
    [Win]::PrintWindow($h, $dc, 2) | Out-Null   # PW_RENDERFULLCONTENT
    $g.ReleaseHdc($dc); $g.Dispose(); $bmp.Save($Path); $bmp.Dispose()
}

function Stop-Poc($proc) {
    $proc.CloseMainWindow() | Out-Null
    if (-not $proc.WaitForExit(15000)) { taskkill /PID $proc.Id /T /F | Out-Null }
}

$report = [ordered]@{ engine = $Name; exe_mb = [math]::Round((Get-Item $Exe).Length / 1MB, 2) }

# Startup: spawn -> first page loaded (about:blank). First run is "cold-ish".
$times = foreach ($i in 1..$StartupRuns) {
    $r = Start-Poc @('--seconds', '4'); $r.Proc.WaitForExit(30000) | Out-Null; $r.ReadyMs
}
$report.startup_ms = $times
$report.startup_median_ms = ($times | Sort-Object)[[int][math]::Floor($times.Count / 2)]

# Idle RAM: blank page, 10 s after ready.
$r = Start-Poc @()
Start-Sleep 10
$tree = Get-Tree $r.Proc.Id
$report.idle = Split-Ram $tree $r.Proc.Id
$report.idle_processes = $tree
$cpu0 = $r.Proc.TotalProcessorTime; Start-Sleep 5; $r.Proc.Refresh()
$report.idle_cpu_ms_per_5s = [math]::Round(($r.Proc.TotalProcessorTime - $cpu0).TotalMilliseconds, 1)
Stop-Poc $r.Proc

# Sites: load each, wait, screenshot, measure.
$sites = 'https://www.wikipedia.org/', 'https://www.youtube.com/', 'https://github.com/',
    'https://www.reddit.com/', 'https://www.amazon.com/', 'https://www.nytimes.com/',
    'https://duckduckgo.com/?q=rust+browser', 'https://www.bbc.com/news',
    'https://stackoverflow.com/questions', 'https://maps.google.com/'
$report.sites = foreach ($s in $sites) {
    $r = Start-Poc @('--url', $s)
    Start-Sleep $SiteSeconds
    $slug = ($s -replace 'https?://(www\.)?', '' -replace '[^a-z0-9]+', '_').Trim('_')
    Save-Shot $r.Proc "$OutDir/shots/$Name-$slug.png"
    $ram = Split-Ram (Get-Tree $r.Proc.Id) $r.Proc.Id
    Stop-Poc $r.Proc
    [pscustomobject]@{ url = $s; ready_ms = $r.ReadyMs; total_mb = $ram.TotalMB; own_mb = $ram.OwnMB; engine_mb = $ram.EngineMB }
}

$report | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 "$OutDir/$Name.json"
$report | ConvertTo-Json -Depth 5
