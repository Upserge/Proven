# Opens each trial window, measures it, uses it like a person would, and takes pictures.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class W {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string title);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int t, bool r);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, int d, UIntPtr e);
}
'@
[W]::SetProcessDPIAware() | Out-Null
# Nothing else on the screen.
(New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 1
New-Item -ItemType Directory -Force shots | Out-Null
function Shot($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $i = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($i).CopyFromScreen(0, 0, 0, 0, $i.Size)
  $i.Save("$PWD\shots\$name.png")
}
function Click($x, $y) {
  [W]::SetCursorPos($x, $y) | Out-Null; Start-Sleep -Milliseconds 100
  [W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 300
}
function Open($exe, $arguments) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $p = if ($arguments) { Start-Process $exe $arguments -PassThru } else { Start-Process $exe -PassThru }
  # By title: a toolkit can have hidden helper windows, which Windows may report as the main one.
  while ($true) {
    $h = [W]::FindWindow([NullString]::Value, 'Proven trial')
    if ($h -ne 0 -and [W]::IsWindowVisible($h)) { break }
    if ($p.HasExited -or $clock.Elapsed.TotalSeconds -gt 30) { throw "$exe opened no window (exit $($p.ExitCode))" }
    Start-Sleep -Milliseconds 5; $p.Refresh()
  }
  $p | Add-Member window $h
  $p | Add-Member opened ([int]$clock.ElapsedMilliseconds)
  $p
}
function Cpu($p, $seconds) {
  $p.Refresh(); $a = $p.TotalProcessorTime.TotalMilliseconds; Start-Sleep $seconds; $p.Refresh()
  [math]::Round(($p.TotalProcessorTime.TotalMilliseconds - $a) / ($seconds * 10), 1)
}
$mb = { [math]::Round($args[0] / 1MB, 1) }
$rows = foreach ($exe in Get-ChildItem *.exe) {
  $n = $exe.BaseName
  $r = [ordered]@{ window = $n; 'file MB' = & $mb $exe.Length }
  try {
    $p = Open $exe.FullName; $p.Kill(); $p.WaitForExit()
    $p = Open $exe.FullName
    $r['window open ms'] = $p.opened
    Start-Sleep 5
    [W]::MoveWindow($p.window, 0, 0, 1020, 740, $true) | Out-Null
    [W]::SetForegroundWindow($p.window) | Out-Null
    Start-Sleep 2; $p.Refresh()
    $r['own memory MB'] = & $mb $p.PrivateMemorySize64
    $r['working set MB'] = & $mb $p.WorkingSet64
    $r['threads'] = $p.Threads.Count
    $r['idle CPU %'] = Cpu $p 8
    Shot "$n-1-start"
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($p.window)
    $all = $root.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition)
    $all | ForEach-Object { "$($_.Current.ControlType.ProgrammaticName) | $($_.Current.Name)" } | Set-Content "shots\$n-screen-reader.txt"
    $r['screen reader items'] = $all.Count
    foreach ($e in $all) {
      if ($e.Current.Name -eq 'Allow') { $b = $e.Current.BoundingRectangle; Click ($b.X + $b.Width / 2) ($b.Y + $b.Height / 2) }
    }
    $box = $all | Where-Object { $_.Current.ControlType.ProgrammaticName -match 'Edit|Document' } | Select-Object -Last 1
    if ($box) { $b = $box.Current.BoundingRectangle; Click ($b.X + $b.Width / 2) ($b.Y + $b.Height / 2) } else { Click 620 700 }
    [System.Windows.Forms.SendKeys]::SendWait('Hello from the keyboard')
    Start-Sleep 1; Shot "$n-2-used"
    [W]::SetCursorPos(620, 300) | Out-Null
    $p.Refresh(); $a = $p.TotalProcessorTime.TotalMilliseconds
    foreach ($i in 1..300) { [W]::mouse_event(0x800, 0, 0, 120, [UIntPtr]::Zero); Start-Sleep -Milliseconds 16 }
    $p.Refresh(); $r['CPU ms per scroll step'] = [math]::Round(($p.TotalProcessorTime.TotalMilliseconds - $a) / 300, 2)
    Shot "$n-3-scrolled"
    $r['own memory after MB'] = & $mb $p.PrivateMemorySize64
    $p.Kill(); $p.WaitForExit()
    $p = Open $exe.FullName '--stream'
    [W]::MoveWindow($p.window, 0, 0, 1020, 740, $true) | Out-Null; Start-Sleep 4
    $r['CPU % while Claude writes'] = Cpu $p 6
    Shot "$n-4-writing"
    $p.Kill()
  } catch { $r['problem'] = "$_"; Shot "$n-problem"; if ($p -and -not $p.HasExited) { $p.Kill() } }
  [pscustomobject]$r
}
$rows | ConvertTo-Json | Tee-Object shots\results.json
