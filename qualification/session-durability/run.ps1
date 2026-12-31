$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
if($env:RUNNER_ENVIRONMENT -ne 'github-hosted'){throw 'Disposable GitHub-hosted Windows runner only'}
if((git rev-parse HEAD).Trim() -ne $env:GITHUB_SHA){throw 'Exact candidate source mismatch'}
$local=Join-Path $env:LOCALAPPDATA 'app.minternet.browser'
$roaming=Join-Path $env:APPDATA 'app.minternet.browser'
if((Test-Path $local) -or (Test-Path $roaming)){throw 'Existing browser profile: refuse qualification'}
if(Test-Path Env:WEBVIEW2_USER_DATA_FOLDER){throw 'Existing global WebView2 profile override'}
$root=Join-Path $env:TEMP ('minternet-upgrade-groups-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root | Out-Null
$profile=Join-Path $root 'only-synthetic-webview2'
$exeName='Minternet-Session-Candidate-'+[guid]::NewGuid().ToString('N')+'.exe'
$target=Join-Path $root $exeName
$old1577=Join-Path $root 'published-1577.exe'
$old1578=Join-Path $root 'published-1578.exe'
$candidate=(Resolve-Path 'native/desktop/src-tauri/target/release/minternet_native.exe').Path
$hash=(Get-FileHash $candidate -Algorithm SHA256).Hash.ToLowerInvariant()
$expected1577='ea9f8218b10a30a1158799e14db46f61440f71ac929bf94edef25333bd43a889'
$expected1578='166d12e131004e744053a9cfabb7ceb9814afaf0693ca29ec7b9a68f6670e5ad'
$policy='HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
$policyExisted=Test-Path $policy
if($policyExisted -and (Get-Item $policy).GetValueNames() -contains $exeName){throw 'Unexpected existing exact executable policy'}
$debugPort=9228
if(@(Get-NetTCPConnection -State Listen -LocalPort $debugPort -ErrorAction SilentlyContinue).Count){throw 'Existing CDP listener'}
try{
  foreach($release in @(@{tag='v0.3.1-build.1577-g2088ba91';path=$old1577;sha=$expected1577},@{tag='v0.3.1-build.1578-g17a85675';path=$old1578;sha=$expected1578})){
     $url="https://github.com/marcusdhaynes/Minternet/releases/download/$($release.tag)/Minternet-Windows-Portable-$($release.tag).exe"
     Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $release.path
     if((Get-FileHash $release.path -Algorithm SHA256).Hash.ToLowerInvariant() -ne $release.sha){throw 'Published previous EXE digest mismatch'}
  }
  Copy-Item $old1577 $target
  if(!$policyExisted){New-Item -Path $policy -Force | Out-Null}
  $flags="--remote-debugging-port=$debugPort --remote-debugging-address=127.0.0.1"
  New-ItemProperty -Path $policy -Name $exeName -Value $flags -PropertyType String -Force | Out-Null
  $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=$flags
  $env:WEBVIEW2_USER_DATA_FOLDER=$profile
  $env:MNTR_UPGRADE_ROOT=$root
  $env:MNTR_UPGRADE_TARGET=$target
  $env:MNTR_UPGRADE_PREVIOUS=$old1578
  $env:MNTR_UPGRADE_CANDIDATE=$candidate
  $env:MNTR_UPGRADE_HASH=$hash
  $env:MNTR_UPGRADE_ROAMING=$roaming
  $env:MNTR_UPGRADE_CDP="http://127.0.0.1:$debugPort"
  npm install --no-save --no-package-lock playwright@1.56.1
  node qualification/session-durability/verify.mjs
  if($LASTEXITCODE -ne 0){throw 'Exact upgrade session verification failed'}
  "PASS exact candidate session/undo upgrade SHA256=$hash bytes=$((Get-Item $candidate).Length)" | Tee-Object -FilePath $env:GITHUB_STEP_SUMMARY -Append
} finally {
  Get-CimInstance Win32_Process | Where-Object {
    ($_.ExecutablePath -and $_.ExecutablePath.StartsWith($root,[StringComparison]::OrdinalIgnoreCase)) -or
    ($_.Name -eq 'msedgewebview2.exe' -and $_.CommandLine -like "*$profile*") -or
    ($_.CommandLine -like "*--minternet-apply-update*" -and $_.CommandLine -like "*$target*")
  } | ForEach-Object {Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue}
  Start-Sleep -Seconds 1
  Remove-ItemProperty -Path $policy -Name $exeName -ErrorAction SilentlyContinue
  if(!$policyExisted -and (Test-Path $policy) -and (Get-Item $policy).GetValueNames().Length -eq 0){Remove-Item $policy -ErrorAction SilentlyContinue}
  foreach($key in @('WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS','WEBVIEW2_USER_DATA_FOLDER','MNTR_UPGRADE_ROOT','MNTR_UPGRADE_TARGET','MNTR_UPGRADE_PREVIOUS','MNTR_UPGRADE_CANDIDATE','MNTR_UPGRADE_HASH','MNTR_UPGRADE_ROAMING','MNTR_UPGRADE_CDP')){Remove-Item "Env:$key" -ErrorAction SilentlyContinue}
  foreach($dir in @($root,$local,$roaming)){if(Test-Path -LiteralPath $dir){Remove-Item $dir -Recurse -Force}}
}
