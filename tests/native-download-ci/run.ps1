param([switch]$AssociationPreflightOnly)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:RUNNER_TEMP) { throw 'Disposable GitHub-hosted Windows runner required' }
if (Test-Path Env:WEBVIEW2_USER_DATA_FOLDER) { throw 'Unexpected WebView2 profile override' }
$repo=(Get-Location).Path
# Only the just-built local portable, never a public release or fallback.
if ((git rev-parse HEAD).Trim() -ne $env:GITHUB_SHA) { throw 'Candidate checkout SHA mismatch' }
if (!$AssociationPreflightOnly) {
 $source=(Resolve-Path -LiteralPath (Join-Path $repo 'native\desktop\src-tauri\target\release\minternet_native.exe')).Path
 $packagingCopy=(Resolve-Path -LiteralPath (Join-Path $repo 'native\desktop\Minternet-Portable-x64.exe')).Path
 $expectedExeHash=(Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant()
 $expectedExeSize=(Get-Item -LiteralPath $source).Length
 if ($expectedExeSize -lt 100000 -or $expectedExeSize -ge 50000000) { throw 'Candidate portable size outside release bounds' }
 if((Get-FileHash -LiteralPath $packagingCopy -Algorithm SHA256).Hash.ToLowerInvariant() -ne $expectedExeHash){throw 'Packaging copy differs from built executable'}
}
$root=Join-Path $env:RUNNER_TEMP ('minternet-exact-download-'+[guid]::NewGuid().ToString('N'))
$downloadDir=Join-Path $root 'downloads'
$profile=Join-Path $root 'webview2'
$roaming=Join-Path $env:APPDATA 'app.minternet.browser'
$local=Join-Path $env:LOCALAPPDATA 'app.minternet.browser'
if ((Test-Path -LiteralPath $roaming) -or (Test-Path -LiteralPath $local)) { throw 'Existing Minternet data: refuse to test on this runner' }
$exeName='Minternet-Windows-Candidate-'+[guid]::NewGuid().ToString('N')+'.exe'
$exe=Join-Path $root $exeName
$fixtureName='minternet-native-proof.mntrverify'
$fixtureBytes=[Text.Encoding]::UTF8.GetBytes("Minternet disposable CI native-download proof. No executable data.`n")
$fixtureSha=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($fixtureBytes)).ToLowerInvariant()
$pwshExe=Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
# Keep Windows PowerShell for the existing WinForms/UIA fixture. The shell
# association instead launches the exact full PowerShell 7 runtime path
# the hosted job is already using, independent of the shell's PATH.
$handlerExe=(Resolve-Path -LiteralPath (Join-Path $PSHOME 'pwsh.exe')).Path
if ($PSVersionTable.PSVersion.Major -lt 7 -or !(Test-Path -LiteralPath $handlerExe -PathType Leaf)) {
  throw 'Shell proof requires the exact PowerShell 7 hosted runner runtime'
}

$extKey='HKCU:\Software\Classes\.mntrverify'
$className='Minternet.CI.SyntheticDownload.'+[guid]::NewGuid().ToString('N')
$classKey='HKCU:\Software\Classes\'+$className
if ((Test-Path -LiteralPath $extKey) -or (Test-Path -LiteralPath $classKey)) { throw 'Existing file association: refuse to overwrite' }
$policyPath='HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
$policyName=$exeName
$debugPort=9227
$endpoint="http://127.0.0.1:$debugPort"
$keyExisted=Test-Path -LiteralPath $policyPath
$hadPrior=$false
$prior=$null
if($keyExisted){
 $key=Get-Item -LiteralPath $policyPath
 $hadPrior=$key.GetValueNames() -contains $policyName
 if($hadPrior){throw 'Existing executable-specific WebView2 policy: refuse to replace'}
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
 if (!$AssociationPreflightOnly) {
  Copy-Item -LiteralPath $source -Destination $exe
  function Assert-CandidateBytes {
    foreach($path in @($source,$packagingCopy,$exe)){
      if((Get-Item -LiteralPath $path).Length -ne $expectedExeSize -or
        (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() -ne $expectedExeHash){
        throw 'Candidate executable bytes changed or differ from packaging copy'
      }
    }
  }
  Assert-CandidateBytes
  Write-Host "Verified exact newly built portable EXE SHA256 $expectedExeHash ($expectedExeSize bytes)"
 }
 $env:MINTERNET_TEST_ROOT=$root
 $env:MINTERNET_TEST_FILE=Join-Path $downloadDir $fixtureName
 $env:MINTERNET_TEST_FILE_SHA=$fixtureSha
 # A unique, runner-only harmless association. ShellExecute receives the
 # checked path and launches this proof handler, not the data file itself.
 New-Item -Path $classKey | Out-Null;$createdClass=$true
 Set-Item -LiteralPath $classKey -Value 'Minternet disposable CI proof file'
 foreach($sub in @('shell','shell\open','shell\open\command')){New-Item -Path (Join-Path $classKey $sub) | Out-Null}
 $handler=Join-Path $repo 'tests\native-download-ci\open-proof.ps1'
 # The shell can broker process launch using its own environment. Supply
 # proof inputs explicitly via a unique config, never via inherited vars.
 $proofConfig=Join-Path $root 'association-proof.json'
 $proofNonce=[guid]::NewGuid().ToString('N')
 $env:MINTERNET_TEST_PROOF_NONCE=$proofNonce
 $preflight=Join-Path $root 'association-preflight.mntrverify'
 $preflightBytes=[Text.Encoding]::UTF8.GetBytes("Separate disposable association preflight; not the downloaded fixture.`n")
 [IO.File]::WriteAllBytes($preflight,$preflightBytes)
 $preflightSha=(Get-FileHash -LiteralPath $preflight -Algorithm SHA256).Hash.ToLowerInvariant()
 @{root=$root;nonce=$proofNonce;downloadSha=$fixtureSha;preflightSha=$preflightSha} |
   ConvertTo-Json -Compress | Set-Content -LiteralPath $proofConfig -Encoding UTF8
 $association='"'+$handlerExe+'" -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File "'+$handler+'" -ProofConfig "'+$proofConfig+'" -Nonce "'+$proofNonce+'" -OpenedPath "%1"'
 Set-Item -LiteralPath (Join-Path $classKey 'shell\open\command') -Value $association
 New-Item -Path $extKey | Out-Null;$createdExt=$true
 Set-Item -LiteralPath $extKey -Value $className
 [DownloadFixtureWindows]::SHChangeNotify(0x08000000,0,[IntPtr]::Zero,[IntPtr]::Zero)
 # Qualify the real OS association with a DIFFERENT harmless file before
 # starting Minternet. Neither this shell open nor its marker can satisfy
 # the later proof of a native click on the actual downloaded file.
 if ((Get-Item -LiteralPath $extKey).GetValue('') -ne $className -or
     (Get-Item -LiteralPath (Join-Path $classKey 'shell\open\command')).GetValue('') -ne $association) {
   throw 'Synthetic file association registration readback mismatch'
 }
 $startInfo=New-Object System.Diagnostics.ProcessStartInfo
 $startInfo.FileName=$preflight
 $startInfo.Verb='open'
 $startInfo.UseShellExecute=$true
 $null=[System.Diagnostics.Process]::Start($startInfo)
 $preflightMarker=Join-Path $root 'preflight-open.json'
 $errorMarker=Join-Path $root 'association-error.log'
 $preflightProof=$null
 for($i=0;$i -lt 60;$i++){
   if(Test-Path -LiteralPath $errorMarker){throw ('Shell association preflight handler error: '+(Get-Content -LiteralPath $errorMarker -Raw))}
   if(Test-Path -LiteralPath $preflightMarker){
     try {$preflightProof=Get-Content -LiteralPath $preflightMarker -Raw | ConvertFrom-Json;break} catch {}
   }
   Start-Sleep -Milliseconds 500
 }
 if(!$preflightProof -or ![StringComparer]::OrdinalIgnoreCase.Equals($preflightProof.path,$preflight) -or
    $preflightProof.kind -cne 'preflight' -or $preflightProof.nonce -cne $proofNonce -or
    $preflightProof.sha256 -ne $preflightSha -or $preflightProof.bytes -ne $preflightBytes.Length){
   throw 'Synthetic OS association preflight did not open the correct distinct file'
 }
 if(Test-Path -LiteralPath (Join-Path $root 'opened.jsonl')){throw 'Preflight unexpectedly created native-download proof'}
 Write-Host "PASS independent ShellExecute association preflight; distinct file SHA256 $preflightSha"
 # Run the exact external drop receiver hash function on the DISTINCT
 # preflight file using the same legacy Windows PowerShell runtime as
 # the actual UIA/WinForms drop. This cannot produce dropped.json.
 $savedFile=$env:MINTERNET_TEST_FILE;$savedSha=$env:MINTERNET_TEST_FILE_SHA
 try {
   $env:MINTERNET_TEST_FILE=$preflight;$env:MINTERNET_TEST_FILE_SHA=$preflightSha
   & $pwshExe -NoProfile -NonInteractive -STA -ExecutionPolicy Bypass -File (Join-Path $repo 'tests\native-download-ci\drop-target.ps1') -HashPreflightOnly
   if($LASTEXITCODE -ne 0){throw 'External drop receiver hash preflight failed'}
 } finally {
   $env:MINTERNET_TEST_FILE=$savedFile;$env:MINTERNET_TEST_FILE_SHA=$savedSha
 }
 $receiverProof=Get-Content -LiteralPath (Join-Path $root 'drop-hash-preflight.json') -Raw | ConvertFrom-Json
 if($receiverProof.kind -cne 'receiver-hash-preflight' -or
    ![StringComparer]::OrdinalIgnoreCase.Equals($receiverProof.path,$preflight) -or
    $receiverProof.sha256 -ne $preflightSha -or $receiverProof.bytes -ne $preflightBytes.Length){
   throw 'External drop receiver preflight hash or byte length mismatch'
 }
 if(Test-Path -LiteralPath (Join-Path $root 'dropped.json')){throw 'Receiver preflight unexpectedly created actual OS drop proof'}
 Write-Host "PASS external receiver hash preflight; distinct synthetic SHA256 $preflightSha, bytes $($receiverProof.bytes)"
 if ($AssociationPreflightOnly) {
   # Actual preflight-only proof, no application launch or release metadata.
   # Finally still removes the synthetic association, config and directory.
   return
 }
 # Fresh UDF is valid here: no extensions are installed or seeded in the
 # fresh hosted runner, so trusted chrome/site use the same native options.
 $env:WEBVIEW2_USER_DATA_FOLDER=$profile
 # Use the same fixed, test-only loopback endpoint and one ephemeral SPKI
 # certificate exception that passed the exact grouped restart qualification.
 if(@(Get-NetTCPConnection -State Listen -LocalPort $debugPort -ErrorAction SilentlyContinue).Count -ne 0){throw 'Pre-existing CDP listener; refuse to attach'}
 $openssl=(Get-Command openssl.exe -ErrorAction SilentlyContinue).Source
 if(!$openssl){$openssl=Join-Path $env:ProgramFiles 'Git\usr\bin\openssl.exe'}
 if(!(Test-Path -LiteralPath $openssl)){throw 'OpenSSL unavailable for local HTTPS test fixture'}
 $env:MINTERNET_FIXTURE_KEY=Join-Path $root 'fixture.key'
 $env:MINTERNET_FIXTURE_CERT=Join-Path $root 'fixture.crt'
 & $openssl req -x509 -newkey rsa:2048 -nodes -subj '/CN=127.0.0.1' -days 1 -addext 'subjectAltName=IP:127.0.0.1' -keyout $env:MINTERNET_FIXTURE_KEY -out $env:MINTERNET_FIXTURE_CERT
 $pub=Join-Path $root 'pub.pem';$der=Join-Path $root 'pub.der'
 & $openssl x509 -in $env:MINTERNET_FIXTURE_CERT -pubkey -noout -out $pub
 & $openssl pkey -pubin -in $pub -outform DER -out $der
 $spki=[Convert]::ToBase64String([Security.Cryptography.SHA256]::HashData([IO.File]::ReadAllBytes($der)))
 $flags="--remote-debugging-port=$debugPort --remote-debugging-address=127.0.0.1 --ignore-certificate-errors-spki-list=$spki"
 $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=$flags
 if (!$keyExisted){New-Item -Path $policyPath -Force | Out-Null}
 New-ItemProperty -LiteralPath $policyPath -Name $policyName -Value $flags -PropertyType String -Force | Out-Null
 $policySet=$true
 if((Get-Item -LiteralPath $policyPath).GetValue($policyName) -ne $flags){throw 'Exact-executable test policy mismatch'}
 $targetScript=Join-Path $repo 'tests\native-download-ci\drop-target.ps1'
 $targetStdout=Join-Path $root 'target-stdout.txt';$targetStderr=Join-Path $root 'target-stderr.txt'
 $target=Start-Process -FilePath $pwshExe -ArgumentList ('-NoProfile -NonInteractive -STA -ExecutionPolicy Bypass -File "'+$targetScript+'"') -RedirectStandardOutput $targetStdout -RedirectStandardError $targetStderr -PassThru
 $app=Start-Process -FilePath $exe -PassThru
 $exactProc=Get-CimInstance Win32_Process -Filter "ProcessId=$($app.Id)"
 if(!$exactProc -or ![StringComparer]::OrdinalIgnoreCase.Equals($exactProc.ExecutablePath,$exe)){throw 'Launched process is not exact built executable'}
 $profilePattern=[regex]::Escape($profile)+'(?:[\\/"\s]|$)'
 $ready=$false;$cdpReady=$false;$windowReady=$false;$targetReady=$false;$cdpStatus='no listener';$lastObservation=''
 for($i=0;$i -lt 90;$i++){
    $app.Refresh();$target.Refresh()
    if($app.HasExited){throw "Exact EXE exited before native download qualification; code $($app.ExitCode)"}
    if($target.HasExited){throw "Independent WinForms target exited before readiness; code $($target.ExitCode)"}
    $windowReady=$app.MainWindowHandle -ne [IntPtr]::Zero
    $targetReady=$false
    $targetReadyFile=Join-Path $root 'target-ready.json'
    if(Test-Path -LiteralPath $targetReadyFile){
      try {
        $targetProof=Get-Content -LiteralPath $targetReadyFile -Raw | ConvertFrom-Json
        $targetReady=($targetProof.pid -eq $target.Id -and $targetProof.x -ge 0 -and $targetProof.y -ge 0 -and $targetProof.screenWidth -ge 1000 -and $targetProof.screenHeight -ge 480)
      } catch {$targetReady=$false}
    }
    $cdpReady=$false;$cdpStatus='no listener'
    $listeners=@(Get-NetTCPConnection -State Listen -LocalPort $debugPort -ErrorAction SilentlyContinue)
    if($listeners.Count){
      # Inspect ownership before attaching to CDP, never inspect an unrelated
      # browser. Wry's listener belongs to the fresh WebView2 runtime process.
      foreach($listener in $listeners){
        if($listener.LocalAddress -notin @('127.0.0.1','::1')){throw 'Non-loopback CDP listener; refuse to attach'}
        $owner=Get-CimInstance Win32_Process -Filter "ProcessId=$($listener.OwningProcess)"
        if(!$owner -or $owner.Name -ine 'msedgewebview2.exe' -or !$owner.CommandLine -or $owner.CommandLine -notmatch $profilePattern){throw 'CDP listener is not this exact fresh WebView2 profile; refuse to attach'}
      }
      try {
        $version=Invoke-RestMethod "$endpoint/json/version" -TimeoutSec 2
        if(!$version.webSocketDebuggerUrl){$cdpStatus='version missing browser WebSocket'}
        else {
          $ws=[uri]$version.webSocketDebuggerUrl
          if($ws.Scheme -ne 'ws' -or $ws.Host -ne '127.0.0.1' -or $ws.Port -ne $debugPort){throw 'CDP browser WebSocket is not exact loopback endpoint'}
          $list=@(Invoke-RestMethod "$endpoint/json/list" -TimeoutSec 2)
          $cdpReady=$true;$cdpStatus="WebView2 $($version.Browser); $($list.Count) targets"
        }
      } catch {$cdpStatus=$_.Exception.Message;$cdpReady=$false}
    }
    $obs="window=$windowReady HWND=$($app.MainWindowHandle) appPID=$($app.Id) targetPID=$($target.Id) targetReady=$targetReady CDP=$cdpStatus"
    if($obs -ne $lastObservation -or ($i % 10) -eq 0){Write-Host "Readiness $i : $obs";$lastObservation=$obs}
    if($windowReady -and $targetReady -and $cdpReady){$ready=$true;break}
    Start-Sleep -Seconds 1
 }
 if(!$ready){throw "Native readiness failed: window=$windowReady, target=$targetReady, CDP=$cdpReady ($cdpStatus)"}
 $env:MINTERNET_TEST_CDP=$endpoint
 Write-Host "Exact native endpoint and independent WinForms target ready: app PID $($app.Id), target PID $($target.Id), CDP $endpoint"
 $env:MINTERNET_TEST_BROWSER_PID=[string]$app.Id
 $area=[Windows.Forms.Screen]::PrimaryScreen.WorkingArea
 [void][DownloadFixtureWindows]::ShowWindow($app.MainWindowHandle,9)
 if(![DownloadFixtureWindows]::MoveWindow($app.MainWindowHandle,$area.X,$area.Y,[int]($area.Width*0.67),[int]($area.Height*0.93),$true)){throw 'Could not position native browser beside external target'}
 [void][DownloadFixtureWindows]::SetForegroundWindow($app.MainWindowHandle)
 Start-Sleep -Seconds 1
 node tests/native-download-ci/verify.mjs
 if($LASTEXITCODE -ne 0){throw 'Exact native download qualification failed'}
 Assert-CandidateBytes
} finally {
 try {
    if($prepared){
      foreach($log in @('target-stdout.txt','target-stderr.txt','association-error.log')){
        $p=Join-Path $root $log
        if(Test-Path -LiteralPath $p){Write-Host "Target $log :"; Get-Content -LiteralPath $p -Tail 40 | Write-Host}
      }
    }
    if($null -ne $app){Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue}
    if($null -ne $target){Stop-Process -Id $target.Id -Force -ErrorAction SilentlyContinue}
    if($prepared -and !$AssociationPreflightOnly){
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
      if(!$AssociationPreflightOnly -and !$keyExisted -and (Test-Path -LiteralPath $policyPath) -and (Get-Item -LiteralPath $policyPath).ValueCount -eq 0 -and (Get-Item -LiteralPath $policyPath).SubKeyCount -eq 0){Remove-Item -LiteralPath $policyPath}
    } finally {
      if($createdExt){Remove-Item -LiteralPath $extKey -Recurse -Force}
      if($createdClass){Remove-Item -LiteralPath $classKey -Recurse -Force}
      [DownloadFixtureWindows]::SHChangeNotify(0x08000000,0,[IntPtr]::Zero,[IntPtr]::Zero)
      foreach($key in @('WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS','WEBVIEW2_USER_DATA_FOLDER','MINTERNET_TEST_ROOT','MINTERNET_TEST_FILE','MINTERNET_TEST_FILE_SHA','MINTERNET_TEST_PROOF_NONCE','MINTERNET_TEST_CDP','MINTERNET_TEST_BROWSER_PID','MINTERNET_FIXTURE_KEY','MINTERNET_FIXTURE_CERT')){Remove-Item "Env:$key" -ErrorAction SilentlyContinue}
      # These exact app-specific data roots were confirmed absent at start.
      if($prepared){foreach($dir in @($root,$local,$roaming)){if(Test-Path -LiteralPath $dir){Remove-Item -LiteralPath $dir -Recurse -Force}}}
      if(($createdExt -and (Test-Path -LiteralPath $extKey)) -or ($createdClass -and (Test-Path -LiteralPath $classKey))){throw 'CI synthetic association cleanup failed'}
    }
 }
}

foreach($path in @($source,$packagingCopy)){
  if((Get-Item -LiteralPath $path).Length -ne $expectedExeSize -or
    (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() -ne $expectedExeHash){
    throw 'Qualified candidate bytes changed during cleanup'
  }
}
if((Test-Path -LiteralPath $local) -or (Test-Path -LiteralPath $roaming)){throw 'Candidate test left Minternet profile data'}
"sha256=$expectedExeHash" >> $env:GITHUB_OUTPUT
"PASS: exact built portable SHA-256 $expectedExeHash completed native downloads, actual filename click and CF_HDROP file drag." >> $env:GITHUB_STEP_SUMMARY
