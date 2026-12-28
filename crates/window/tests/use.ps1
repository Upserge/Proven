# Uses the real window on Windows the way a person would, with a stand-in for claude, and checks what
# a screen reader is told. Pictures go to the folder "shots".
param([string]$Programs = 'target/release')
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
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, int d, UIntPtr e);
}
'@
[W]::SetProcessDPIAware() | Out-Null
$here = Join-Path ($env:RUNNER_TEMP ?? $env:TEMP) "proven-window-test"
Remove-Item -Recurse -Force $here -ErrorAction Ignore
$project = New-Item -ItemType Directory "$here\project\.claude"; $project = $project.Parent.FullName
$bin = New-Item -ItemType Directory "$here\bin"
New-Item -ItemType Directory -Force shots | Out-Null
Copy-Item "$Programs/proven-window.exe", "$Programs/proven-engine.exe" $here
Copy-Item "$Programs/examples/demo-claude.exe" "$bin\claude.exe"
New-Item -ItemType Directory "$project\docs" | Out-Null
"$here\a list.txt", "$here\other.txt", "$project\docs\report.md" | ForEach-Object { 'words' | Set-Content $_ }
'{"hooks":{"Stop":["echo from the project"]}}' | Set-Content "$project\.claude\settings.json"
$env:PATH = "$bin;$env:PATH"
$env:PROVEN_HOME = "$here\home"
(New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 1

function Shot($name) {
  $i = New-Object System.Drawing.Bitmap 1020, 740
  [System.Drawing.Graphics]::FromImage($i).CopyFromScreen(0, 0, 0, 0, $i.Size)
  $i.Save("$PWD\shots\$name.png")
}
function Open-Window {
  $script:p = Start-Process "$here\proven-window.exe" -PassThru
  foreach ($i in 1..400) {
    $h = [W]::FindWindow([NullString]::Value, 'Proven')
    if ($h -ne 0 -and [W]::IsWindowVisible($h)) { break }
    if ($p.HasExited) { throw "The window ended with code $($p.ExitCode)" }
    Start-Sleep -Milliseconds 25
  }
  $script:h = $h
  [W]::MoveWindow($h, 0, 0, 1020, 700, $true) | Out-Null
  [W]::SetForegroundWindow($h) | Out-Null
  $script:root = [System.Windows.Automation.AutomationElement]::FromHandle($h)
}
function Everything { $root.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition) }
# Waits until something with this text is there, and for a button, until it can be pressed.
function Find($text) {
  foreach ($i in 1..60) {
    foreach ($e in Everything) {
      if ($e.Current.Name -like $text -and $e.Current.IsEnabled) { return $e }
    }
    Start-Sleep -Milliseconds 250
  }
  Shot 'missing'
  Everything | ForEach-Object { "$($_.Current.ControlType.ProgrammaticName) | $($_.Current.IsEnabled) | $($_.Current.Name)" } | Out-Host
  throw "Not found: $text"
}
function Click($text) {
  $b = (Find $text).Current.BoundingRectangle
  [W]::SetCursorPos($b.X + $b.Width / 2, $b.Y + $b.Height / 2) | Out-Null; Start-Sleep -Milliseconds 100
  [W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
  Start-Sleep -Milliseconds 300
}
# Waits until the terminal shows this.
function Says($text, $field = 'Terminal') {
  foreach ($i in 1..60) {
    $t = Everything | Where-Object { $_.Current.Name -eq $field -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Edit } | Select-Object -First 1
    $said = if ($t) { $t.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value }
    if ($said -like $text) { return }
    Start-Sleep -Milliseconds 250
  }
  Shot 'missing'; throw "Line $($MyInvocation.ScriptLineNumber): '$field' does not show ${text}: $said"
}
# Waits until the middle of the panel has this colour, or no longer has it.
function Colour($hex, [bool]$there = $true) {
  $i = New-Object System.Drawing.Bitmap 1, 1
  foreach ($n in 1..80) {
    [System.Drawing.Graphics]::FromImage($i).CopyFromScreen(860, 400, 0, 0, $i.Size)
    if (($i.GetPixel(0, 0).Name -eq "ff$hex") -eq $there) { return }
    Start-Sleep -Milliseconds 250
  }
  Shot 'missing'; $keys = [System.Windows.Automation.AutomationElement]::FocusedElement.Current.Name
  throw "Line $($MyInvocation.ScriptLineNumber): the panel shows $($i.GetPixel(0, 0).Name), and the keys go to '$keys'"
}
function Keys($text) { [System.Windows.Forms.SendKeys]::SendWait($text); Start-Sleep -Milliseconds 300 }

try {
  Open-Window
  Click 'Folder: *'; Click 'Folder path'; Keys "$project{ENTER}"
  Click 'Message'; Keys 'Why does export fail?'; Shot '1-new'
  Keys '{ENTER}'
  Find '*echo from the project*' | Out-Null; Shot '2-trust'
  Click 'Trust and start'
  Find 'Allow once' | Out-Null; Shot '3-card'
  Find '*cargo test export*' | Out-Null
  Click 'Allow once'
  Find 'All 12 tests pass now.' | Out-Null; Shot '4-allowed'

  # Files: chosen, copied, a copied picture, and one named after "@".
  Click 'Add files'; Start-Sleep 2; Keys "$here\a list.txt{ENTER}"
  Find 'File: a list.txt' | Out-Null
  $files = New-Object System.Collections.Specialized.StringCollection
  $files.Add("$here\other.txt") | Out-Null
  [System.Windows.Forms.Clipboard]::SetFileDropList($files); Keys '^v'
  Find 'File: other.txt' | Out-Null
  [System.Windows.Forms.Clipboard]::SetImage((New-Object System.Drawing.Bitmap 40, 30)); Keys '^v'
  Find 'File: Pasted picture' | Out-Null
  Click 'Remove other.txt'
  Keys 'A long one please, like @rep'
  Find 'docs/report.md' | Out-Null; Shot '17-files'
  Keys '{ENTER}{ENTER}'
  Find '*Paragraph 60*' | Out-Null; Shot '5-long'

  # What Claude changed, line by line. It is saved with the chat.
  Click 'Message'; Keys 'Now edit it{ENTER}'
  Find 'I changed two files.' | Out-Null
  Click 'Changes: *'
  Find 'New 12: *File::create*' | Out-Null; Shot '18-changes'
  Click 'tests.rs, docs*'
  Find 'New 1: #?test?' | Out-Null; Shot '19-new-file'
  Click 'Close'
  Click 'Message'; Keys 'Another long one{ENTER}'; Start-Sleep 2

  # The files of the folder: one is found, edited and saved, and a change by another program is not lost.
  Click 'Files'
  Click 'Folder: docs'; Find 'docs/report.md' | Out-Null; Shot '28-files'
  Click 'Find a file'; Keys 'repo'; Click 'docs/report.md'
  Click 'Text of report.md'; Keys '^{END}'; Keys 'typed here'
  foreach ($i in 1..40) { if ((Get-Content "$project\docs\report.md" -Raw) -eq "words`r`ntyped here") { break }; Start-Sleep -Milliseconds 250 }
  if ((Get-Content "$project\docs\report.md" -Raw) -ne "words`r`ntyped here") { throw 'The edit is not saved as it should be' }
  'from elsewhere' | Set-Content "$project\docs\report.md"; Keys ' and more'
  Find 'This file was changed by something else*' | Out-Null; Shot '29-changed-elsewhere'
  if ((Get-Content "$project\docs\report.md") -ne 'from elsewhere') { throw 'The other version is lost' }
  Click 'Discard my edits'
  Click 'More for report.md'; Click 'Add to message'
  Find 'File: report.md' | Out-Null; Click 'Remove report.md'
  Click 'Close the panel'

  # A shell in the folder. It is in front for the keys as soon as it opens.
  Keys '^`'; Says '*PS ?:*'
  Keys "'ab' * 3; ls docs -Name{ENTER}"; Says '*ababab*report.md*'; Shot '30-terminal'
  Keys 'exit{ENTER}'; Find 'The terminal has ended.' | Out-Null
  Keys '{ENTER}'; Says '*PS ?:*'
  Keys '^`'; Find 'Terminal' | Out-Null
  if (Everything | Where-Object { $_.Current.Name -eq 'Close the panel' }) { throw 'The panel is still open' }

  # A page from a server on this computer. It makes way for a menu, and the keys of the window work in it.
  $site = New-Item -ItemType Directory "$here\site"
  '<title>Small page</title><body style="background:#336699;color:white" onkeydown="this.style.background=String.fromCharCode(35)+993366">A page' | Set-Content "$site\index.html"
  $server = Start-Process python -ArgumentList '-m', 'http.server', '8123', '--bind', '127.0.0.1', '--directory', "`"$site`"" -PassThru -WindowStyle Hidden
  foreach ($i in 1..60) { try { Invoke-WebRequest http://127.0.0.1:8123 -UseBasicParsing | Out-Null; break } catch { Start-Sleep -Milliseconds 250 } }
  Keys '^+b'; Keys 'file:///C:/{ENTER}'; Find 'Only addresses that begin with*' | Out-Null
  Keys '^alocalhost:8123{ENTER}'; Colour '336699'; Shot '31-browser'
  Click 'Address'; Keys '^ahello{ENTER}'; Find 'Type an address*' | Out-Null; Colour '336699'; Keys '{ESC}'
  # An address that was not finished makes way for that of the page when the person goes on.
  Click 'Address'; Keys '^aother.example'; Click 'Load again'; Start-Sleep 1; Says 'http://localhost:8123*' 'Address'
  Click 'Files'; Colour '336699' $false
  Click 'Browser'; Colour '336699'
  Click 'Chat: *'; Colour '336699' $false; Shot '32-menu-over-page'; Keys '{ESC}'; Colour '336699'
  [W]::SetCursorPos(860, 400) | Out-Null
  [W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep 1
  # The keys are for the page, also after another program was in front, until the person presses something else.
  $other = Start-Process notepad -PassThru; Start-Sleep 3; $other.Refresh()
  [W]::MoveWindow($other.MainWindowHandle, 0, 0, 300, 200, $true) | Out-Null
  [W]::SetForegroundWindow($h) | Out-Null; Start-Sleep 1
  Keys 'a'; Colour '993366'
  [W]::SetForegroundWindow($other.MainWindowHandle) | Out-Null; Start-Sleep 1
  Click 'Message'; Start-Sleep 1; Keys 'typed after another program'; Find 'Send' | Out-Null; Shot '33-after-other'; Keys '^a{DEL}'
  $other.Kill()
  [W]::SetCursorPos(860, 400) | Out-Null
  [W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep 1
  Keys '^+b'; Colour '993366' $false; Find 'Browser' | Out-Null
  Click 'Message'; Keys 'typed after the page'; Find 'Send' | Out-Null; Shot '34-after-page'; Keys '^a{DEL}'
  Stop-Process $server

  # The chat outlives the window.
  $p.Refresh()
  "Memory of the window: $([math]::Round($p.PrivateMemorySize64 / 1MB, 1)) MB"
  $p.Kill(); $p.WaitForExit()
  Open-Window
  Click 'Why does export fail*'
  Find '*Paragraph 60*' | Out-Null; Shot '6-reopened'
  Find 'Changes: *' | Out-Null
  Click 'Stop everything'
  Find 'Resume' | Out-Null
  Find 'Everything is stopped*' | Out-Null; Shot '7-stopped'
  if (Get-Process claude -ErrorAction Ignore) { throw 'claude is still running after "Stop everything"' }

  # Saved chats: found by a word in a reply, renamed and deleted.
  Start-Sleep 1; Click 'Resume'
  Keys '^k'; Find 'Search chats' | Out-Null; Keys 'safari'
  Find '*Before*After*' | Out-Null; Shot '8-found'
  Keys '{ENTER}'
  Click 'Chat: *'; Click 'Rename'; Keys 'A better name{ENTER}'
  Find 'A better name, project' | Out-Null

  # Shared notes: two wait, because the chat read the web. One is shared, one is deleted.
  Click 'Message'; Keys 'remember from the web: Safari needs a longer wait: The dialog stays open{ENTER}'
  Click '2 notes to approve'
  Find 'The note' | Out-Null; Start-Sleep 1; Shot '10-notes'
  Click 'Share'
  Find '1 note to approve' | Out-Null
  Find 'Safari needs a longer wait' | Out-Null; Shot '11-shared'
  Click 'Delete'; Shot '12-delete-note'
  Click 'Delete for good'
  Click 'Write a note'; Keys 'We release on Tuesdays'
  Click 'Save and share'
  Find 'We release on Tuesdays' | Out-Null; Start-Sleep 1; Shot '13-written'
  if (Everything | Where-Object { $_.Current.Name -like '*to approve*' }) { throw 'The deleted note still waits' }
  Click 'A better name, project*'
  Click 'Chat: *'; Click 'Delete'; Shot '9-delete'
  Click 'Cancel'

  # Another model, a pinned chat, the dark look and the shortcuts. The window remembers its look.
  Keys '^+i'; Click 'Haiku'
  Find 'Model: Haiku*' | Out-Null
  Keys '^+e'; Click 'High'; Find 'Model: Haiku, High' | Out-Null
  Click 'Conversation: *'; Find 'Weekly limit: 12% used*' | Out-Null; Shot '20-usage'; Keys '{ESC}'
  Click 'Chat: *'; Click 'Pin'
  Find 'Pinned' | Out-Null; Shot '14-pinned'
  Click 'Settings'; Click 'Appearance: Dark'; Click 'Theme: Forest'; Shot '15-dark'; Click 'Keyboard shortcuts'
  Keys '^n'; Find 'Model: Default model' | Out-Null; Shot '16-dark-new'
  $kept = Get-Content "$here\home\window.json" -Raw | ConvertFrom-Json
  if ($kept.look -ne 'dark' -or $kept.theme -ne 'forest') { throw 'The look is not kept' }

  # A plan is approved before Claude begins. A new chat in the same folder begins in the same mode.
  Find 'Permission mode: Manual' | Out-Null
  Keys '^+m'; Find 'Accept edits' | Out-Null; Shot '17-modes'; Click 'Plan'
  Find 'Permission mode: Plan' | Out-Null
  Click 'Message'; Keys 'Fix the export{ENTER}'
  Find '*Add a test that exports*' | Out-Null; Shot '18-plan'
  Click 'Begin, accept edits'
  Find '*in the mode acceptEdits*' | Out-Null
  Find 'Permission mode: Accept edits' | Out-Null; Shot '19-begun'
  Keys '^n'; Find 'Permission mode: Plan' | Out-Null

  # Every step open, only what changed files, and back.
  Click 'A better name, project*'
  Keys '^o'; Start-Sleep 1; Shot '21-everything'
  Keys '^o'; Start-Sleep 1; Shot '22-answers'
  Keys '^o'

  # A window of its own, with only that chat. The other one stays.
  Click 'Chat: *'; Click 'Open in new window'
  foreach ($i in 1..60) { $own = [W]::FindWindow([NullString]::Value, 'A better name'); if ($own -ne 0) { break }; Start-Sleep -Milliseconds 250 }
  if ($own -eq 0) { throw 'The chat has no window of its own' }
  $main = $root
  $root = [System.Windows.Automation.AutomationElement]::FromHandle($own)
  Find 'Message' | Out-Null; Start-Sleep 1; Shot '26-own-window'
  if (Everything | Where-Object { $_.Current.Name -eq 'New chat' }) { throw 'Its own window has the list of chats' }
  # Over the other one, which has to notice the mouse again afterwards.
  [W]::MoveWindow($own, 0, 0, 760, 700, $true) | Out-Null
  Click 'Message'; Keys 'typed here'
  $root.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
  Start-Sleep 1
  $root = $main; [W]::SetForegroundWindow($h) | Out-Null
  if ([W]::FindWindow([NullString]::Value, 'A better name') -ne 0) { throw 'Its own window is still open' }
  if ($p.HasExited) { throw 'The main window closed too' }
  if ((Find 'Message').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ne 'typed here') { throw 'What was typed is lost' }
  Click 'Message'; Keys '^a{BACKSPACE}'

  # Another chat next to it, with a press while Alt is held.
  [W]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero); Click 'Fix the export, project*'; [W]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
  Find 'Close Fix the export' | Out-Null; Start-Sleep 1; Shot '27-split'
  if (@(Everything | Where-Object { $_.Current.Name -eq 'Message' -and -not $_.Current.IsOffscreen }).Count -ne 2) { throw 'There are not two chats' }
  Find 'Close A better name' | Out-Null
  Keys '^\'; Start-Sleep 1
  if (Everything | Where-Object { $_.Current.Name -like 'Close *' }) { throw 'The split view is still there' }
  Find 'Chat: A better name' | Out-Null

  # A section of its own, and out of it. Archived and back.
  Click 'Chat: *'; Click 'Move to section'; Keys 'Work{ENTER}'
  Find 'Section: Work' | Out-Null; Shot '23-section'
  Click 'Chat: *'; Click 'Unpin'
  Click 'Chat: *'; Click 'Archive'
  Start-Sleep 1
  if (Everything | Where-Object { $_.Current.Name -like 'A better name, *' }) { throw 'The archived chat is still listed' }
  Click 'Group and sort'; Click 'Show archived chats'
  Find 'A better name, project*' | Out-Null
  Click 'Group and sort'; Click 'Select chats'
  Click 'A better name, project*'; Find '1 chat' | Out-Null; Shot '24-select'
  Click 'Cancel'
  Click 'A better name, project*'
  Click 'Chat: *'; Click 'Unarchive'

  # Claude is done while another window is in front.
  Click 'Message'; Keys 'long{ENTER}'
  $other = Start-Process notepad -PassThru
  $named = 'HKCU:\Software\Classes\AppUserModelId\Proven'
  Remove-Item $named -ErrorAction Ignore
  foreach ($i in 1..60) { if (Test-Path $named) { break }; Start-Sleep 1 }
  Start-Sleep 1; Shot '25-notified'
  $other.Kill()
  if (-not (Test-Path $named)) { throw 'No notification was made' }
  # Only the older PowerShell can ask Windows which notifications it keeps.
  function Kept {
    $ask = '[Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,ContentType=WindowsRuntime] | Out-Null; ' +
      '@([Windows.UI.Notifications.ToastNotificationManager]::History.GetHistory("Proven") | Where-Object { $_.Content.GetXml() -like "*A better name*" }).Count'
    [int](powershell.exe -NoProfile -Command $ask)
  }
  if ((Kept) -ne 1) { throw "Windows keeps $(Kept) notifications, not 1" }

  $picture = Get-ChildItem "$here\home\pictures"
  if ($picture.Count -ne 1) { throw "There are $($picture.Count) pasted pictures" }
  Click 'A better name, project*'
  Click 'Chat: *'; Click 'Delete'
  Click 'Delete for good'
  Start-Sleep 2
  if (Everything | Where-Object { $_.Current.Name -like 'A better name*' }) { Shot 'missing'; throw 'The chat is still there' }
  if (Get-ChildItem "$here\home\pictures") { throw 'The pasted picture is still there' }
  if ((Kept) -ne 0) { throw 'The notification about the deleted chat is still there' }
  'The window works.'
} finally {
  if ($other -and -not $other.HasExited) { $other.Kill() }
  if ($server -and -not $server.HasExited) { $server.Kill() }
  if ($p -and -not $p.HasExited) { $p.Kill() }
  Get-Process proven-engine -ErrorAction Ignore | Where-Object Path -Like "$here*" | Stop-Process -Force
}
