param([switch]$PositionFirst)
$ErrorActionPreference='Stop'
if($env:RUNNER_ENVIRONMENT -ne 'github-hosted'){throw 'Disposable Windows runner only'}
$proc=Get-Process -Id ([int]$env:MINTERNET_TEST_BROWSER_PID)
$hwnd=$proc.MainWindowHandle
if($hwnd -eq [IntPtr]::Zero){throw 'Exact browser window unavailable'}
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ResizeProof {
 [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left,Top,Right,Bottom; }
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window,out RECT rect);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
 [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr window,int x,int y,int width,int height,bool repaint);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint dx,uint dy,uint data,UIntPtr extra);
 [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr window,uint msg,UIntPtr wparam,IntPtr lparam,uint flags,uint timeout,out UIntPtr result);
}
'@
[void][ResizeProof]::SetProcessDPIAware()
[void][ResizeProof]::SetForegroundWindow($hwnd)
$area=[Windows.Forms.Screen]::PrimaryScreen.WorkingArea
if($PositionFirst){
 $width=[Math]::Min(860,$area.Width-150);$height=[Math]::Min(650,$area.Height-100)
 if(![ResizeProof]::MoveWindow($hwnd,$area.Left+25,$area.Top+25,$width,$height,$true)){throw 'Could not position browser for border resize'}
 Start-Sleep -Milliseconds 450
}
function Read-Rect{
 $r=New-Object ResizeProof+RECT
 if(![ResizeProof]::GetWindowRect($hwnd,[ref]$r)){throw 'Native window vanished'}
 return $r
}
for($cycle=0;$cycle -lt 4;$cycle++){
 $before=Read-Rect
 $y=[int](($before.Top+$before.Bottom)/2)
 $x=$null
 # Actual HWND's non-client hit-test must identify the resizable right edge.
 # No direct set-size API is used to generate the tested width changes.
 for($offset=1;$offset -le 12;$offset++){
   $candidate=$before.Right-$offset
   [void][ResizeProof]::SetCursorPos($candidate,$y)
   Start-Sleep -Milliseconds 20
   $lparam=[IntPtr]([int](($candidate -band 0xffff) -bor (($y -band 0xffff) -shl 16)))
   $hit=[UIntPtr]::Zero
   $ok=[ResizeProof]::SendMessageTimeout($hwnd,0x0084,[UIntPtr]::Zero,$lparam,2,1000,[ref]$hit)
   if($ok -ne [IntPtr]::Zero -and $hit.ToUInt64() -eq 11){$x=$candidate;break}
 }
 if($null -eq $x){throw 'Could not locate actual native right resize border'}
 $delta=if($cycle % 2 -eq 0){[Math]::Min(100,$area.Right-$before.Right-15)}else{-100}
 if([Math]::Abs($delta) -lt 50){throw 'Insufficient desktop space for proof'}
 [void][ResizeProof]::SetCursorPos($x,$y)
 [ResizeProof]::mouse_event(0x0002,0,0,0,[UIntPtr]::Zero)
 try {
   Start-Sleep -Milliseconds 80
   for($i=1;$i -le 22;$i++){
    [void][ResizeProof]::SetCursorPos([int]($x+$delta*$i/22),$y)
    Start-Sleep -Milliseconds 24
    $proc.Refresh()
    if($proc.HasExited){throw 'Minternet terminated while OS pointer held resize border'}
   }
 } finally {[ResizeProof]::mouse_event(0x0004,0,0,0,[UIntPtr]::Zero)}
 Start-Sleep -Milliseconds 350
 $after=Read-Rect
 if([Math]::Abs(($after.Right-$after.Left)-($before.Right-$before.Left)) -lt 45){throw 'OS pointer drag did not actually resize the browser'}
 $proc.Refresh()
 if($proc.HasExited -or !$proc.Responding){throw 'Browser crashed or hung after releasing native border'}
 Write-Host "PASS native right-edge drag $cycle : width $($before.Right-$before.Left) -> $($after.Right-$after.Left)"
}
