param([Parameter(Mandatory=$true)][ValidateSet('button','filename')][string]$Kind)
$ErrorActionPreference='Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:MINTERNET_TEST_ROOT -or !$env:MINTERNET_TEST_BROWSER_PID) { throw 'Disposable hosted runner only' }
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class DownloadClick {
 [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X,Y; }
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint dx,uint dy,uint data,UIntPtr extra);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int key);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
 [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr hwnd,uint flags);
}
'@
[void][DownloadClick]::SetProcessDPIAware()
$proc=Get-Process -Id ([int]$env:MINTERNET_TEST_BROWSER_PID)
$main=$proc.MainWindowHandle
if (!$main.ToInt64()) { throw 'Exact executable has no native main window' }
function WindowOwner([IntPtr]$handle) {
 [uint32]$owner=0
 [void][DownloadClick]::GetWindowThreadProcessId($handle,[ref]$owner)
 return $owner
}
if ((WindowOwner $main) -ne $proc.Id) { throw 'Main HWND is not owned by exact executable' }
if ([DownloadClick]::GetForegroundWindow() -ne $main) {
 [void][DownloadClick]::SetForegroundWindow($main)
 Start-Sleep -Milliseconds 350
}
if ([DownloadClick]::GetForegroundWindow() -ne $main -or (WindowOwner ([DownloadClick]::GetForegroundWindow())) -ne $proc.Id) { throw 'Exact browser could not become the foreground native window' }
$window=[Windows.Automation.AutomationElement]::FromHandle($main)
$name=if($Kind -eq 'button'){'Recent Downloads'}else{[IO.Path]::GetFileName($env:MINTERNET_TEST_FILE)}
if ($Kind -eq 'filename' -and $name -ne 'minternet-native-proof.mntrverify') { throw 'Unexpected synthetic name' }
$condition=New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty,$name)
$deadline=[DateTime]::UtcNow.AddSeconds(12)
do {
  $matches=@($window.FindAll([Windows.Automation.TreeScope]::Descendants,$condition)|Where-Object {
    !$_.Current.IsOffscreen -and $_.Current.IsEnabled -and
    $_.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and
    $_.Current.BoundingRectangle.Width -gt 8 -and $_.Current.BoundingRectangle.Height -gt 5
  })
  if($matches.Count -eq 1){break}
  Start-Sleep -Milliseconds 200
}while([DateTime]::UtcNow -lt $deadline)
if($matches.Count -ne 1){throw "Exact enabled accessible button '$name' count $($matches.Count)"}
$bounds=$matches[0].Current.BoundingRectangle
$outer=$window.Current.BoundingRectangle
$x=[int]($bounds.X+$bounds.Width/2);$y=[int]($bounds.Y+$bounds.Height/2)
if(!$outer.Contains([double]$x,[double]$y)){throw 'Accessible center outside exact window'}
$p=New-Object DownloadClick+POINT
$p.X=$x;$p.Y=$y
$at=[DownloadClick]::WindowFromPoint($p)
$hitRoot=[DownloadClick]::GetAncestor($at,2)
if($hitRoot -ne $main){throw "OS hit root $hitRoot not exact browser $main"}
if([DownloadClick]::GetForegroundWindow() -ne $main){throw 'Exact window lost foreground before physical click'}
Write-Host "OS click $Kind name='$name' exact pid=$($proc.Id) hwnd=$main center=$x,$y bounds=$bounds hitRoot=$hitRoot"
if([DownloadClick]::GetAsyncKeyState(1) -band 0x8000){throw 'Unexpected pressed mouse button'}
if(![DownloadClick]::SetCursorPos($x,$y)){throw 'Could not move OS pointer'}
Start-Sleep -Milliseconds 90
if([DownloadClick]::GetForegroundWindow() -ne $main -or [DownloadClick]::GetAncestor([DownloadClick]::WindowFromPoint($p),2) -ne $main){throw 'Pointer target changed before genuine click'}
[DownloadClick]::mouse_event(0x0002,0,0,0,[UIntPtr]::Zero)
try { Start-Sleep -Milliseconds 70 } finally { [DownloadClick]::mouse_event(0x0004,0,0,0,[UIntPtr]::Zero) }
