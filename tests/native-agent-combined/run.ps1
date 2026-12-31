$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
if($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:RUNNER_TEMP){throw 'Disposable hosted runner only'}
if((git rev-parse HEAD).Trim() -ne $env:GITHUB_SHA){throw 'Wrong checkout'}
if((Test-Path Env:WEBVIEW2_USER_DATA_FOLDER) -or (Test-Path (Join-Path $env:APPDATA 'app.minternet.browser')) -or (Test-Path (Join-Path $env:LOCALAPPDATA 'app.minternet.browser'))){throw 'Existing browser profile; refusing'}
$src=(Resolve-Path 'native/desktop/src-tauri/target/release/minternet_native.exe').Path
$copy=(Resolve-Path 'native/desktop/Minternet-Portable-x64.exe').Path
$hash=(Get-FileHash $src -Algorithm SHA256).Hash
if((Get-FileHash $copy -Algorithm SHA256).Hash -ne $hash){throw 'Packaging differs'}
$root=Join-Path $env:RUNNER_TEMP ('minternet-combined-'+[guid]::NewGuid().ToString('N'))
$profile=Join-Path $root 'profile'
$name='Minternet-Combined-'+[guid]::NewGuid().ToString('N')+'.exe'
$exe=Join-Path $root $name
$policy='HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
$flags='--remote-debugging-port=9227 --remote-debugging-address=127.0.0.1'
$made=$false
$app=$null
if(@(Get-NetTCPConnection -State Listen -LocalPort 9227 -ErrorAction SilentlyContinue).Count){throw 'Port occupied'}
try{
 New-Item -ItemType Directory -Path $root,$profile | Out-Null
 Copy-Item $src $exe
 if((Get-FileHash $exe -Algorithm SHA256).Hash -ne $hash){throw 'Exact executable mismatch'}
 Write-Host "EXACT_EXE_SHA256=$hash"
 $env:MINTERNET_TEST_ROOT=$root
 $env:WEBVIEW2_USER_DATA_FOLDER=$profile
 $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=$flags
 if(!(Test-Path $policy)){New-Item -Path $policy -Force | Out-Null}
 if((Get-Item $policy).GetValueNames() -contains $name){throw 'Unexpected policy'}
 New-ItemProperty -LiteralPath $policy -Name $name -Value $flags -PropertyType String | Out-Null
 $made=$true
 $app=Start-Process -FilePath $exe -PassThru
 $env:MINTERNET_TEST_BROWSER_PID=[string]$app.Id
 $pattern=[regex]::Escape($profile)+'(?:[\\/"\s]|$)'
 $ready=$false
 for($i=0;$i -lt 90;$i++){
   $app.Refresh()
   if($app.HasExited){throw 'Exact executable exited'}
   $listeners=@(Get-NetTCPConnection -State Listen -LocalPort 9227 -ErrorAction SilentlyContinue)
   foreach($l in $listeners){
      if($l.LocalAddress -notin @('127.0.0.1','::1')){throw 'Non-loopback listener'}
      $p=Get-CimInstance Win32_Process -Filter "ProcessId=$($l.OwningProcess)"
      if($p.Name -ine 'msedgewebview2.exe' -or $p.CommandLine -notmatch $pattern){throw 'Unrelated CDP owner'}
   }
   if($listeners.Count -and $app.MainWindowHandle -ne [IntPtr]::Zero){$ready=$true;break}
   Start-Sleep -Milliseconds 500
 }
 if(!$ready){throw 'Native exact profile unavailable'}
 node tests/native-agent-combined/run.mjs
}finally{
 if($app -and !$app.HasExited){Stop-Process -Id $app.Id -Force}
 if($made){Remove-ItemProperty -LiteralPath $policy -Name $name -ErrorAction SilentlyContinue}
 if(Test-Path $root){Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue}
}
