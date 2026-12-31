# Qualification only. Prove exact public 1584 rejects an actually displayed
# silent generated player before testing the held repaired executable.
param([switch]$HeldHidden)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
if($env:RUNNER_ENVIRONMENT -ne 'github-hosted'){throw 'Disposable GitHub-hosted runner required'}
if (!(Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
  choco install ffmpeg -y --no-progress
  $env:PATH += ';C:\ProgramData\chocolatey\bin'
}
$baseline=if($HeldHidden){
  Join-Path $env:RUNNER_TEMP 'minternet-portable\Minternet-Portable-x64.exe'
}else{Join-Path $env:RUNNER_TEMP ('minternet-public-1584-'+[guid]::NewGuid().ToString('N')+'.exe')}
$movie=Join-Path $env:RUNNER_TEMP ('minternet-baseline-original-'+[guid]::NewGuid().ToString('N')+'.webm')
$urlMarker=Join-Path $env:RUNNER_TEMP ('minternet-baseline-layout-'+[guid]::NewGuid().ToString('N'))
$server=$null
$p=$null
$stages=$null
try {
  if(!$HeldHidden){
  Invoke-WebRequest -Uri 'https://github.com/marcusdhaynes/Minternet/releases/download/v0.3.1-build.1584-g4a4d4ef7/Minternet-Windows-Portable-v0.3.1-build.1584-g4a4d4ef7.exe' -OutFile $baseline
  if((Get-FileHash $baseline -Algorithm SHA256).Hash -ne '77B4978FE7E2444566DCDFCD15069EB1C56F86C8DCC91B8AF40C0481626E6BA0'){throw 'Baseline bytes not exact public 1584'}
  }else{if(!(Test-Path $baseline)){throw 'Held candidate missing'};Write-Host ('Held hidden-test EXE SHA256 '+(Get-FileHash $baseline -Algorithm SHA256).Hash)}
  node tests/fixtures/generate-stream-format-fixture.cjs $movie
  $env:MINTERNET_STREAM_SMOKE_SPA='1'
  $env:MINTERNET_STREAM_SMOKE_FILE=$movie
  $env:MINTERNET_STREAM_SMOKE_FORMAT='mse'
  $env:MINTERNET_STREAM_SMOKE_LAYOUT=if($HeldHidden){'masked'}else{'fixed'}
  $server=Start-Process node -ArgumentList @('tests/fixtures/stream-video-fixture.cjs',$urlMarker) -PassThru -WindowStyle Hidden
  for($i=0;$i -lt 30 -and !(Test-Path $urlMarker);$i++){Start-Sleep -Milliseconds 200}
  if(!(Test-Path $urlMarker)){throw 'Generated source not ready'}
  $env:MINTERNET_STREAM_SMOKE_URL=(Get-Content $urlMarker -Raw).Trim()
  $p=Start-Process -FilePath $baseline -ArgumentList '--minternet-stream-smoke' -PassThru
  $stages=Join-Path $env:TEMP "minternet-stream-$($p.Id).stages"
  for($i=0;$i -lt 60;$i++){
    $p.Refresh()
    if($p.HasExited){throw 'Exact released baseline exited unexpectedly'}
    if(Test-Path $stages){
      $body=Get-Content $stages -Raw
      if($body -match 'chrome-source-not-playing'){break}
      if($body -match 'chrome-source-playing|chrome-source-row-found'){throw 'Negative control unexpectedly recognized source'}
    }
    Start-Sleep -Seconds 1
  }
  if(!(Test-Path $stages)){throw 'Missing native diagnostic proof'}
  $stageLog=Get-Content $stages -Raw
  $requests=Get-Content "$urlMarker.requests" -Raw
  if($requests -notmatch 'source playing' -or $stageLog -notmatch 'native-source-probe replied=true playing=false' -or $stageLog -notmatch 'chrome-source-not-playing'){throw 'Negative control missing actual native playing/probe evidence'}
  if($HeldHidden){
    if($requests -notmatch 'source layout-not-visible' -or $requests -match 'source layout-visible'){throw 'Held masked source was unexpectedly visible'}
    "PASS exact held Windows EXE: playing but visually clipped fixed video was not discoverable" | Tee-Object -FilePath $env:GITHUB_STEP_SUMMARY -Append
  }else{
    if($requests -notmatch 'source layout-visible' -or $requests -match 'source layout-not-visible'){throw 'Did not establish exact old EXE false-negative on visibly playing video'}
    "PASS baseline reproduction: exact Windows 1584 SHA 77b4978f; source playing and hit-tested visible, actual native Stream failed to discover it" | Tee-Object -FilePath $env:GITHUB_STEP_SUMMARY -Append
  }
} finally {
  if($stages -and (Test-Path $stages)){Get-Content $stages -Tail 100}
  if(Test-Path "$urlMarker.requests"){Get-Content "$urlMarker.requests" -Tail 32}
  if($p -and !$p.HasExited){Stop-Process -Id $p.Id -Force;$p.WaitForExit()}
  if($server -and !$server.HasExited){Stop-Process -Id $server.Id -Force}
  if(!$HeldHidden){Remove-Item $baseline -Force -ErrorAction SilentlyContinue}
  Remove-Item $movie,$urlMarker,"$urlMarker.requests" -Force -ErrorAction SilentlyContinue
  if($stages){Remove-Item $stages -Force -ErrorAction SilentlyContinue}
  Remove-Item Env:MINTERNET_STREAM_SMOKE_SPA,Env:MINTERNET_STREAM_SMOKE_FILE,Env:MINTERNET_STREAM_SMOKE_FORMAT,Env:MINTERNET_STREAM_SMOKE_LAYOUT,Env:MINTERNET_STREAM_SMOKE_URL -ErrorAction SilentlyContinue
}
