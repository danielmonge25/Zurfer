# Zurfer benchmark: binary size, startup to usable window, idle RAM / CPU /
# network, and RAM with 10 typical sites open as tabs. Prints a Markdown
# table for the README.
#
#   powershell -ExecutionPolicy Bypass -File scripts/bench.ps1 [-Exe path] [-Runs 5]
#
# RAM = private working set (Task Manager's "Memory"). Run on a quiet machine.
param(
    [string] $Exe = "",
    [int] $Runs = 5
)
$ErrorActionPreference = 'Stop'
if (-not $Exe) { $Exe = Join-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) '..\target\release\zurfer.exe' }
$Exe = (Resolve-Path $Exe).Path

Add-Type @'
using System; using System.Text; using System.Runtime.InteropServices;
public static class B {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr h, EnumProc p, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  public static bool HasChild(IntPtr top, string cls) { bool found = false;
    EnumChildWindows(top, (h, l) => { var sb = new StringBuilder(64); GetClassName(h, sb, 64);
      if (sb.ToString() == cls) { found = true; return false; } return true; }, IntPtr.Zero); return found; }
}
'@

function Get-Tree([int] $RootPid) {
    $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId
    $ids = [System.Collections.Generic.List[int]]::new(); $ids.Add($RootPid)
    for ($i = 0; $i -lt $ids.Count; $i++) {
        $all | Where-Object ParentProcessId -eq $ids[$i] | ForEach-Object { $ids.Add([int]$_.ProcessId) }
    }
    $ids
}

function Get-Ram([int] $RootPid) {
    $ids = Get-Tree $RootPid
    $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $ids -contains [int]$_.IDProcess }
    $own = ($perf | Where-Object { [int]$_.IDProcess -eq $RootPid }).WorkingSetPrivate / 1MB
    $eng = (($perf | Where-Object { [int]$_.IDProcess -ne $RootPid }) | Measure-Object WorkingSetPrivate -Sum).Sum / 1MB
    [pscustomobject]@{ Own = [math]::Round($own, 1); Engine = [math]::Round($eng, 1); Procs = $ids.Count - 1 }
}

function Stop-Zurfer($p) {
    $p.CloseMainWindow() | Out-Null
    if (-not $p.WaitForExit(15000)) { taskkill /PID $p.Id /T /F | Out-Null }
}

# Startup: process start -> window with its toolbar exists (usable).
$times = foreach ($i in 1..$Runs) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $p = Start-Process $Exe -PassThru
    while ($sw.Elapsed.TotalSeconds -lt 10) {
        $p.Refresh()
        if ($p.MainWindowHandle -ne [IntPtr]::Zero -and [B]::HasChild($p.MainWindowHandle, 'ZurferToolbar')) { break }
        Start-Sleep -Milliseconds 2
    }
    $ms = $sw.ElapsedMilliseconds
    Start-Sleep 2; Stop-Zurfer $p; Start-Sleep 1
    $ms
}
$startup = ($times | Sort-Object)[[int][math]::Floor($Runs / 2)]

# Idle: blank tab, 15 s after start.
$p = Start-Process $Exe -PassThru
Start-Sleep 15
$idle = Get-Ram $p.Id
$tree = Get-Tree $p.Id
$t0 = (Get-Process -Id $tree -ErrorAction SilentlyContinue | ForEach-Object { $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
Start-Sleep 10
$t1 = (Get-Process -Id $tree -ErrorAction SilentlyContinue | ForEach-Object { $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
$idleCpu = [math]::Round(($t1 - $t0) / 10, 1)   # ms of CPU per second, all processes
$conns = Get-NetTCPConnection -State Established, SynSent -ErrorAction SilentlyContinue |
    Where-Object { $tree -contains $_.OwningProcess -and $_.RemoteAddress -notmatch '^(127\.|::1)' } |
    Select-Object -ExpandProperty RemoteAddress -Unique
Stop-Zurfer $p

# Ten typical sites, one tab each, 30 s after start (all still loaded).
$sites = 'https://www.wikipedia.org/', 'https://www.youtube.com/', 'https://github.com/',
    'https://www.reddit.com/', 'https://www.amazon.com/', 'https://www.nytimes.com/',
    'https://duckduckgo.com/?q=rust+browser', 'https://www.bbc.com/news',
    'https://stackoverflow.com/questions', 'https://maps.google.com/'
$p = Start-Process $Exe -ArgumentList $sites -PassThru
Start-Sleep 30
$ten = Get-Ram $p.Id
Stop-Zurfer $p

$size = [math]::Round((Get-Item $Exe).Length / 1MB, 2)
$os = (Get-CimInstance Win32_OperatingSystem).Caption
$cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim()
$wv2 = (Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue).pv
@"
| Measure | Result |
|---|---|
| ``zurfer.exe`` size | $size MB |
| Startup to usable window (median of $Runs) | $startup ms |
| Idle RAM, blank tab: Zurfer process | $($idle.Own) MB |
| Idle RAM, blank tab: WebView2 engine ($($idle.Procs) processes) | $($idle.Engine) MB |
| Idle CPU, all processes | $idleCpu ms per second |
| Network connections while idle | $(@($conns).Count) $(if ($conns) { '(' + ($conns -join ', ') + ')' }) |
| RAM, 10 sites in tabs: Zurfer process | $($ten.Own) MB |
| RAM, 10 sites in tabs: engine ($($ten.Procs) processes) | $($ten.Engine) MB |

$os, $cpu, WebView2 Runtime $wv2. Startup runs: $($times -join ', ') ms.
"@
