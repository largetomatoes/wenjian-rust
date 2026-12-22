param([string] $Executable)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Disposable CI runner only' }
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class WenjianUI {
    public delegate bool Callback(IntPtr w, IntPtr data);
    [DllImport("user32")] static extern bool EnumWindows(Callback callback, IntPtr data);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint pid);
    [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr w,StringBuilder s,int length);
    [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr w,StringBuilder s,int length);
    [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr w);
    [DllImport("user32",CharSet=CharSet.Unicode)] static extern IntPtr GetProp(IntPtr w,string name);
    [DllImport("user32")] public static extern bool PostMessage(IntPtr w,uint message,IntPtr wp,IntPtr lp);
    public static IntPtr Reader(uint target,bool log) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((w,d)=>{
            uint pid;
            GetWindowThreadProcessId(w,out pid);
            if(pid!=target)return true;
            var name=new StringBuilder(160);
            var cls=new StringBuilder(120);
            GetWindowText(w,name,160);
            GetClassName(w,cls,120);
            if(log) Console.WriteLine("Own window: "+name+" / "+cls+" visible="+IsWindowVisible(w));
            if(GetProp(w,"WenjianRustWindow.v1")!=IntPtr.Zero)found=w;
            return true;
        },IntPtr.Zero);
        return found;
    }
}
'@
$main = Start-Process -FilePath $Executable -PassThru
for ($i=0; $i -lt 45; $i++) {
  Start-Sleep -Seconds 1
  if ($main.HasExited) { throw "Exited on launch: $($main.ExitCode)" }
  $win = [WenjianUI]::Reader($main.Id,$false)
  if ($win -ne 0 -and [WenjianUI]::IsWindowVisible($win)) { break }
}
$win = [WenjianUI]::Reader($main.Id,$true)
if ($win -eq 0) { throw 'Native window not registered' }
Start-Sleep -Seconds 4
if (-not [WenjianUI]::PostMessage($win,16,0,0)) { throw 'Could not close to tray' }
Start-Sleep -Seconds 3
if ($main.HasExited -or [WenjianUI]::IsWindowVisible($win)) { throw 'Close did not preserve the editor in tray' }
$again=Start-Process -FilePath $Executable -PassThru
if (-not $again.WaitForExit(15000) -or $again.ExitCode -ne 0) { throw 'Second instance was not redirected' }
Start-Sleep -Seconds 2
if ($main.HasExited -or -not [WenjianUI]::IsWindowVisible($win)) { throw 'Could not restore the original window' }
Write-Output 'PASS native WebView2 startup, JS save and hide, second launch restores original window'
