$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
if($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:RUNNER_TEMP){throw 'Disposable GitHub-hosted Windows runner required'}
if(Test-Path Env:WEBVIEW2_USER_DATA_FOLDER){throw 'Existing WebView2 profile override'}
$roots=@((Join-Path $env:APPDATA 'app.minternet.browser'),(Join-Path $env:LOCALAPPDATA 'app.minternet.browser'))
foreach($path in $roots){if(Test-Path -LiteralPath $path){throw 'Existing Minternet profile: refuse to test'}}
$root=Join-Path $env:RUNNER_TEMP ('minternet-group-restart-'+[guid]::NewGuid().ToString('N'))
$profile=Join-Path $root 'webview2'
$exeName='Minternet-Windows-Portable-v0.3.1-build.1527-g37201894.exe'
$exe=Join-Path $root $exeName
$sha='277b1fdb2a82e8675991975972f4efe0bfc37f011c37f8ac7b00048d560b53bf'
$asset='https://github.com/marcusdhaynes/Minternet/releases/download/v0.3.1-build.1527-g37201894/'+$exeName
$policyPath='HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
$keyExisted=Test-Path -LiteralPath $policyPath
if($keyExisted -and (Get-Item -LiteralPath $policyPath).GetValueNames() -contains $exeName){throw 'Existing executable-specific WebView2 policy: refuse to replace'}
$prepared=$false;$policySet=$false
try {
 New-Item -ItemType Directory -Path $root,$profile | Out-Null
 $prepared=$true
 Invoke-WebRequest -Uri $asset -OutFile $exe
 if((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant() -ne $sha){throw 'Exact release hash mismatch'}
 $openssl=(Get-Command openssl.exe -ErrorAction SilentlyContinue).Source
 if(!$openssl){$openssl=Join-Path $env:ProgramFiles 'Git\usr\bin\openssl.exe'}
 if(!(Test-Path -LiteralPath $openssl)){throw 'OpenSSL unavailable for local test fixture'}
 $env:MINTERNET_TEST_EXE=$exe
 $env:MINTERNET_FIXTURE_KEY=Join-Path $root 'fixture.key'
 $env:MINTERNET_FIXTURE_CERT=Join-Path $root 'fixture.crt'
 & $openssl req -x509 -newkey rsa:2048 -nodes -subj '/CN=127.0.0.1' -days 1 -addext 'subjectAltName=IP:127.0.0.1' -keyout $env:MINTERNET_FIXTURE_KEY -out $env:MINTERNET_FIXTURE_CERT
 $pub=Join-Path $root 'pub.pem'
 $der=Join-Path $root 'pub.der'
 & $openssl x509 -in $env:MINTERNET_FIXTURE_CERT -pubkey -noout -out $pub
 & $openssl pkey -pubin -in $pub -outform DER -out $der
 $spki=[Convert]::ToBase64String([Security.Cryptography.SHA256]::HashData([IO.File]::ReadAllBytes($der)))
 $flags="--remote-debugging-port=9227 --remote-debugging-address=127.0.0.1 --ignore-certificate-errors-spki-list=$spki"
 $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=$flags
 $env:WEBVIEW2_USER_DATA_FOLDER=$profile
 if(!$keyExisted){New-Item -Path $policyPath -Force | Out-Null}
 New-ItemProperty -LiteralPath $policyPath -Name $exeName -Value $flags -PropertyType String | Out-Null
 $policySet=$true
 if((Get-Item -LiteralPath $policyPath).GetValue($exeName) -ne $flags){throw 'Exact executable policy mismatch'}
 Write-Host "Verified exact public EXE SHA256 $sha"
 node tests/windows-published-group-restart.cjs
 if($LASTEXITCODE -ne 0){throw 'Published native group restart test failed'}
} finally{
 try {
   if($prepared){
      Get-CimInstance Win32_Process | Where-Object {$_.ExecutablePath -eq $exe} | ForEach-Object {Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue}
      $pattern=[regex]::Escape($profile)+'(?:[\\/"\s]|$)'
      Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object {$_.CommandLine -and $_.CommandLine -match $pattern} | ForEach-Object {Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue}
      Start-Sleep -Seconds 1
   }
 } finally {
   if($policySet){Remove-ItemProperty -LiteralPath $policyPath -Name $exeName -ErrorAction Stop}
   if(!$keyExisted -and (Test-Path -LiteralPath $policyPath) -and (Get-Item -LiteralPath $policyPath).ValueCount -eq 0 -and (Get-Item -LiteralPath $policyPath).SubKeyCount -eq 0){Remove-Item -LiteralPath $policyPath}
   foreach($key in @('WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS','WEBVIEW2_USER_DATA_FOLDER','MINTERNET_TEST_EXE','MINTERNET_FIXTURE_KEY','MINTERNET_FIXTURE_CERT')){Remove-Item "Env:$key" -ErrorAction SilentlyContinue}
   if($prepared){foreach($path in @($root)+$roots){if(Test-Path -LiteralPath $path){Remove-Item -LiteralPath $path -Recurse -Force}}}
 }
}
