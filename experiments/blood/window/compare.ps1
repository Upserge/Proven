# Uses this window and the present one on Windows in the same way, and measures both. Pictures go to "shots".
param([string]$Blood = 'experiments/blood/chat.exe', [string]$Programs = 'target/release')
$ErrorActionPreference = 'Stop'
$here = Join-Path ($env:RUNNER_TEMP ?? $env:TEMP) 'proven-compare'
Remove-Item -Recurse -Force $here -ErrorAction Ignore
$project = (New-Item -ItemType Directory "$here\checkout-app").FullName
$bin = New-Item -ItemType Directory "$here\bin"
Copy-Item "$Programs/proven-window.exe", "$Programs/proven-engine.exe", $Blood $here
Copy-Item "$Programs/examples/demo-claude.exe" "$bin\claude.exe"
$env:PATH = "$bin;$env:PATH"
$env:PROVEN_HOME = "$here\home"
. $PSScriptRoot/../../../crates/window/tests/hands.ps1

$both = @{
  blood  = @{ exe = "$here\chat.exe"; args = @("$bin\claude.exe", 'checkout-app'); title = 'Proven in Blood'; box = 'Ask Claude anything'; again = 'Reply to Claude' }
  proven = @{ exe = "$here\proven-window.exe"; args = @(); title = 'Proven'; box = 'Message'; again = 'Message' }
}
function Begin($w) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $script:p = if ($w.args) { Start-Process $w.exe -ArgumentList $w.args -PassThru -WorkingDirectory $project } else { Start-Process $w.exe -PassThru -WorkingDirectory $project }
  do {
    if ($p.HasExited) { throw "$($w.title) ended with code $($p.ExitCode)" }
    if ($clock.Elapsed.TotalSeconds -gt 20) { Shot 'missing'; throw "$($w.title) does not show" }
    Start-Sleep -Milliseconds 2
    $script:h = [W]::FindWindow([NullString]::Value, $w.title)
  } until ($h -ne 0 -and [W]::IsWindowVisible($h))
  $clock.ElapsedMilliseconds
}
function Front {
  [W]::MoveWindow($h, 0, 0, 1020, 700, $true) | Out-Null
  [W]::SetForegroundWindow($h) | Out-Null
  $script:root = [System.Windows.Automation.AutomationElement]::FromHandle($h)
}
function End {
  $p.Kill(); $p.WaitForExit()
  Get-Process proven-engine, claude -ErrorAction Ignore | Stop-Process -Force
  Start-Sleep -Milliseconds 500
}
function MB($name) {
  $all = Get-Process $name -ErrorAction Ignore
  if ($all) { [math]::Round(($all | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB, 1) } else { 0 }
}
function Cpu([int]$seconds) {
  $p.Refresh(); $a = $p.TotalProcessorTime.TotalMilliseconds
  Start-Sleep $seconds
  $p.Refresh(); [math]::Round(($p.TotalProcessorTime.TotalMilliseconds - $a) / $seconds / 10, 1)
}
function Tree($to) {
  Everything | ForEach-Object {
    $c = $_.Current
    "$($c.ControlType.ProgrammaticName -replace 'ControlType.') | $(if ($c.IsEnabled) { 'on' } else { 'off' }) | $($c.Name)"
  } | Set-Content "shots\$to.txt"
}

$found = [ordered]@{}
foreach ($which in 'blood', 'proven') {
  $w = $both[$which]; $n = [ordered]@{}
  $n['program, MB'] = [math]::Round((Get-Item $w.exe).Length / 1MB, 1)
  $times = foreach ($i in 1..6) { Begin $w; Start-Sleep -Milliseconds 300; End }
  $n['window shows after, ms'] = ($times | Select-Object -Skip 1 | Sort-Object)[2]

  Begin $w | Out-Null; Front; Start-Sleep 3
  $n['memory when new, MB'] = MB $p.ProcessName
  $n['processor when idle, %'] = Cpu 5
  if ($which -eq 'proven') { Click 'Folder: *'; Click 'Folder path'; Keys "$project{ENTER}" }
  Click $w.box; Keys 'Why does export fail?{ENTER}'
  if ($which -eq 'proven') {
    foreach ($i in 1..12) { # It asks about a new folder only if there is something to trust in it.
      if (Everything | Where-Object { $_.Current.Name -eq 'Trust and start' }) { Click 'Trust and start'; break }
      if (Everything | Where-Object { $_.Current.Name -eq 'Allow once' }) { break }
      Start-Sleep -Milliseconds 250
    }
  }
  Find 'Allow once' | Out-Null; Start-Sleep 1
  Shot "$which-card"; Tree "$which-card"
  $n['the keys go to'] = [System.Windows.Automation.AutomationElement]::FocusedElement.Current.Name
  Keys '{ENTER}'; Start-Sleep -Milliseconds 300
  Find 'Allow once' | Out-Null # Enter must not have allowed it.
  Click 'Allow once'
  Find 'All 12 tests pass now.' | Out-Null; Shot "$which-allowed"
  Click $w.again; Keys 'A long one please{ENTER}'; Start-Sleep 2
  $n['processor while a reply comes, %'] = Cpu 8
  Shot "$which-long"
  Find '*Paragraph 60*' | Out-Null; Start-Sleep 2; Shot "$which-end"; Tree "$which-end"
  $n['memory after a long reply, MB'] = MB $p.ProcessName
  $n['memory of the engine, MB'] = if ($which -eq 'proven') { MB 'proven-engine' } else { 0 }
  End
  $found[$which] = $n
}
$lines = @('| | Blood | Proven today |', '|---|---|---|') + @($found.blood.Keys | ForEach-Object { "| $_ | $($found.blood[$_]) | $($found.proven[$_]) |" })
$lines | Out-Host
if ($env:GITHUB_STEP_SUMMARY) { $lines | Add-Content $env:GITHUB_STEP_SUMMARY }
foreach ($which in 'blood', 'proven') {
  "What a screen reader is told while $which asks:"; Get-Content "shots\$which-card.txt"
}
