<#
.SYNOPSIS
  Whether the page still gets the mouse after Renegade's window was hidden: minimized and
  restored, then covered by another window and uncovered. Sends no input: it moves windows and
  asks Windows which window a point of the page belongs to.

.DESCRIPTION
  While the shell is hidden, Chromium moves the shell's input window (Chrome_RenderWidgetHostHWND,
  as big as the window) out of Renegade's window, and back in when the shell shows again, on top
  of the tab's window. The engine then puts the tab back on top (S6, "The shell's input window").
  Without that, the page still shows, but its clicks and wheel go to the shell.

  Renegade's window stays above every other window for the 20 seconds the check takes, so that
  the point is on it whatever else is open.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tests\platform\tab-input.ps1
#>
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\debug\renegade.exe'),
  [string]$Out = (Join-Path $env:TEMP 'renegade-tab-input')
)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
if (Test-Path $Out) { Remove-Item -Recurse -Force $Out }
Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies System.Windows.Forms @'
using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;
public static class TabInput {
  // GUID_CONSOLE_DISPLAY_STATE: 0 off, 1 on, 2 dimmed; -1 if Windows said nothing. Windows sends
  // the current value as soon as a window registers for it.
  class Display : NativeWindow {
    [DllImport("user32.dll")] static extern IntPtr RegisterPowerSettingNotification(IntPtr h, ref Guid g, int flags);
    [DllImport("user32.dll")] static extern bool UnregisterPowerSettingNotification(IntPtr h);
    [StructLayout(LayoutKind.Sequential)] struct Setting { public Guid Id; public int Length; public int Data; }
    public int State = -1;
    protected override void WndProc(ref Message m) {
      if (m.Msg == 0x218 && (int)m.WParam == 0x8013) State = Marshal.PtrToStructure<Setting>(m.LParam).Data;  // WM_POWERBROADCAST, PBT_POWERSETTINGCHANGE
      base.WndProc(ref m);
    }
    public static int Get() {
      var w = new Display(); w.CreateHandle(new CreateParams());
      var g = new Guid("6FE69556-704A-47A0-8F24-C28D936FDA47");
      IntPtr reg = RegisterPowerSettingNotification(w.Handle, ref g, 0);
      var end = DateTime.Now.AddSeconds(2);
      while (w.State < 0 && DateTime.Now < end) { Application.DoEvents(); System.Threading.Thread.Sleep(20); }
      UnregisterPowerSettingNotification(reg); w.DestroyHandle();
      return w.State;
    }
  }
  public static int DisplayState() { return Display.Get(); }

  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int hh, uint f);

  public static IntPtr Find(int pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      var t = new StringBuilder(64); GetWindowText(h, t, 64);
      if (p == pid && IsWindowVisible(h) && t.ToString() == "Renegade") { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }

  // The class of the window directly inside `top` that gets the mouse at two thirds of the
  // client width, half its height: in the page, right of the sidebar.
  public static string Under(IntPtr top) {
    RECT c; GetClientRect(top, out c);
    var p = new POINT { X = c.R * 2 / 3, Y = c.B / 2 };
    ClientToScreen(top, ref p);
    IntPtr h = WindowFromPoint(p);
    if (h == top) return "Renegade's window itself: no page there, the shell has laid none out";
    while (h != IntPtr.Zero && GetParent(h) != top) h = GetParent(h);
    if (h == IntPtr.Zero) return "(a window that is not Renegade's)";
    var s = new StringBuilder(128); GetClassName(h, s, 128);
    return s.ToString();
  }
}
'@

function Wait-Ms([int]$ms) {
  $end = (Get-Date).AddMilliseconds($ms)
  while ((Get-Date) -lt $end) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 50 }
}

$failed = 0
function Test-Page([string]$after) {
  # A tab's own window is a Chrome_WidgetWin_*; the shell's input window would be Chrome_RenderWidgetHostHWND.
  $class = [TabInput]::Under($w)
  $ok = $class -like 'Chrome_WidgetWin_*'
  if (-not $ok) { $script:failed++ }
  Write-Host ("{0} {1}: the mouse goes to {2}" -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $after, $class)
}

# While the display is off (and while the screen is locked), Chromium treats every window as
# hidden: the shell lays out no page, so "at start" would fail for that alone (S6).
if ([TabInput]::DisplayState() -eq 0) {
  Write-Host 'Not run: the display is off, and Chromium hides every window then. Run it with the display on.'
  exit 2
}

$p = Start-Process -FilePath $Exe -PassThru -ArgumentList "--profile=`"$(Join-Path $Out 'profile')`""
$deadline = (Get-Date).AddSeconds(30)
while (($w = [TabInput]::Find($p.Id)) -eq [IntPtr]::Zero) {
  if ((Get-Date) -gt $deadline) { throw 'Renegade showed no window within 30 s' }
  Start-Sleep -Milliseconds 200
}
# Always on top while the check runs (HWND_TOPMOST; SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE).
[void][TabInput]::SetWindowPos($w, [IntPtr](-1), 0, 0, 0, 0, 0x0013)
Wait-Ms 5000
Test-Page 'at start'

[void][TabInput]::ShowWindow($w, 7)  # SW_SHOWMINNOACTIVE
Wait-Ms 3000
[void][TabInput]::ShowWindow($w, 4)  # SW_SHOWNOACTIVATE: restores it
Wait-Ms 3000
Test-Page 'after minimize and restore'

$r = New-Object TabInput+RECT
[void][TabInput]::GetWindowRect($w, [ref]$r)
$cover = New-Object Windows.Forms.Form
$cover.StartPosition = 'Manual'; $cover.ShowInTaskbar = $false; $cover.Text = 'Covering Renegade for a moment'
$cover.Bounds = New-Object Drawing.Rectangle(($r.L - 20), ($r.T - 20), ($r.R - $r.L + 40), ($r.B - $r.T + 40))
$cover.Show()
# Above Renegade's window, the last one made topmost, activating nothing.
[void][TabInput]::SetWindowPos($cover.Handle, [IntPtr](-1), 0, 0, 0, 0, 0x0013)
Wait-Ms 6000
$cover.Close(); $cover.Dispose()
Wait-Ms 3000
Test-Page 'after being covered and uncovered'

[void]$p.CloseMainWindow()
if (-not $p.WaitForExit(20000)) { Stop-Process -Id $p.Id -Force }
Start-Sleep -Seconds 2
Remove-Item -Recurse -Force $Out -ErrorAction SilentlyContinue
if ($failed) { Write-Host "$failed of 3 checks failed"; exit 1 }
Write-Host 'All 3 checks passed'
