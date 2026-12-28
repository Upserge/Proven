# What a person does with the real window: look, click and type. Needs $here, the folder with the program.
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
New-Item -ItemType Directory -Force shots | Out-Null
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
function Keys($text) { [System.Windows.Forms.SendKeys]::SendWait($text); Start-Sleep -Milliseconds 300 }
