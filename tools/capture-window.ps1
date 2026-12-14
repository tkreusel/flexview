# Screenshot of the real flexview window without touching the user's screen:
# the window is placed outside every monitor (FLEXVIEW_WINDOW_RECT, see
# main.rs) and read with PrintWindow, so no input is simulated and nothing
# else on the desktop is captured. Uses its own config folder, so the
# user's layout and history stay as they are.
#
#   powershell -File tools/capture-window.ps1 -Exe target/debug/flexview.exe `
#       -WorkDir testdata -Out shot.png -ArgLine '1a0m.pdb --cmd "tile"'
#
# A first launch right after a build sometimes captures a white window:
# run it again. -ArgLine must not be empty (use --nostartup).
param(
    [string]$Exe,
    [string]$WorkDir,
    [string]$Out,
    [string]$ArgLine = '--nostartup',
    [int]$WaitMs = 8000,
    [string]$Rect = "-3200,60,1500,900",
    [string]$ConfigDir = (Join-Path $env:TEMP "fv_capture_home")
)
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class W {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
"@
Add-Type -AssemblyName System.Drawing
[W]::SetProcessDPIAware() | Out-Null
$env:FLEXVIEW_WINDOW_RECT = $Rect
$env:FLEXVIEW_HOME = $ConfigDir
$p = Start-Process -FilePath (Resolve-Path $Exe) -WorkingDirectory (Resolve-Path $WorkDir) `
    -ArgumentList $ArgLine -PassThru
Start-Sleep -Milliseconds $WaitMs
$p.Refresh()
$h = $p.MainWindowHandle
if ($h -eq [IntPtr]::Zero) { Write-Output "no window"; try { $p.Kill() } catch {}; exit 1 }
$r = New-Object W+RECT
[W]::GetWindowRect($h, [ref]$r) | Out-Null
$w = $r.R - $r.L; $hh = $r.B - $r.T
$bmp = New-Object System.Drawing.Bitmap $w, $hh
$g = [System.Drawing.Graphics]::FromImage($bmp)
$hdc = $g.GetHdc()
$ok = [W]::PrintWindow($h, $hdc, 2)
$g.ReleaseHdc($hdc)
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Write-Output "captured $w x $hh ok=$ok"
try { $p.Kill() } catch {}
