# Held/production exact packaged foreground SPA + original silent finite media.
# This never opens public videos, accesses user profiles or weakens the existing
# live/inactive background media and capture-latency qualification.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Disposable GitHub-hosted runner required' }
$exe = "$env:RUNNER_TEMP\minternet-portable\Minternet-Portable-x64.exe"
if (!(Test-Path $exe)) { throw 'Missing exact portable candidate' }
if (!(Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
  choco install ffmpeg -y --no-progress
  $env:PATH += ';C:\ProgramData\chocolatey\bin'
}
$movie = Join-Path $env:RUNNER_TEMP ('minternet-stream-original-' + [guid]::NewGuid().ToString('N') + '.webm')
try {
  node tests/fixtures/generate-stream-format-fixture.cjs $movie
  $env:MINTERNET_STREAM_SMOKE_SPA = '1'
  $env:MINTERNET_STREAM_SMOKE_FILE = $movie
  foreach ($layout in @('normal','fixed','absolute','root')) {
  $env:MINTERNET_STREAM_SMOKE_LAYOUT = $layout
  foreach ($format in @('url','blob','mse')) {
    if (($layout -eq 'fixed' -and $format -ne 'mse') -or ($layout -eq 'absolute' -and $format -ne 'url') -or ($layout -eq 'root' -and $format -ne 'url')) {continue}
    $env:MINTERNET_STREAM_SMOKE_FORMAT = $format
    $urlMarker = Join-Path $env:RUNNER_TEMP ('minternet-stream-format-' + [guid]::NewGuid().ToString('N'))
    $server = Start-Process node -ArgumentList @('tests/fixtures/stream-video-fixture.cjs',$urlMarker) -PassThru -WindowStyle Hidden
    $p = $null
    $marker = $null
    $stopped = $null
    $stages = $null
    try {
      for ($i=0;$i -lt 30 -and !(Test-Path $urlMarker);$i++){Start-Sleep -Milliseconds 200}
      if (!(Test-Path $urlMarker)) {throw 'Generated finite source did not start'}
      $env:MINTERNET_STREAM_SMOKE_URL = (Get-Content $urlMarker -Raw).Trim()
      $p = Start-Process -FilePath $exe -ArgumentList '--minternet-stream-smoke' -PassThru
      $marker = Join-Path $env:TEMP "minternet-stream-$($p.Id).ok"
      $stopped = Join-Path $env:TEMP "minternet-stream-$($p.Id).stopped"
      $stages = Join-Path $env:TEMP "minternet-stream-$($p.Id).stages"
      for ($i=0;$i -lt 60;$i++){
        $p.Refresh()
        if ($p.HasExited) {throw 'Minternet exited during active SPA format fixture'}
        if ((Test-Path $marker) -and (Test-Path $stopped)) {break}
        Start-Sleep -Seconds 1
      }
      if (!(Test-Path $marker) -or !(Test-Path $stopped)) {throw "Decoded finite $format frames or cleanup missing"}
      $proof = Get-Content $marker -Raw
      $cleanup = Get-Content $stopped -Raw
      $stageLog = Get-Content $stages -Raw
      if ($proof -notmatch 'Live decoded frames' -or $proof -notmatch 'foreground source true' -or
          $proof -notmatch 'seek checked true' -or $proof -notmatch "format source $format" -or
          $cleanup -notmatch 'original source video still playing') {throw "Incorrect active SPA $format proof"}
      if ($stageLog -notmatch 'native-source-spa-cache-stale') { throw "Did not observe the actual SPA URL race for $format" }
      if ((Get-Content "$urlMarker.requests" -Raw) -notmatch 'spa-route-changed') {throw 'Missing actual same-document route change'}
      if ($layout -ne 'normal' -and (Get-Content "$urlMarker.requests" -Raw) -notmatch 'source layout-visible') {throw 'Missing actual visible layout hit-test proof'}
      "PASS active SPA $format $layout (including stale address-bar model): $proof; $cleanup" | Tee-Object -FilePath $env:GITHUB_STEP_SUMMARY -Append
    } finally {
      if ($stages -and (Test-Path $stages)) {Write-Host "Synthetic $format stages:";Get-Content $stages -Tail 160}
      if (Test-Path "$urlMarker.requests") {Get-Content "$urlMarker.requests" -Tail 32}
      if ($p -and !$p.HasExited) {Stop-Process -Id $p.Id -Force; $p.WaitForExit()}
      if (!$server.HasExited) {Stop-Process -Id $server.Id -Force}
      Remove-Item $urlMarker,"$urlMarker.requests" -Force -ErrorAction SilentlyContinue
      foreach ($f in @($marker,$stopped,$stages)) {if ($f) {Remove-Item $f -Force -ErrorAction SilentlyContinue}}
      Remove-Item Env:MINTERNET_STREAM_SMOKE_URL -ErrorAction SilentlyContinue
    }
  }
  }
} finally {
  Remove-Item Env:MINTERNET_STREAM_SMOKE_LAYOUT -ErrorAction SilentlyContinue
  Remove-Item Env:MINTERNET_STREAM_SMOKE_SPA,Env:MINTERNET_STREAM_SMOKE_FILE,Env:MINTERNET_STREAM_SMOKE_FORMAT -ErrorAction SilentlyContinue
  Remove-Item $movie -Force -ErrorAction SilentlyContinue
}
