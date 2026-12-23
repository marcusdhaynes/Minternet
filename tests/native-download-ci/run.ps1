$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:RUNNER_TEMP) { throw 'Disposable GitHub-hosted Windows runner required' }
if (Test-Path Env:WEBVIEW2_USER_DATA_FOLDER) { throw 'Unexpected WebView2 profile override' }
$repo=(Get-Location).Path
$root=Join-Path $env:RUNNER_TEMP ('minternet-exact-download-'+[guid]::NewGuid().ToString('N'))
$downloadDir=Join-Path $root 'downloads'
$profile=Join-Path $root 'webview2'
$roaming=Join-Path $env:APPDATA 'app.minternet.browser'
$local=Join-Path $env:LOCALAPPDATA 'app.minternet.browser'
if ((Test-Path -LiteralPath $roaming) -or (Test-Path -LiteralPath $local)) { throw 'Existing Minternet data: refuse to test on this runner' }
$exeName='Minternet-Windows-Portable-v0.3.1-build.1527-g37201894.exe'
$exe=Join-Path $root $exeName
$expectedExeHash='277b1fdb2a82e8675991975972f4efe0bfc37f011c37f8ac7b00048d560b53bf'
$asset='https://github.com/marcusdhaynes/Minternet/releases/download/v0.3.1-build.1527-g37201894/'+$exeName
$fixtureName='minternet-native-proof.mntrverify'
$fixtureBytes=[Text.Encoding]::UTF8.GetBytes("Minternet disposable CI native-download proof. No executable data.`n")
$fixtureSha=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($fixtureBytes)).ToLowerInvariant()
$pwshExe=Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$extKey='HKCU:\Software\Classes\.mntrverify'
$className='Minternet.CI.SyntheticDownload.'+[guid]::NewGuid().ToString('N')
$classKey='HKCU:\Software\Classes\'+$className
if ((Test-Path -LiteralPath $extKey) -or (Test-Path -LiteralPath $classKey)) { throw 'Existing file association: refuse to overwrite' }
$policyPath='HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
$policyName=$exeName
$keyExisted=Test-Path -LiteralPath $policyPath
$hadPrior=$false
$prior=$null
if($keyExisted){
 $key=Get-Item -LiteralPath $policyPath
 $hadPrior=$key.GetValueNames() -contains $policyName
 if($hadPrior){$prior=$key.GetValue($policyName,$null,[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames);$priorKind=$key.GetValueKind($policyName)}
}
$createdExt=$false;$createdClass=$false;$policySet=$false;$app=$null;$target=$null;$prepared=$false
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class DownloadFixtureWindows {
 [DllImport("shell32.dll")] public static extern void SHChangeNotify(uint eventId,uint flags,IntPtr first,IntPtr second);
 [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window,int command);
 [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr window,int x,int y,int width,int height,bool repaint);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
}
'@
[void][DownloadFixtureWindows]::SetProcessDPIAware()
if (![Windows.Forms.SystemInformation]::UserInteractive) { throw 'No interactive Windows desktop for actual OS drag' }
try {
 New-Item -ItemType Directory -Path $root,$downloadDir,$profile | Out-Null
 $prepared=$true
 Invoke-WebRequest -Uri $asset -OutFile $exe
 if((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant() -ne $expectedExeHash){throw 'Exact public executable hash mismatch'}
 Write-Host "Verified exact public portable EXE SHA256 $expectedExeHash"
 $env:MINTERNET_TEST_ROOT=$root
 $env:MINTERNET_TEST_FILE=Join-Path $downloadDir $fixtureName
 $env:MINTERNET_TEST_FILE_SHA=$fixtureSha
 # A unique, runner-only harmless association. ShellExecute receives the
 # checked path and launches this proof handler, not the data file itself.
 New-Item -Path $classKey | Out-Null;$createdClass=$true
 Set-Item -LiteralPath $classKey -Value 'Minternet disposable CI proof file'
 foreach($sub in @('shell','shell\open','shell\open\command')){New-Item -Path (Join-Path $classKey $sub) | Out-Null}
 $handler=Join-Path $repo 'tests\native-download-ci\open-proof.ps1'
 $association='"'+$pwshExe+'" -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File "'+$handler+'" "%1"'
 Set-Item -LiteralPath (Join-Path $classKey 'shell\open\command') -Value $association
 New-Item -Path $extKey | Out-Null;$createdExt=$true
 Set-Item -LiteralPath $extKey -Value $className
 [DownloadFixtureWindows]::SHChangeNotify(0x08000000,0,[IntPtr]::Zero,[IntPtr]::Zero)
 # Fresh UDF is valid here: no extensions are installed or seeded in the
 # fresh hosted runner, so trusted chrome/site use the same native options.
 $env:WEBVIEW2_USER_DATA_FOLDER=$profile
 $flags='--remote-debugging-port=0 --remote-debugging-address=127.0.0.1 --autoplay-policy=no-user-gesture-required'
 $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=$flags
 if (!$keyExisted){New-Item -Path $policyPath -Force | Out-Null}
 New-ItemProperty -LiteralPath $policyPath -Name $policyName -Value $flags -PropertyType String -Force | Out-Null
 $policySet=$true
 if((Get-Item -LiteralPath $policyPath).GetValue($policyName) -ne $flags){throw 'Exact-executable test policy mismatch'}
 $targetScript=Join-Path $repo 'tests\native-download-ci\drop-target.ps1'
 $target=Start-Process -FilePath $pwshExe -ArgumentList ('-NoProfile -NonInteractive -STA -ExecutionPolicy Bypass -File "'+$targetScript+'"') -PassThru
 $app=Start-Process -FilePath $exe -ArgumentList '--minternet-smoke' -PassThru
 $ready=$false
 for($i=0;$i -lt 60;$i++){
    $app.Refresh();if($app.HasExited){throw 'Exact EXE exited before native download qualification'}
    foreach($relative in @('DevToolsActivePort','EBWebView\DevToolsActivePort')){
      $portFile=Join-Path $profile $relative
      if(!(Test-Path -LiteralPath $portFile)){continue}
      $port=Get-Content -LiteralPath $portFile -TotalCount 1
      if($port -notmatch '^[1-9][0-9]{0,4}$' -or [int]$port -gt 65535){continue}
      $endpoint="http://127.0.0.1:$port"
      try{$version=Invoke-RestMethod "$endpoint/json/version" -TimeoutSec 2}catch{continue}
      if(!$version.webSocketDebuggerUrl){continue}
      $env:MINTERNET_TEST_CDP=$endpoint
      if($app.MainWindowHandle -ne [IntPtr]::Zero -and (Test-Path -LiteralPath (Join-Path $root 'target-ready.json'))){$ready=$true;break}
    }
    if($ready){break}
    Start-Sleep -Seconds 1
 }
 if(!$ready){throw 'Actual native WebView2 endpoint/window or independent target unavailable'}
 $env:MINTERNET_TEST_BROWSER_PID=[string]$app.Id
 $area=[Windows.Forms.Screen]::PrimaryScreen.WorkingArea
 [void][DownloadFixtureWindows]::ShowWindow($app.MainWindowHandle,9)
 if(![DownloadFixtureWindows]::MoveWindow($app.MainWindowHandle,$area.X,$area.Y,[int]($area.Width*0.67),[int]($area.Height*0.93),$true)){throw 'Could not position native browser beside external target'}
 [void][DownloadFixtureWindows]::SetForegroundWindow($app.MainWindowHandle)
 Start-Sleep -Seconds 1
 node tests/native-download-ci/verify.mjs
 if($LASTEXITCODE -ne 0){throw 'Exact native download qualification failed'}
} finally {
 try {
    if($null -ne $app){Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue}
    if($null -ne $target){Stop-Process -Id $target.Id -Force -ErrorAction SilentlyContinue}
    if($prepared){
      $profilePattern=[regex]::Escape($profile)+'(?:[\\/"\s]|$)'
      Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object {$_.CommandLine -and $_.CommandLine -match $profilePattern} | ForEach-Object {Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue}
      Start-Sleep -Seconds 1
    }
 } finally {
    try {
      if($policySet){
        if($hadPrior){(Get-Item -LiteralPath $policyPath).SetValue($policyName,$prior,$priorKind)}
        else {
          Remove-ItemProperty -LiteralPath $policyPath -Name $policyName
          if((Get-Item -LiteralPath $policyPath).GetValueNames() -contains $policyName){throw 'CI debug policy cleanup failed'}
        }
      }
      if(!$keyExisted -and (Test-Path -LiteralPath $policyPath) -and (Get-Item -LiteralPath $policyPath).ValueCount -eq 0 -and (Get-Item -LiteralPath $policyPath).SubKeyCount -eq 0){Remove-Item -LiteralPath $policyPath}
    } finally {
      if($createdExt){Remove-Item -LiteralPath $extKey -Recurse -Force}
      if($createdClass){Remove-Item -LiteralPath $classKey -Recurse -Force}
      [DownloadFixtureWindows]::SHChangeNotify(0x08000000,0,[IntPtr]::Zero,[IntPtr]::Zero)
      foreach($key in @('WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS','WEBVIEW2_USER_DATA_FOLDER','MINTERNET_TEST_ROOT','MINTERNET_TEST_FILE','MINTERNET_TEST_FILE_SHA','MINTERNET_TEST_CDP','MINTERNET_TEST_BROWSER_PID')){Remove-Item "Env:$key" -ErrorAction SilentlyContinue}
      # These exact app-specific data roots were confirmed absent at start.
      if($prepared){foreach($dir in @($root,$local,$roaming)){if(Test-Path -LiteralPath $dir){Remove-Item -LiteralPath $dir -Recurse -Force}}}
      if(($createdExt -and (Test-Path -LiteralPath $extKey)) -or ($createdClass -and (Test-Path -LiteralPath $classKey))){throw 'CI synthetic association cleanup failed'}
    }
 }
}
