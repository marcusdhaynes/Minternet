param(
 [Parameter(Mandatory=$true)][string]$ProofConfig,
 [Parameter(Mandatory=$true)][string]$Nonce,
 [Parameter(Mandatory=$true)][string]$OpenedPath
)
$ErrorActionPreference='Stop'
# ShellExecute can delegate process creation to the Windows shell. The
# handler must NOT depend on the caller's process-only environment. The
# hosted-runner setup creates this unique, nonce-bound configuration.
$configPath=[IO.Path]::GetFullPath($ProofConfig)
$root=Split-Path -Parent $configPath
if ((Split-Path -Leaf $root) -notmatch '^minternet-exact-download-[0-9a-f]{32}$' -or
    (Split-Path -Leaf $configPath) -ne 'association-proof.json' -or
    $Nonce -notmatch '^[0-9a-f]{32}$') { throw 'Invalid disposable association proof location' }
$config=Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json
if ($config.nonce -cne $Nonce -or $config.root -cne $root) { throw 'Association proof nonce/root mismatch' }
$expected=[IO.Path]::GetFullPath((Join-Path $root 'downloads\minternet-native-proof.mntrverify'))
$preflight=[IO.Path]::GetFullPath((Join-Path $root 'association-preflight.mntrverify'))
$actual=[IO.Path]::GetFullPath($OpenedPath)
try {
  if ([StringComparer]::OrdinalIgnoreCase.Equals($expected,$actual)) {
    $wanted=$config.downloadSha
    $result=Join-Path $root 'opened.jsonl'
  } elseif ([StringComparer]::OrdinalIgnoreCase.Equals($preflight,$actual)) {
    $wanted=$config.preflightSha
    $result=Join-Path $root 'preflight-open.json'
  } else { throw 'Open handler received wrong synthetic file' }
  if ($wanted -notmatch '^[0-9a-f]{64}$' -or ![IO.File]::Exists($actual)) { throw 'Synthetic proof file/hash missing' }
  $hash=(Get-FileHash -LiteralPath $actual -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($hash -ne $wanted) { throw 'Opened synthetic file bytes differ' }
  # Only hash the selected harmless data. Preflight has its own distinct
  # marker, path and bytes; it can never create the native download proof.
  $proof=[ordered]@{path=$actual;sha256=$hash;bytes=(Get-Item -LiteralPath $actual).Length}
  if ($result.EndsWith('preflight-open.json')) {
    $proof | ConvertTo-Json -Compress | Set-Content -LiteralPath $result -Encoding UTF8
  } else {
    $proof | ConvertTo-Json -Compress | Add-Content -LiteralPath $result -Encoding UTF8
  }
} catch {
  $_.Exception.Message | Add-Content -LiteralPath (Join-Path $root 'association-error.log') -Encoding UTF8
  throw
}
