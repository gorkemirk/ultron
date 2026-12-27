<#
.SYNOPSIS
  Checks the overlay on the real desktop: placement, styles, transparency, click-through,
  screenshot exclusion, focus, hiding under full-screen apps, and every connected monitor.

.DESCRIPTION
  Needs an Ultron with the control channel (a debug build, or a release build started with
  --dev-ctl). Starts the given exe if none is running.

  The script is careful with a desktop that is in use:
  - By default it sends no mouse or keyboard input. It asks Windows which window a click would
    land on, and posts the click messages straight to the orb's hit window.
  - A checkerboard "backdrop" window is put under the stage, so the screenshots it takes contain
    only its own test windows, never the user's other windows.
  - While a full-screen app (a game) is in front, it first checks that Ultron hides, and then
    runs the visual checks on another monitor, away from that app.

  -RealInput additionally sends two real mouse clicks (and puts the cursor back). It is refused
  while a full-screen app is in front. Works in Windows PowerShell 5.1.

.OUTPUTS
  One line per check, then PASS or FAIL. Exit code 0 only if every check passed.
  Screenshots are written to -OutDir.
#>
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\debug\ultron.exe'),
  [string]$OutDir = (Join-Path $env:TEMP 'ultron-overlay-check'),
  # Extra arguments for the exe when this script has to start it (for example --dev-ctl).
  [string[]]$StartArgs = @(),
  [switch]$RealInput,
  [switch]$KeepRunning
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing

Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

// A topmost checkerboard that never takes focus and counts the clicks it receives.
public class UltronBackdrop : Form {
    public int Clicks;
    public IntPtr HandleValue;
    public const int Cell = 20;
    public static readonly Color A = Color.FromArgb(200, 60, 60);
    public static readonly Color B = Color.FromArgb(240, 240, 240);

    public UltronBackdrop(Rectangle bounds) {
        FormBorderStyle = FormBorderStyle.None;
        StartPosition = FormStartPosition.Manual;
        Bounds = bounds;
        ShowInTaskbar = false;
        TopMost = true;
        DoubleBuffered = true;
    }

    protected override bool ShowWithoutActivation { get { return true; } }

    protected override CreateParams CreateParams {
        get {
            CreateParams p = base.CreateParams;
            p.ExStyle |= 0x08000000 | 0x80 | 0x8; // NOACTIVATE | TOOLWINDOW | TOPMOST
            return p;
        }
    }

    protected override void OnPaint(PaintEventArgs e) {
        using (SolidBrush a = new SolidBrush(A))
        using (SolidBrush b = new SolidBrush(B)) {
            for (int y = 0; y < Height; y += Cell)
                for (int x = 0; x < Width; x += Cell)
                    e.Graphics.FillRectangle((((x / Cell) + (y / Cell)) % 2 == 0) ? a : b, x, y, Cell, Cell);
        }
    }

    protected override void OnMouseDown(MouseEventArgs e) { Interlocked.Increment(ref Clicks); }

    protected override void WndProc(ref Message m) {
        if (m.Msg == 0x21) { m.Result = (IntPtr)3; return; } // WM_MOUSEACTIVATE -> MA_NOACTIVATE
        base.WndProc(ref m);
    }

    public static UltronBackdrop Start(int x, int y, int w, int h) {
        UltronBackdrop form = null;
        ManualResetEvent ready = new ManualResetEvent(false);
        Thread thread = new Thread(delegate() {
            form = new UltronBackdrop(new Rectangle(x, y, w, h));
            form.Shown += delegate { form.HandleValue = form.Handle; ready.Set(); };
            Application.Run(form);
        });
        thread.SetApartmentState(ApartmentState.STA);
        thread.IsBackground = true;
        thread.Start();
        ready.WaitOne(5000);
        return form;
    }

    public void Relocate(int x, int y, int w, int h) {
        Invoke(new MethodInvoker(delegate { Bounds = new Rectangle(x, y, w, h); Refresh(); }));
    }

    public void Stop() {
        if (IsHandleCreated) BeginInvoke(new MethodInvoker(Close));
    }

    public static Color Expected(int localX, int localY) {
        return (((localX / Cell) + (localY / Cell)) % 2 == 0) ? A : B;
    }
}

public static class UltronNative {
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
    [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
    [DllImport("shell32.dll")] public static extern int SHQueryUserNotificationState(out int state);

    // The top-level window a mouse click at this point would go to.
    public static IntPtr RootAt(int x, int y) {
        POINT p; p.X = x; p.Y = y;
        IntPtr hit = WindowFromPoint(p);
        return hit == IntPtr.Zero ? IntPtr.Zero : GetAncestor(hit, 2);
    }

    // What a left click sends to a window, without touching the real mouse.
    public static void PostClick(IntPtr hwnd) {
        PostMessage(hwnd, 0x0201, (IntPtr)1, IntPtr.Zero); // WM_LBUTTONDOWN
        PostMessage(hwnd, 0x0202, IntPtr.Zero, IntPtr.Zero); // WM_LBUTTONUP
    }

    // A real click. Returns false, without clicking, if something else moved the cursor away.
    public static bool Click(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(80);
        POINT now; GetCursorPos(out now);
        if (now.X != x || now.Y != y) return false;
        mouse_event(2, 0, 0, 0, UIntPtr.Zero); // left down
        Thread.Sleep(40);
        mouse_event(4, 0, 0, 0, UIntPtr.Zero); // left up
        Thread.Sleep(150);
        return true;
    }

    // True while Windows reports a full-screen app, a Direct3D full-screen game or a presentation.
    public static bool FullscreenAppInFront() {
        int state;
        if (SHQueryUserNotificationState(out state) != 0) return false;
        return state == 2 || state == 3 || state == 4;
    }
}
'@

[void][UltronNative]::SetProcessDPIAware()

$Exe = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null

$script:results = New-Object System.Collections.Generic.List[object]
function Check([string]$Name, [bool]$Passed, [string]$Detail = '') {
  $script:results.Add([pscustomobject]@{ Check = $Name; Result = $(if ($Passed) { 'ok' } else { 'FAIL' }); Detail = $Detail })
}
function Skip([string]$Name, [string]$Why) {
  $script:results.Add([pscustomobject]@{ Check = $Name; Result = 'skipped'; Detail = $Why })
}

function Ctl {
  # Returns the parsed reply, or $null when the app cannot be reached.
  # Started through .NET so that it also works for a release build: that is a GUI program, and
  # PowerShell neither waits for those nor captures their output when called with '&'.
  $info = New-Object System.Diagnostics.ProcessStartInfo
  $info.FileName = $Exe
  $info.Arguments = 'ctl ' + ($args -join ' ')
  $info.UseShellExecute = $false
  $info.RedirectStandardOutput = $true
  $info.RedirectStandardError = $true
  $info.CreateNoWindow = $true
  $process = [System.Diagnostics.Process]::Start($info)
  $line = $process.StandardOutput.ReadToEnd()
  [void]$process.StandardError.ReadToEnd()
  $process.WaitForExit()
  if ($process.ExitCode -eq 2 -or -not $line) { return $null }
  return ($line | ConvertFrom-Json)
}

function Start-Ultron {
  # Start-Process rejects an empty -ArgumentList, so pass it only when there is something to pass.
  $start = @{ FilePath = $Exe; WindowStyle = 'Hidden' }
  if ($StartArgs.Count -gt 0) { $start.ArgumentList = $StartArgs }
  Start-Process @start
  $deadline = (Get-Date).AddSeconds(20)
  while (-not (Ctl ping)) {
    if ((Get-Date) -gt $deadline) { throw "Ultron did not answer on the control channel within 20 s: $Exe" }
    Start-Sleep -Milliseconds 300
  }
  # Give the stage time to load and draw its first frame.
  Start-Sleep -Seconds 2
}

function Stop-Ultron {
  [void](Ctl quit)
  $deadline = (Get-Date).AddSeconds(10)
  while (Ctl ping) {
    if ((Get-Date) -gt $deadline) { throw 'Ultron did not stop within 10 s' }
    Start-Sleep -Milliseconds 200
  }
  Start-Sleep -Milliseconds 500
}

function Diag([string]$Label) {
  $reply = Ctl diag overlay
  $problems = @($reply.result.problems)
  Check "diag: $Label" ($reply.ok -and $problems.Count -eq 0) ($problems -join '; ')
  return $reply.result
}

function Capture($Rect, [string]$Name) {
  $bitmap = New-Object System.Drawing.Bitmap ([int]$Rect.width), ([int]$Rect.height)
  $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
  $graphics.CopyFromScreen([int]$Rect.x, [int]$Rect.y, 0, 0, $bitmap.Size)
  $graphics.Dispose()
  $bitmap.Save((Join-Path $OutDir $Name), [System.Drawing.Imaging.ImageFormat]::Png)
  return $bitmap
}

function Same([System.Drawing.Color]$a, [System.Drawing.Color]$b) {
  return ([math]::Abs($a.R - $b.R) + [math]::Abs($a.G - $b.G) + [math]::Abs($a.B - $b.B)) -le 6
}

function Describe([System.Drawing.Color]$c) { return "rgb($($c.R),$($c.G),$($c.B))" }

function Handle([string]$Hex) { return [IntPtr][Convert]::ToInt64($Hex, 16) }

# Everything that can be checked with the overlay visible on the monitor it is on right now.
function Test-OnCurrentMonitor($Backdrop, [string]$Label) {
  $diag = Diag $Label
  $stage = $diag.stage.expected_rect
  $orb = $diag.probes.orb_center
  $Backdrop.Relocate($stage.x, $stage.y, $stage.width, $stage.height)
  [void](Ctl raise)
  Start-Sleep -Milliseconds 400

  # Sample points in stage-local pixels: one far from the orb, one on its core.
  $farX = 30; $farY = $stage.height - 30
  $orbX = $orb.x - $stage.x; $orbY = $orb.y - $stage.y

  $hidden = Capture $stage "$Label-capture-excluded.png"
  Check "$Label / screenshot exclusion: the orb is absent from a screenshot" `
    (Same ($hidden.GetPixel($orbX, $orbY)) ([UltronBackdrop]::Expected($orbX, $orbY))) `
    "pixel at the orb = $(Describe $hidden.GetPixel($orbX, $orbY))"

  [void](Ctl capture-exclusion off)
  Start-Sleep -Milliseconds 600
  $shown = Capture $stage "$Label-visible.png"
  Check "$Label / transparency: the desktop shows through away from the orb" `
    (Same ($shown.GetPixel($farX, $farY)) ([UltronBackdrop]::Expected($farX, $farY))) `
    "pixel = $(Describe $shown.GetPixel($farX, $farY)), backdrop = $(Describe ([UltronBackdrop]::Expected($farX, $farY)))"
  Check "$Label / rendering: the orb is drawn at its centre" `
    (-not (Same ($shown.GetPixel($orbX, $orbY)) ([UltronBackdrop]::Expected($orbX, $orbY)))) `
    "pixel at the orb = $(Describe $shown.GetPixel($orbX, $orbY))"
  [void](Ctl capture-exclusion on)

  # Which window would a click go to? Windows answers without any input being sent.
  $below = [UltronNative]::RootAt($stage.x + $farX, $stage.y + $farY)
  Check "$Label / click-through: a click on the stage would reach the window below" `
    ($below -eq $Backdrop.HandleValue) "window at the point = $below, backdrop = $($Backdrop.HandleValue)"
  $atOrb = [UltronNative]::RootAt($orb.x, $orb.y)
  Check "$Label / orb: a click on the orb would reach the hit window" `
    ($atOrb -eq (Handle $diag.hit.hwnd)) "window at the orb = $atOrb, hit = $($diag.hit.hwnd)"

  [void](Ctl state idle)
  [UltronNative]::PostClick((Handle $diag.hit.hwnd))
  Start-Sleep -Milliseconds 300
  $state = (Ctl state).result.state
  Check "$Label / orb: a click toggles the state" ($state -eq 'listening') "state = $state"
  [void](Ctl state idle)

  if ($RealInput) {
    $before = $Backdrop.Clicks
    $clicked = [UltronNative]::Click($stage.x + $farX, $stage.y + $farY)
    Check "$Label / real click on the stage reaches the window below" ($clicked -and $Backdrop.Clicks -eq $before + 1) `
      "clicked = $clicked, backdrop clicks $before -> $($Backdrop.Clicks)"
    $before = $Backdrop.Clicks
    $clicked = [UltronNative]::Click($orb.x, $orb.y)
    $state = (Ctl state).result.state
    Check "$Label / real click on the orb toggles the state and stops there" `
      ($clicked -and $state -eq 'listening' -and $Backdrop.Clicks -eq $before) `
      "clicked = $clicked, state = $state, backdrop clicks $before -> $($Backdrop.Clicks)"
    [void](Ctl state idle)
  }
  return $diag
}

$foregroundBefore = [UltronNative]::GetForegroundWindow()
$cursor = New-Object UltronNative+POINT
[void][UltronNative]::GetCursorPos([ref]$cursor)
$busy = [UltronNative]::FullscreenAppInFront()
if ($busy -and $RealInput) { throw 'A full-screen app is in front; refusing to send real mouse input.' }

$startedHere = $false
$backdrop = $null
try {
  if (-not (Ctl ping)) {
    Start-Ultron
    $startedHere = $true
  }
  $first = Diag 'as started'
  $monitors = @($first.monitors)

  if ($first.fullscreen_watcher) {
    Check 'full-screen apps: the overlay is hidden exactly while one is in front' `
      ($first.hidden_for_fullscreen -eq $busy) "full-screen app in front = $busy, overlay hidden = $($first.hidden_for_fullscreen)"
  }

  $visible = -not $first.hidden_for_fullscreen
  if (-not $visible) {
    # Show the overlay on a monitor away from the full-screen app (Windows reports those for
    # the primary monitor), with the watcher switched off for this one test instance.
    $other = $monitors | Where-Object { -not $_.primary } | Select-Object -First 1
    if ($startedHere -and $other) {
      Stop-Ultron
      $env:ULTRON_FULLSCREEN_HIDE = '0'
      $env:ULTRON_MONITOR = "$($other.index)"
      try { Start-Ultron } finally { $env:ULTRON_FULLSCREEN_HIDE = $null; $env:ULTRON_MONITOR = $null }
      $visible = $true
    }
  }

  if (-not $visible) {
    Skip 'visual checks' 'the overlay is hidden for a full-screen app and there is no other monitor (or Ultron was already running)'
  }
  else {
    $backdrop = [UltronBackdrop]::Start(0, 0, 10, 10)
    $here = Test-OnCurrentMonitor $backdrop 'start-monitor'
    $homeIndex = ($monitors | Where-Object { $_.work_area.x -le $here.stage.expected_rect.x -and $here.stage.expected_rect.x -lt ($_.work_area.x + $_.work_area.width) -and $_.work_area.y -le $here.stage.expected_rect.y -and $here.stage.expected_rect.y -lt ($_.work_area.y + $_.work_area.height) } | Select-Object -First 1).index

    $moved = $false
    foreach ($monitor in $monitors) {
      if ($monitor.index -eq $homeIndex) { continue }
      if ($busy -and $monitor.primary) {
        Skip "monitor $($monitor.index)" 'a full-screen app is in front on the primary monitor'
        continue
      }
      [void](Ctl monitor $monitor.index)
      $moved = $true
      Start-Sleep -Milliseconds 500
      [void](Test-OnCurrentMonitor $backdrop "monitor-$($monitor.index)")
    }
    if ($moved) {
      [void](Ctl monitor $homeIndex)
      Start-Sleep -Milliseconds 500
      [void](Diag 'back on the start monitor')
    }
  }

  $foregroundAfter = [UltronNative]::GetForegroundWindow()
  Check 'focus: the foreground window never changed' ($foregroundAfter -eq $foregroundBefore) `
    "before $foregroundBefore, after $foregroundAfter (also fails if you switched windows during the run)"
}
finally {
  if ($backdrop) { $backdrop.Stop() }
  if ($RealInput) { [void][UltronNative]::SetCursorPos($cursor.X, $cursor.Y) }
  [void](Ctl capture-exclusion on)
  [void](Ctl state idle)
  if ($startedHere -and -not $KeepRunning) { [void](Ctl quit) }
}

$results | Format-Table -AutoSize -Wrap | Out-String -Width 220 | Write-Output
$failed = @($results | Where-Object { $_.Result -eq 'FAIL' })
"screenshots: $OutDir"
if ($failed.Count -eq 0) { 'PASS'; exit 0 } else { "FAIL ($($failed.Count) of $($results.Count) checks)"; exit 1 }
