$ErrorActionPreference='Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:MINTERNET_TEST_ROOT) { throw 'Disposable hosted runner only' }
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class DownloadMouse {
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint dx,uint dy,uint data,UIntPtr extra);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int key);
}
'@
[void][DownloadMouse]::SetProcessDPIAware()
$proc=Get-Process -Id ([int]$env:MINTERNET_TEST_BROWSER_PID)
if (!$proc.MainWindowHandle.ToInt64()) { throw 'Exact executable has no foreground native window' }
$window=[Windows.Automation.AutomationElement]::FromHandle($proc.MainWindowHandle)
$condition=New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty,[IO.Path]::GetFileName($env:MINTERNET_TEST_FILE))
$deadline=[DateTime]::UtcNow.AddSeconds(15)
$matches=@()
do {
    $matches=@($window.FindAll([Windows.Automation.TreeScope]::Descendants,$condition) | Where-Object {
      !$_.Current.IsOffscreen -and $_.Current.BoundingRectangle.Width -gt 8 -and $_.Current.BoundingRectangle.Height -gt 5
    })
    if ($matches.Count -eq 1) { break }
    Start-Sleep -Milliseconds 250
} while ([DateTime]::UtcNow -lt $deadline)
if ($matches.Count -ne 1) { throw 'Could not identify exactly one accessible completed filename in the browser' }
$bounds=$matches[0].Current.BoundingRectangle
$x=[int]($bounds.X+$bounds.Width/2);$y=[int]($bounds.Y+$bounds.Height/2)
$target=Get-Content -LiteralPath (Join-Path $env:MINTERNET_TEST_ROOT 'target-ready.json') -Raw | ConvertFrom-Json
if (!(Get-Process -Id $target.pid -ErrorAction SilentlyContinue)) { throw 'Independent drop target process absent' }
if ($target.x -le $x+20) { throw 'Source and external drop target are not separately positioned' }
if ([DownloadMouse]::GetAsyncKeyState(1) -band 0x8000) { throw 'Unexpected held mouse button before test' }
if (![DownloadMouse]::SetCursorPos($x,$y)) { throw 'Could not move OS pointer' }
[DownloadMouse]::mouse_event(0x0002,0,0,0,[UIntPtr]::Zero)
try {
    Start-Sleep -Milliseconds 150
    # Real Windows cursor and pressed mouse, not DOM drag events or injected URLs.
    [void][DownloadMouse]::SetCursorPos($x+12,$y)
    Start-Sleep -Milliseconds 800
    for($i=1;$i -le 20;$i++){
      [void][DownloadMouse]::SetCursorPos([int]($x+12+($target.x-$x-12)*$i/20),[int]($y+($target.y-$y)*$i/20))
      Start-Sleep -Milliseconds 35
    }
    Start-Sleep -Milliseconds 350
} finally { [DownloadMouse]::mouse_event(0x0004,0,0,0,[UIntPtr]::Zero) }
