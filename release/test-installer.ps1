# Installs, updates and uninstalls the way a person would. $Before has version 0.0.1, which looks for releases at
# http://127.0.0.1:8124/, where this offers the programs in $Programs.
param([string]$Before, [string]$Programs = 'target/release')
$ErrorActionPreference = 'Stop'
$folder = "$env:LOCALAPPDATA\Programs\Proven"
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{6E0C0E0B-5C0B-4F0C-9C39-3D1F7B1A9B52}_is1'
$link = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Proven.lnk"
if (Test-Path $folder) { throw 'Proven is installed here. This test would remove it.' }
$work = Join-Path ($env:RUNNER_TEMP ?? $env:TEMP) 'proven-installer-test'
Remove-Item -Recurse -Force $work -ErrorAction Ignore
$env:PROVEN_HOME = "$work\home"
& $PSScriptRoot/installer.ps1 -Programs $Before -Out "$work/first" -Version 0.0.1 | Out-Null
& $PSScriptRoot/installer.ps1 -Programs $Programs -Out "$work/next" | Out-Null
$version = (Get-Content "$work/next/update.json" -Raw | ConvertFrom-Json).version
$here = $folder
. $PSScriptRoot/../crates/window/tests/hands.ps1

function Setup($file, $log) {
  $s = Start-Process $file -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$work\$log.log`"" -PassThru -Wait
  $s.ExitCode
}
function Same($a, $b) { (Get-FileHash $a).Hash -eq (Get-FileHash $b).Hash }
function Running($name) { @(Get-Process $name -ErrorAction Ignore | Where-Object Path -Like "$folder*") }

try {
  if (Setup "$work\first\Proven-Setup.exe" 'install') { throw 'It was not installed' }
  if (-not (Test-Path $link)) { throw 'It is not in the Start menu' }
  if ((Get-ItemProperty $entry).DisplayVersion -ne '0.0.1') { throw 'Windows does not list it' }

  # Cut off between two renames, it finishes when it runs again. That is asked for while it works, and not after.
  Move-Item "$folder\proven-window.exe" "$folder\proven-window.exe.1.old"
  $s = Start-Process "$work\first\Proven-Setup.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -PassThru
  $once = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce'
  $asked = $false
  while (-not $s.HasExited) { if ((Get-ItemProperty $once -ErrorAction Ignore).ProvenSetup -like "*$work\first\Proven-Setup.exe*") { $asked = $true }; Start-Sleep -Milliseconds 5 }
  if (-not $asked) { throw 'It would not run again after it was cut off' }
  if ((Get-ItemProperty $once -ErrorAction Ignore).ProvenSetup) { throw 'It would run again for no reason' }
  if (-not (Same "$folder\proven-window.exe" "$Before\proven-window.exe")) { throw 'It was not repaired' }

  # A download that is not the announced one changes nothing, and the window says so.
  $damaged = New-Item -ItemType Directory "$work\web"
  Copy-Item "$work\next\*" $damaged
  $bytes = [IO.File]::ReadAllBytes("$damaged\Proven-Setup.exe"); $bytes[5000] = $bytes[5000] -bxor 1
  [IO.File]::WriteAllBytes("$damaged\Proven-Setup.exe", $bytes)
  $server = Start-Process python -ArgumentList '-m', 'http.server', '8124', '--bind', '127.0.0.1', '--directory', "`"$damaged`"" -PassThru -WindowStyle Hidden
  foreach ($i in 1..60) { try { Invoke-WebRequest http://127.0.0.1:8124/update.json -UseBasicParsing | Out-Null; break } catch { Start-Sleep -Milliseconds 250 } }
  Open-Window
  Click 'Settings'; Find 'The update did not work. The download is damaged*' | Out-Null; Shot '40-update-failed'
  if ((Get-Content "$folder\installed-version.txt") -ne '0.0.1') { throw 'A damaged update was installed' }

  # The right one is installed while the window and the background process run.
  Copy-Item "$work\next\Proven-Setup.exe" $damaged -Force
  $engine = (Running 'proven-engine').Id
  Click 'Look for updates'
  Find "Version $version is installed" | Out-Null; Shot '41-update-ready'
  if ($p.HasExited -or -not (Get-Process -Id $engine -ErrorAction Ignore)) { throw 'The update ended something' }
  if ((Get-ItemProperty $entry).DisplayVersion -ne $version) { throw 'Windows does not list the new version' }
  if (-not (Same "$folder\proven-window.exe" "$Programs\proven-window.exe")) { throw 'The window was not replaced' }
  # The window ignores a press in the first moment after it offers this, because it may be meant for something else.
  Start-Sleep 1; Click 'Restart to update'
  if (-not $p.WaitForExit(15000)) {
    Shot '41-still-open'; Everything | ForEach-Object { $_.Current.Name } | Out-Host
    throw 'The earlier window is still open'
  }
  foreach ($i in 1..60) { $new = Running 'proven-window'; if ($new.Count -eq 1 -and $new[0].MainWindowHandle -ne 0) { break }; Start-Sleep -Milliseconds 250 }
  if ($new.Count -ne 1) { throw 'The new window did not open' }
  $p = $new[0]; $h = $p.MainWindowHandle
  $root = [System.Windows.Automation.AutomationElement]::FromHandle($h)
  Find 'Message' | Out-Null
  foreach ($i in 1..60) { if (-not (Test-Path "$folder\*.old")) { break }; Start-Sleep -Milliseconds 250 }
  Shot '42-updated'
  if (Get-Process -Id $engine -ErrorAction Ignore) { throw 'The earlier background process still runs' }
  if ((Running 'proven-engine').Count -ne 1) { throw 'There is no new background process' }
  if (Test-Path "$folder\*.old") { throw 'The earlier programs are still there' }
  if (Everything | Where-Object { $_.Current.Name -eq 'Restart to update' }) { throw 'It wants to update again' }

  # The background process ends with the app. What the person saved stays.
  if ((Setup "$folder\unins000.exe" 'uninstall-open') -eq 0) { throw 'It was uninstalled while a window was open' }
  if (-not (Test-Path "$folder\proven-window.exe")) { throw 'Half of it was uninstalled' }
  $p.Kill(); $p.WaitForExit()
  Set-ItemProperty $once ProvenSetup "`"$work\next\Proven-Setup.exe`" /VERYSILENT"
  if ((Running 'proven-engine').Count -ne 1) { throw 'The background process has gone too early for this test' }
  if (Setup "$folder\unins000.exe" 'uninstall') { throw 'It was not uninstalled' }
  if ((Get-ItemProperty $once).ProvenSetup) { throw 'It would come back at the next sign-in' }
  foreach ($i in 1..40) { if (-not (Test-Path $folder)) { break }; Start-Sleep -Milliseconds 250 }
  foreach ($left in $folder, $link, $entry) { if (Test-Path $left) { Get-ChildItem $left | Out-Host; throw "Left behind: $left" } }
  if (-not (Test-Path "$env:PROVEN_HOME\window.json") -and -not (Test-Path "$env:PROVEN_HOME\lock")) { throw 'What the person saved is gone' }
  'The installer works.'
} catch {
  Get-ChildItem "$work\*.log", "$env:PROVEN_HOME\update\*.log" -ErrorAction Ignore | ForEach-Object { "== $_"; Get-Content $_ -Tail 60 } | Out-Host
  throw
} finally {
  if ($server -and -not $server.HasExited) { $server.Kill() }
  Running 'proven-window' | Stop-Process -Force
  Running 'proven-engine' | Stop-Process -Force
}
