param([Parameter(Mandatory=$true)][ValidateSet('play','auth','link','install','cancel-install')][string]$Kind)
$ErrorActionPreference='Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:MINTERNET_TEST_BROWSER_PID) { throw 'Disposable hosted runner only' }
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class PopupFixtureClick {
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
[void][PopupFixtureClick]::SetProcessDPIAware()
$proc=Get-Process -Id ([int]$env:MINTERNET_TEST_BROWSER_PID)
$main=$proc.MainWindowHandle
if (!$main.ToInt64()) { throw 'Exact browser has no native main window' }
function WindowOwner([IntPtr]$handle) {
 [uint32]$owner=0
 [void][PopupFixtureClick]::GetWindowThreadProcessId($handle,[ref]$owner)
 return $owner
}
if ((WindowOwner $main) -ne $proc.Id) { throw 'Main HWND is not owned by exact executable' }
if ([PopupFixtureClick]::GetForegroundWindow() -ne $main) {
 [void][PopupFixtureClick]::SetForegroundWindow($main)
 Start-Sleep -Milliseconds 350
}
if ([PopupFixtureClick]::GetForegroundWindow() -ne $main -or (WindowOwner ([PopupFixtureClick]::GetForegroundWindow())) -ne $proc.Id) { throw 'Exact browser could not become the foreground native window' }
$window=[Windows.Automation.AutomationElement]::FromHandle($main)
$name=switch($Kind) {'play' {'Play synthetic video'} 'auth' {'Sign in to synthetic test'} 'link' {'Open deliberate test link'} 'install' {'Use Only While Browsing'} 'cancel-install' {'Cancel synthetic warning'}}
$type=if($Kind -eq 'link'){[Windows.Automation.ControlType]::Hyperlink}else{[Windows.Automation.ControlType]::Button}
$condition=New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty,$name)
$deadline=[DateTime]::UtcNow.AddSeconds(12)
do {
  $matches=@($window.FindAll([Windows.Automation.TreeScope]::Descendants,$condition)|Where-Object {
    !$_.Current.IsOffscreen -and $_.Current.IsEnabled -and
    $_.Current.ControlType -eq $type -and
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
$p=New-Object PopupFixtureClick+POINT
$p.X=$x;$p.Y=$y
$at=[PopupFixtureClick]::WindowFromPoint($p)
$hitRoot=[PopupFixtureClick]::GetAncestor($at,2)
if($hitRoot -ne $main){throw "OS hit root $hitRoot not exact browser $main"}
if([PopupFixtureClick]::GetForegroundWindow() -ne $main){throw 'Exact window lost foreground before physical click'}
Write-Host "OS click $Kind name='$name' exact pid=$($proc.Id) hwnd=$main center=$x,$y bounds=$bounds hitRoot=$hitRoot"
if([PopupFixtureClick]::GetAsyncKeyState(1) -band 0x8000){throw 'Unexpected pressed mouse button'}
if(![PopupFixtureClick]::SetCursorPos($x,$y)){throw 'Could not move OS pointer'}
Start-Sleep -Milliseconds 90
if([PopupFixtureClick]::GetForegroundWindow() -ne $main -or [PopupFixtureClick]::GetAncestor([PopupFixtureClick]::WindowFromPoint($p),2) -ne $main){throw 'Pointer target changed before genuine click'}
[PopupFixtureClick]::mouse_event(0x0002,0,0,0,[UIntPtr]::Zero)
try { Start-Sleep -Milliseconds 70 } finally { [PopupFixtureClick]::mouse_event(0x0004,0,0,0,[UIntPtr]::Zero) }
