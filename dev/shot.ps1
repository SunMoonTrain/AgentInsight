# 只截 AgentInsight 自己的窗口，并报告位置和当前前台窗口
param([string]$Out)
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Text; using System.Runtime.InteropServices;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L,T,Rt,B; }
  public delegate bool P(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(P p, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr h, int i);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  public static IntPtr Find(uint pid){ IntPtr f=IntPtr.Zero; EnumWindows((h,l)=>{ uint p; GetWindowThreadProcessId(h,out p); R r; if(p==pid&&IsWindowVisible(h)&&GetWindowRect(h,out r)&&r.Rt-r.L>300){f=h;return false;} return true;},IntPtr.Zero); return f; }
}
'@
[void][W]::SetProcessDPIAware()
$p = Get-Process agentinsight -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $p) { 'not running'; exit 1 }
$h = [W]::Find($p.Id)
$fg = 0; [void][W]::GetWindowThreadProcessId([W]::GetForegroundWindow(), [ref]$fg)
if ($h -eq [IntPtr]::Zero) { "no visible window; pid $($p.Id)"; exit 1 }
$r = New-Object W+R; [void][W]::GetWindowRect($h, [ref]$r)
"rect $($r.L),$($r.T) $($r.Rt-$r.L)x$($r.B-$r.T) topmost=$(([W]::GetWindowLong($h,-20) -band 8) -ne 0) foreground=$((Get-Process -Id $fg).ProcessName) mem=$([int]($p.WorkingSet64/1MB))MB"
if ($Out) {
  $b = New-Object Drawing.Bitmap ($r.Rt-$r.L), ($r.B-$r.T); $g = [Drawing.Graphics]::FromImage($b); $dc = $g.GetHdc()
  [void][W]::PrintWindow($h, $dc, 2); $g.ReleaseHdc($dc); $b.Save($Out); $g.Dispose(); $b.Dispose()
}
