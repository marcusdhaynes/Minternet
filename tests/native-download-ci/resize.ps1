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
 [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X,Y; }
 [StructLayout(LayoutKind.Sequential)] public struct GUITHREADINFO {
  public uint cbSize,flags;
  public IntPtr hwndActive,hwndFocus,hwndCapture,hwndMenuOwner,hwndMoveSize,hwndCaret;
  public RECT rcCaret;
 }
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window,out RECT rect);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window,int command);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
 [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT point);
 [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr window,uint flags);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window,out uint pid);
 [DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(uint thread,ref GUITHREADINFO info);
 [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT point);
 [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int key);
 [DllImport("user32.dll",EntryPoint="SystemParametersInfoW")] private static extern bool GetSystemParameter(uint action,uint param,out int value,uint flags);
 [DllImport("user32.dll",EntryPoint="SystemParametersInfoW")] private static extern bool SetSystemParameter(uint action,uint param,IntPtr value,uint flags);
 public static bool DragFullWindows() {
   int enabled;
   if(!GetSystemParameter(0x26,0,out enabled,0)) throw new Exception("SPI_GETDRAGFULLWINDOWS failed");
   return enabled!=0;
 }
 public static void SetDragFullWindows(bool enabled) {
   // Broadcast only; no profile or persistent setting change on the runner.
   if(!SetSystemParameter(0x25,enabled?1u:0u,IntPtr.Zero,2)) throw new Exception("SPI_SETDRAGFULLWINDOWS failed");
 }
 public static string GuiState(IntPtr hwnd) {
   uint pid; uint thread=GetWindowThreadProcessId(hwnd,out pid);
   GUITHREADINFO info=new GUITHREADINFO(); info.cbSize=(uint)Marshal.SizeOf(typeof(GUITHREADINFO));
   if(!GetGUIThreadInfo(thread,ref info)) throw new Exception("GetGUIThreadInfo failed");
   return String.Format("pid={0} flags=0x{1:x} capture={2} moveSize={3}",pid,info.flags,info.hwndCapture,info.hwndMoveSize);
 }
 public static bool InMoveSize(IntPtr hwnd) {
   uint pid; uint thread=GetWindowThreadProcessId(hwnd,out pid);
   GUITHREADINFO info=new GUITHREADINFO(); info.cbSize=(uint)Marshal.SizeOf(typeof(GUITHREADINFO));
   return GetGUIThreadInfo(thread,ref info)&&(info.flags&2)!=0&&info.hwndMoveSize==hwnd;
 }
 [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr window,int x,int y,int width,int height,bool repaint);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint dx,uint dy,uint data,UIntPtr extra);
 [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr window,uint msg,UIntPtr wparam,IntPtr lparam,uint flags,uint timeout,out UIntPtr result);
}
'@
[void][ResizeProof]::SetProcessDPIAware()
$area=[Windows.Forms.Screen]::PrimaryScreen.WorkingArea
if($PositionFirst){
 # The drop receiver is intentionally TopMost. After its independent
 # FileDrop proof is recorded it must NOT occlude the browser's right edge.
 # A direct WM_NCHITTEST sent to Minternet succeeds behind another window;
 # verify the real pointer target instead of counting that as a drag.
 $ready=Get-Content -LiteralPath (Join-Path $env:MINTERNET_TEST_ROOT 'target-ready.json') -Raw | ConvertFrom-Json
 $proof=Get-Content -LiteralPath (Join-Path $env:MINTERNET_TEST_ROOT 'dropped.json') -Raw | ConvertFrom-Json
 if(!$proof.fileDrop -or [int]$ready.pid -eq $proc.Id){throw 'Exact independent drop proof and receiver identity required before hiding it'}
 $receiver=Get-Process -Id ([int]$ready.pid)
 $receiverWindow=$receiver.MainWindowHandle
 if($receiverWindow -eq [IntPtr]::Zero){throw 'Independent drop receiver window unavailable'}
 [void][ResizeProof]::ShowWindow($receiverWindow,0)
 Start-Sleep -Milliseconds 120
 if([ResizeProof]::IsWindowVisible($receiverWindow)){throw 'Independent topmost receiver still covers browser'}
 Write-Host "Hidden only proven independent drop receiver PID $($receiver.Id) HWND $receiverWindow"
 $width=[Math]::Min(860,$area.Width-150);$height=[Math]::Min(650,$area.Height-100)
 if(![ResizeProof]::MoveWindow($hwnd,$area.Left+25,$area.Top+25,$width,$height,$true)){throw 'Could not position browser for border resize'}
 Start-Sleep -Milliseconds 450
}
[void][ResizeProof]::SetForegroundWindow($hwnd)
Start-Sleep -Milliseconds 250
if([ResizeProof]::GetForegroundWindow() -ne $hwnd){
 throw "Exact browser is not foreground: hwnd=$hwnd actual=$([ResizeProof]::GetForegroundWindow())"
}
function Read-Rect{
 $r=New-Object ResizeProof+RECT
 if(![ResizeProof]::GetWindowRect($hwnd,[ref]$r)){throw 'Native window vanished'}
 return $r
}
function Read-Pointer{
 $pt=New-Object ResizeProof+POINT
 if(![ResizeProof]::GetCursorPos([ref]$pt)){throw 'GetCursorPos failed'}
 return $pt
}
function Point-Window($x,$y){
 $pt=New-Object ResizeProof+POINT
 $pt.X=$x;$pt.Y=$y
 return [ResizeProof]::WindowFromPoint($pt)
}
# A Windows session configured for outline-only resizing will not exercise
# successive WM_SIZE events until release. Temporarily qualify full-window
# dragging on the disposable runner, and restore its original setting.
$priorFull=[ResizeProof]::DragFullWindows()
try {
 if(!$priorFull){[ResizeProof]::SetDragFullWindows($true)}
 if(![ResizeProof]::DragFullWindows()){throw 'Windows full-window drag unavailable'}
for($cycle=0;$cycle -lt 4;$cycle++){
 if([ResizeProof]::GetForegroundWindow() -ne $hwnd){throw 'Browser lost foreground before resize'}
 $before=Read-Rect
 Write-Host "Resize cycle ${cycle}: work area=$($area.Left),$($area.Top),$($area.Right),$($area.Bottom) before=$($before.Left),$($before.Top),$($before.Right),$($before.Bottom) hwnd=$hwnd gui=$([ResizeProof]::GuiState($hwnd))"
 $y=[int](($before.Top+$before.Bottom)/2)
 $x=$null
 # Actual HWND's non-client hit-test must identify the resizable right edge.
 # No direct set-size API is used to generate the tested width changes.
 for($offset=1;$offset -le 12;$offset++){
   $candidate=$before.Right-$offset
   if(![ResizeProof]::SetCursorPos($candidate,$y)){throw 'Could not move actual Windows pointer'}
   Start-Sleep -Milliseconds 20
   $pt=Read-Pointer
   if($pt.X -ne $candidate -or $pt.Y -ne $y){throw 'Windows pointer position differs from intended border'}
   $under=Point-Window $candidate $y
   $root=[ResizeProof]::GetAncestor($under,2)
   $lparam=[IntPtr]([int](($candidate -band 0xffff) -bor (($y -band 0xffff) -shl 16)))
   $hit=[UIntPtr]::Zero
   $ok=[ResizeProof]::SendMessageTimeout($hwnd,0x0084,[UIntPtr]::Zero,$lparam,2,1000,[ref]$hit)
   Write-Host "Hit probe x=$candidate y=$y hwnd=$under root=$root browser=$hwnd hit=$($hit.ToUInt64())"
   # Require the true non-client HWND, not a WebView child or obscured root.
   if($ok -ne [IntPtr]::Zero -and $hit.ToUInt64() -eq 11 -and $under -eq $hwnd -and $root -eq $hwnd){$x=$candidate;break}
 }
 if($null -eq $x){throw 'Could not locate actual native right resize border'}
 $delta=if($cycle % 2 -eq 0){[Math]::Min(100,$area.Right-$before.Right-15)}else{-100}
 if([Math]::Abs($delta) -lt 50){throw 'Insufficient desktop space for proof'}
 if(![ResizeProof]::SetCursorPos($x,$y) -or (Point-Window $x $y) -ne $hwnd){throw 'Native right border not under actual pointer immediately before press'}
 $modal=$false
 $liveWidthChanged=$false
 [ResizeProof]::mouse_event(0x0002,0,0,0,[UIntPtr]::Zero)
 try {
   Start-Sleep -Milliseconds 100
   if(([int][ResizeProof]::GetAsyncKeyState(1) -band 0x8000) -eq 0){throw 'Left mouse press did not reach Windows'}
   for($i=1;$i -le 22;$i++){
    $wanted=[int]($x+$delta*$i/22)
    if(![ResizeProof]::SetCursorPos($wanted,$y)){throw 'Pointer motion failed during held resize'}
    Start-Sleep -Milliseconds 30
    $pt=Read-Pointer
    if($pt.X -ne $wanted -or $pt.Y -ne $y){throw 'Actual pointer coordinates diverged during held resize'}
    $proc.Refresh()
    if($proc.HasExited){throw 'Minternet terminated while OS pointer held resize border'}
    if([ResizeProof]::InMoveSize($hwnd)){$modal=$true}
    $during=Read-Rect
    if([Math]::Abs(($during.Right-$during.Left)-($before.Right-$before.Left)) -ge 20){$liveWidthChanged=$true}
   }
   Write-Host "While held: modal=$modal liveWidthChanged=$liveWidthChanged gui=$([ResizeProof]::GuiState($hwnd))"
 } finally {[ResizeProof]::mouse_event(0x0004,0,0,0,[UIntPtr]::Zero)}
 Start-Sleep -Milliseconds 350
 $after=Read-Rect
 Write-Host "After release: rect=$($after.Left),$($after.Top),$($after.Right),$($after.Bottom), gui=$([ResizeProof]::GuiState($hwnd))"
 if(!$modal -or !$liveWidthChanged -or [Math]::Abs(($after.Right-$after.Left)-($before.Right-$before.Left)) -lt 45){throw 'OS pointer drag did not actually resize the browser in its native modal resize loop'}
 if([ResizeProof]::InMoveSize($hwnd)){throw 'Browser remained stuck in native move/size mode after pointer release'}
 $proc.Refresh()
 if($proc.HasExited -or !$proc.Responding){throw 'Browser crashed or hung after releasing native border'}
 Write-Host "PASS native right-edge drag $cycle : width $($before.Right-$before.Left) -> $($after.Right-$after.Left)"
}
} finally {
 if(!$priorFull){
   [ResizeProof]::SetDragFullWindows($false)
   if([ResizeProof]::DragFullWindows()){throw 'Original runner full-window drag setting was not restored'}
 }
}
