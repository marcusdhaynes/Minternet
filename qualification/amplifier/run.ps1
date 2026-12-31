$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Disposable hosted Windows runner only' }
if ((git rev-parse HEAD).Trim() -ne $env:GITHUB_SHA) { throw 'Exact candidate SHA mismatch' }
if (Test-Path Env:WEBVIEW2_USER_DATA_FOLDER) { throw 'Unexpected active profile override' }
$local=Join-Path $env:LOCALAPPDATA 'app.minternet.browser'
$roaming=Join-Path $env:APPDATA 'app.minternet.browser'
if ((Test-Path $local) -or (Test-Path $roaming)) { throw 'Existing Minternet data: refuse qualification' }
$exe=(Resolve-Path 'native/desktop/src-tauri/target/release/minternet_native.exe').Path
$expected=(Get-FileHash $exe -Algorithm SHA256).Hash
$root=Join-Path $env:RUNNER_TEMP ('minternet-amplifier-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root | Out-Null
$profile=Join-Path $root 'profile'
$name='Minternet-Audio-Candidate-'+[guid]::NewGuid().ToString('N')+'.exe'
$copy=Join-Path $root $name
Copy-Item $exe $copy
if ((Get-FileHash $copy).Hash -ne $expected) {throw 'Candidate bytes mismatch'}
if ((Get-Item $copy).Length -gt 50000000) {throw 'Portable too large'}
$port=9228
if (@(Get-NetTCPConnection -State Listen -LocalPort $port -ErrorAction SilentlyContinue).Count) {throw 'CDP port already used'}
$endpoint="http://127.0.0.1:$port"
$policy='HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
$existed=Test-Path $policy
if ($existed -and (Get-Item $policy).GetValueNames() -contains $name) {throw 'Exact-executable policy already exists'}
$flags="--remote-debugging-port=$port --remote-debugging-address=127.0.0.1"
$app=$null
try {
 if (!$existed) { New-Item -Path $policy -Force | Out-Null }
 New-ItemProperty -Path $policy -Name $name -Value $flags -PropertyType String -Force | Out-Null
 $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=$flags
 $env:WEBVIEW2_USER_DATA_FOLDER=$profile
 $env:MINTERNET_AUDIO_CDP=$endpoint
 $app=Start-Process -FilePath $copy -ArgumentList '--minternet-smoke' -PassThru
 $ready=$false
 for ($i=0;$i -lt 90;$i++) {
  Start-Sleep -Milliseconds 500
  $app.Refresh();if ($app.HasExited) {throw 'Exact candidate exited'}
  $listeners=@(Get-NetTCPConnection -State Listen -LocalPort $port -ErrorAction SilentlyContinue)
  if (!$listeners.Count) {continue}
  foreach ($listener in $listeners) {
   $process=Get-CimInstance Win32_Process -Filter "ProcessId=$($listener.OwningProcess)"
   if ($process.Name -ne 'msedgewebview2.exe' -or $process.CommandLine -notlike "*$profile*" -or $listener.LocalAddress -notin @('127.0.0.1','::1')) {throw 'CDP listener is not scoped to isolated candidate'}
  }
  try {$null=Invoke-RestMethod "$endpoint/json/version" -TimeoutSec 2;$ready=$true;break} catch {}
 }
 if (!$ready) {throw 'Exact WebView2 CDP did not become ready'}
 node qualification/amplifier/measure.mjs
 if ($LASTEXITCODE -ne 0) {throw 'Native PCM measurement failed'}
 "PASS exact portable SHA256=$expected bytes=$((Get-Item $copy).Length)" | Tee-Object -FilePath $env:GITHUB_STEP_SUMMARY -Append
} finally {
 if ($app -and !$app.HasExited) {Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue}
 Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object {$_.CommandLine -like "*$profile*"} | ForEach-Object {Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue}
 Start-Sleep -Seconds 1
 Remove-ItemProperty -Path $policy -Name $name -ErrorAction SilentlyContinue
 if (!$existed -and (Test-Path $policy) -and (Get-Item $policy).GetValueNames().Length -eq 0) {Remove-Item $policy -ErrorAction SilentlyContinue}
 foreach ($key in @('WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS','WEBVIEW2_USER_DATA_FOLDER','MINTERNET_AUDIO_CDP')) {Remove-Item "Env:$key" -ErrorAction SilentlyContinue}
 foreach($dir in @($root,$local,$roaming)){if(Test-Path -LiteralPath $dir){Remove-Item -LiteralPath $dir -Recurse -Force}}
 if ((Test-Path $local) -or (Test-Path $roaming)) {throw 'Native amplifier test left a Minternet profile'}
 if ((Get-FileHash $exe -Algorithm SHA256).Hash -ne $expected) {throw 'Original executable bytes changed during qualification'}
}
