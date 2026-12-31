param([switch]$ProductionGate,[switch]$PreviousOnly)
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
$candidate=if($PreviousOnly){$old1578}else{(Resolve-Path 'native/desktop/src-tauri/target/release/minternet_native.exe').Path}
$hash=if($PreviousOnly){'166d12e131004e744053a9cfabb7ceb9814afaf0693ca29ec7b9a68f6670e5ad'}else{(Get-FileHash $candidate -Algorithm SHA256).Hash.ToLowerInvariant()}
$expected1577='ea9f8218b10a30a1158799e14db46f61440f71ac929bf94edef25333bd43a889'
$expected1578='166d12e131004e744053a9cfabb7ceb9814afaf0693ca29ec7b9a68f6670e5ad'
$policy='HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
$policyExisted=Test-Path $policy
if($policyExisted -and (Get-Item $policy).GetValueNames() -contains $exeName){throw 'Unexpected existing exact executable policy'}
$debugPort=9228
if(@(Get-NetTCPConnection -State Listen -LocalPort $debugPort -ErrorAction SilentlyContinue).Count){throw 'Existing CDP listener'}
try{
  if($ProductionGate){
    if(!$env:GH_TOKEN){throw 'Production previous-release metadata requires the GitHub read token'}
    $latest=gh api repos/marcusdhaynes/Minternet/releases/latest | ConvertFrom-Json
    $tag=[string]$latest.tag_name
    if($latest.draft -or $latest.prerelease -or $tag -notmatch '^v\d+\.\d+\.\d+-build\.\d+-g[0-9a-f]{8}$'){throw 'No verified previous Windows release'}
    $name="Minternet-Windows-Portable-$tag.exe"
    $base="https://github.com/marcusdhaynes/Minternet/releases/download/$tag"
    $asset=@($latest.assets | Where-Object {$_.name -eq $name -and $_.browser_download_url -eq "$base/$name"})
    if($asset.Count -ne 1 -or $asset[0].size -lt 100000 -or $asset[0].size -ge 50000000){throw 'Previous release asset metadata mismatch'}
    $sums=Join-Path $root 'previous.SHA256SUMS.txt'
    Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS.txt" -OutFile $sums
    $line=@(Get-Content $sums | Where-Object { $_ -match ('^[0-9a-fA-F]{64}\s+'+[regex]::Escape($name)+'$') })
    if($line.Count -ne 1){throw 'Previous release checksum missing'}
    $expected1577=($line[0] -split '\s+')[0].ToLowerInvariant()
    if($asset[0].digest -and $asset[0].digest -ne ("sha256:"+$expected1577)){throw 'Previous release digest differs from checksum'}
    Invoke-WebRequest -UseBasicParsing -Uri "$base/$name" -OutFile $old1577
    if((Get-FileHash $old1577 -Algorithm SHA256).Hash.ToLowerInvariant() -ne $expected1577){throw 'Previous release download hash mismatch'}
    $env:MNTR_UPGRADE_PRODUCTION='1';$env:MNTR_UPGRADE_START_SHA=$expected1577;$env:MNTR_UPGRADE_START_TAG=$tag
  }else{
    foreach($release in @(@{tag='v0.3.1-build.1577-g2088ba91';path=$old1577;sha=$expected1577},@{tag='v0.3.1-build.1578-g17a85675';path=$old1578;sha=$expected1578})){
      $url="https://github.com/marcusdhaynes/Minternet/releases/download/$($release.tag)/Minternet-Windows-Portable-$($release.tag).exe"
      Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $release.path
      if((Get-FileHash $release.path -Algorithm SHA256).Hash.ToLowerInvariant() -ne $release.sha){throw 'Published previous EXE digest mismatch'}
    }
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
  if(!(Test-Path 'node_modules/playwright/package.json')){npm install --no-save --no-package-lock playwright@1.56.1}
  if($PreviousOnly){$env:MNTR_UPGRADE_PREVIOUS_ONLY='1'}
  node qualification/session-durability/verify.mjs
  if($LASTEXITCODE -ne 0){throw 'Exact upgrade session verification failed'}
  "PASS exact candidate session/undo upgrade SHA256=$hash bytes=$((Get-Item $candidate).Length)" | Tee-Object -FilePath $env:GITHUB_STEP_SUMMARY -Append
} finally {
  # Use only the qualification's unique executable basename and temp root
  # GUID: Windows process paths can report long names instead of TEMP aliases.
  $rootLeaf=Split-Path $root -Leaf
  for($i=0;$i -lt 5;$i++){
    Get-Process -Name ([System.IO.Path]::GetFileNameWithoutExtension($exeName)) -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Get-CimInstance Win32_Process | Where-Object {
      ($_.ExecutablePath -and $_.ExecutablePath -like "*$rootLeaf*") -or
      ($_.Name -eq 'msedgewebview2.exe' -and $_.CommandLine -like "*$rootLeaf*") -or
      ($_.Name -eq 'verified-update-helper.exe' -and $_.CommandLine -like "*$exeName*")
    } | ForEach-Object {Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue}
    Start-Sleep -Milliseconds 700
  }
  Remove-ItemProperty -Path $policy -Name $exeName -ErrorAction SilentlyContinue
  if(!$policyExisted -and (Test-Path $policy) -and (Get-Item $policy).GetValueNames().Length -eq 0){Remove-Item $policy -ErrorAction SilentlyContinue}
  foreach($key in @('WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS','WEBVIEW2_USER_DATA_FOLDER','MNTR_UPGRADE_ROOT','MNTR_UPGRADE_TARGET','MNTR_UPGRADE_PREVIOUS','MNTR_UPGRADE_CANDIDATE','MNTR_UPGRADE_HASH','MNTR_UPGRADE_ROAMING','MNTR_UPGRADE_CDP','MNTR_UPGRADE_PRODUCTION','MNTR_UPGRADE_START_SHA','MNTR_UPGRADE_START_TAG')){Remove-Item "Env:$key" -ErrorAction SilentlyContinue}
  foreach($dir in @($root,$local,$roaming)){
    for($i=0;$i -lt 10 -and (Test-Path -LiteralPath $dir);$i++){
      Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
      Start-Sleep -Milliseconds 500
    }
    if(Test-Path -LiteralPath $dir){throw 'Synthetic runner cleanup did not finish; refuse reuse'}
  }
}
