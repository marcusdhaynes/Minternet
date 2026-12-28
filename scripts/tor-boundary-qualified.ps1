param([Parameter(Mandatory=$true)][string]$Exe)
$ErrorActionPreference='Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted'){throw 'Disposable hosted runner only'}
$exePath=(Resolve-Path -LiteralPath $Exe).Path
$p=Start-Process -FilePath $exePath -ArgumentList '--minternet-tor-boundary-smoke' -PassThru
$passed=Join-Path $env:TEMP "minternet-tor-boundary-$($p.Id).ok"
$failed=Join-Path $env:TEMP "minternet-tor-boundary-$($p.Id).failed"
try {
  for($i=0;$i -lt 600;$i++){
    if(Test-Path -LiteralPath $failed){throw "Tor boundary fixture failed: $(Get-Content -LiteralPath $failed -Raw)"}
    if(Test-Path -LiteralPath $passed){break}
    $p.Refresh()
    if($p.HasExited){throw 'Native Tor boundary fixture exited before proof'}
    Start-Sleep -Seconds 1
  }
  if(!(Test-Path -LiteralPath $passed)){throw 'Native Tor boundary fixture timed out'}
  $proof=Get-Content -LiteralPath $passed -Raw
  if($proof -notmatch 'PASS: real native Tor tabs isolated cookie/localStorage/sessionStorage' -or
     $proof -notmatch 'explicit fresh-site and address-bar routes; new identity reset; ordinary profile unchanged'){
    throw "Invalid Tor boundary proof: $proof"
  }
  Write-Host $proof
  "$proof" >> $env:GITHUB_STEP_SUMMARY
} finally {
  $p.Refresh()
  if(!$p.HasExited){Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue}
  Remove-Item $passed,$failed -Force -ErrorAction SilentlyContinue
}
