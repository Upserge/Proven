# Uses this window and the present one on Windows in the same way, and measures both.
# It is safe on a computer that is in use: it asks first, types only while its own window is in front, ends only
# the programs that it started, and keeps everything in one folder of its own. Works in PowerShell 5.1 and 7.
#
#   compare.ps1 -Programs FOLDER [-Out FOLDER] [-Rounds 3] [-Yes]
#
# FOLDER has chat.exe, proven-window.exe, proven-engine.exe and demo-claude.exe.
param([Parameter(Mandatory)][string]$Programs, [string]$Out = 'shots', [int]$Rounds = 3, [switch]$Yes)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct R { public int l, t, r, b; }
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr of, IntPtr after, string c, string title);
  // The window with this title that belongs to this program. A program can have hidden helpers, and another
  // program a window of the same name.
  public static IntPtr Find(int pid, string title) {
    IntPtr h = IntPtr.Zero; uint whose;
    while ((h = FindWindowEx(IntPtr.Zero, h, null, title)) != IntPtr.Zero) {
      GetWindowThreadProcessId(h, out whose);
      if (whose == pid && IsWindowVisible(h)) return h;
    }
    return h;
  }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int t, uint f);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, int d, UIntPtr e);
}
'@
[W]::SetProcessDPIAware() | Out-Null
if (-not $Yes) {
  $ask = 'This compares the Blood window with the Rust window. It uses the mouse and the keyboard for about 4 minutes, so please do not touch them until it says that it is done.' + "`n`nStart now?"
  if ((New-Object -ComObject WScript.Shell).Popup($ask, 0, 'Proven test', 0x1021) -ne 1) { throw 'The person did not want to start now.' }
}

$here = Join-Path ([IO.Path]::GetTempPath()) "proven-compare-$PID"
$project = (New-Item -ItemType Directory "$here\checkout-app").FullName
$bin = (New-Item -ItemType Directory "$here\bin").FullName
New-Item -ItemType Directory -Force $Out | Out-Null
Copy-Item "$Programs\chat.exe", "$Programs\proven-window.exe", "$Programs\proven-engine.exe" $here
Copy-Item "$Programs\demo-claude.exe" "$bin\claude.exe"
# Only for this script and what it starts.
$env:PATH = "$bin;$env:PATH"
$env:PROVEN_HOME = "$here\home"
$env:CLAUDE_CONFIG_DIR = "$here\claude"

$both = @{
  blood  = @{ exe = "$here\chat.exe"; args = "`"$bin\claude.exe`" checkout-app"; title = 'Proven in Blood'; box = 'Ask Claude anything'; again = 'Reply to Claude' }
  proven = @{ exe = "$here\proven-window.exe"; args = ''; title = 'Proven'; box = 'Message'; again = 'Message' }
}
# Everything that runs from our own folder, and nothing else.
function Ours { Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith("$here\", 'OrdinalIgnoreCase') } }
function End {
  Ours | Stop-Process -Force -ErrorAction SilentlyContinue
  foreach ($i in 1..50) { if (-not (Ours)) { return }; Start-Sleep -Milliseconds 50 }
}
function Begin($w) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $how = New-Object Diagnostics.ProcessStartInfo $w.exe, $w.args
  $how.UseShellExecute = $false; $how.WorkingDirectory = $project
  $script:p = [Diagnostics.Process]::Start($how)
  do {
    if ($p.HasExited) { throw "$($w.exe) ended with code $($p.ExitCode)" }
    if ($clock.Elapsed.TotalSeconds -gt 20) { throw "$($w.exe) shows no window" }
    Start-Sleep -Milliseconds 1
    $script:h = [W]::Find($p.Id, $w.title)
  } until ($h -ne [IntPtr]::Zero)
  $clock.ElapsedMilliseconds
}
function Front {
  $script:scale = [W]::GetDpiForWindow($h) / 96
  # On top of all others, so that no click can land in another program.
  [W]::SetWindowPos($h, [IntPtr](-1), 0, 0, [int](1020 * $scale), [int](700 * $scale), 0x40) | Out-Null
  [W]::SetForegroundWindow($h) | Out-Null
  $script:root = [System.Windows.Automation.AutomationElement]::FromHandle($h)
}
function Shot($name) {
  $r = New-Object W+R; [W]::GetWindowRect($h, [ref]$r) | Out-Null
  $i = New-Object System.Drawing.Bitmap ($r.r - $r.l), ($r.b - $r.t)
  [System.Drawing.Graphics]::FromImage($i).CopyFromScreen($r.l, $r.t, 0, 0, $i.Size)
  $i.Save((Join-Path (Resolve-Path $Out).Path "$name.png"))
}
function Everything { $root.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition) }
function Find($text) {
  foreach ($i in 1..80) {
    foreach ($e in Everything) { if ($e.Current.Name -like $text -and $e.Current.IsEnabled) { return $e } }
    Start-Sleep -Milliseconds 250
  }
  Shot 'missing'
  Everything | ForEach-Object { "$($_.Current.ControlType.ProgrammaticName) | $($_.Current.IsEnabled) | $($_.Current.Name)" } | Out-Host
  throw "Not found: $text"
}
function Click($text) {
  $b = (Find $text).Current.BoundingRectangle
  $x = [int]($b.X + $b.Width / 2); $y = [int]($b.Y + $b.Height / 2)
  $r = New-Object W+R; [W]::GetWindowRect($h, [ref]$r) | Out-Null
  if ($x -le $r.l -or $x -ge $r.r -or $y -le $r.t -or $y -ge $r.b) { throw "'$text' is outside of the window" }
  [W]::SetCursorPos($x, $y) | Out-Null; Start-Sleep -Milliseconds 100
  [W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
  Start-Sleep -Milliseconds 300
}
function Keys($text) {
  if ([W]::GetForegroundWindow() -ne $h) { throw 'Another window came in front, so nothing was typed.' }
  [System.Windows.Forms.SendKeys]::SendWait($text); Start-Sleep -Milliseconds 300
}
# How busy one processor core is with this window.
function Cpu([int]$seconds) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $p.Refresh(); $a = $p.TotalProcessorTime.TotalMilliseconds
  Start-Sleep $seconds
  $p.Refresh(); ($p.TotalProcessorTime.TotalMilliseconds - $a) / $clock.ElapsedMilliseconds * 100
}
function Memory { $p.Refresh(); $p.PrivateMemorySize64 / 1MB }
# Not every computer has these counters, and their names depend on its language.
function Gpu($counter) {
  try {
    $all = (Get-Counter "\$counter" -ErrorAction Stop).CounterSamples | Where-Object { $_.InstanceName -like "pid_$($p.Id)_*" }
    ($all | Measure-Object CookedValue -Sum).Sum
  } catch { $null }
}
$seen = @{ blood = [ordered]@{}; proven = [ordered]@{} }
function Note($which, $what, $value) {
  if ($null -eq $value) { return }
  if (-not $seen[$which].Contains($what)) { $seen[$which][$what] = New-Object Collections.ArrayList }
  $seen[$which][$what].Add([double]$value) | Out-Null
}

try {
  foreach ($round in 1..$Rounds) {
    # The one that goes first changes, so that neither always finds the computer warm.
    $order = if ($round % 2) { 'blood', 'proven' } else { 'proven', 'blood' }
    foreach ($which in $order) {
      $w = $both[$which]
      if ($round -eq 1) { Begin $w | Out-Null; Start-Sleep 1; End } # The first start reads from the disk.
      foreach ($i in 1..4) { Note $which 'window shows after, ms' (Begin $w); Start-Sleep -Milliseconds 300; End }
      Remove-Item -Recurse -Force "$here\home" -ErrorAction SilentlyContinue # No chats from before.
      Begin $w | Out-Null; Front; Start-Sleep 3
      Note $which 'memory when new, MB' (Memory)
      Note $which 'processor when idle, % of a core' (Cpu 4)
      if ($which -eq 'proven') { Click 'Folder: *'; Click 'Folder path'; Keys "$project{ENTER}" }
      Click $w.box; Keys 'Why does export fail?{ENTER}'
      if ($which -eq 'proven') { Click 'Trust and start' }
      Find 'Allow once' | Out-Null; Start-Sleep 1
      if ($round -eq 1) {
        Shot "$which-card"
        Everything | ForEach-Object { $c = $_.Current; "$($c.ControlType.ProgrammaticName -replace 'ControlType.') | $($c.IsEnabled) | $($c.Name)" } |
          Set-Content (Join-Path $Out "$which-card.txt") -Encoding UTF8
      }
      Click 'Allow once'
      Find 'All 12 tests pass now.' | Out-Null
      Click $w.again; Keys 'A long one please{ENTER}'; Start-Sleep 2
      Note $which 'processor while a reply comes, % of a core' (Cpu 6)
      Note $which 'graphics card while a reply comes, %' (Gpu 'GPU Engine(*)\Utilization Percentage')
      Note $which 'memory with a reply, MB' (Memory)
      $own = Gpu 'GPU Process Memory(*)\Dedicated Usage'
      if ($null -ne $own) { Note $which 'memory on the graphics card, MB' ($own / 1MB) }
      if ($round -eq 1) { Find '*Paragraph 60*' | Out-Null; Start-Sleep 1; Shot "$which-end" }
      End
    }
  }
} finally {
  End
  Remove-Item -Recurse -Force $here -ErrorAction SilentlyContinue
}

function Middle($list) {
  if (-not $list) { return 'not known' }
  $s = @($list | Sort-Object); $n = $s.Count
  $m = ($s[[math]::Floor(($n - 1) / 2)] + $s[[math]::Floor($n / 2)]) / 2
  "$([math]::Round($m, 1)) ($([math]::Round($s[0], 1)) to $([math]::Round($s[-1], 1)))"
}
$size = { param($n) [math]::Round((Get-Item "$Programs\$n").Length / 1MB, 1) }
$lines = @(
  "Graphics: $((Get-CimInstance Win32_VideoController).Name -join ', '). Processor: $((Get-CimInstance Win32_Processor).Name), $([Environment]::ProcessorCount) threads. Windows $([Environment]::OSVersion.Version). Screen scale $([math]::Round($scale * 100))%."
  ''
  'The middle value, and the lowest and highest.'
  ''
  '| | Blood | Rust, Proven today |', '|---|---|---|'
  "| program, MB | $(& $size 'chat.exe') | $(& $size 'proven-window.exe') |"
)
$lines += @($seen.blood.Keys | ForEach-Object { "| $_ | $(Middle $seen.blood[$_]) | $(Middle $seen.proven[$_]) |" })
$lines | Set-Content (Join-Path $Out 'results.md') -Encoding UTF8
$lines | Out-Host
if ($env:GITHUB_STEP_SUMMARY) { $lines | Add-Content $env:GITHUB_STEP_SUMMARY -Encoding UTF8 }
if (-not $Yes) { (New-Object -ComObject WScript.Shell).Popup('Done. You can use the computer again.', 10, 'Proven test', 0x1040) | Out-Null }
