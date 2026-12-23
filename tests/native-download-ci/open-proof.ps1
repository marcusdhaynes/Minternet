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
  # Shell-launched PowerShell may not load optional command modules at all.
  # Use the same SHA-256 primitive directly on the selected exact file.
  $stream=[IO.File]::OpenRead($actual)
  $sha=[Security.Cryptography.SHA256]::Create()
  try { $hash=[BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','').ToLowerInvariant() }
  finally { $sha.Dispose();$stream.Dispose() }
  if ($hash -ne $wanted) { throw 'Opened synthetic file bytes differ' }
  # Only hash the selected harmless data. Preflight has its own distinct
  # marker, path and bytes; it can never create the native download proof.
  $kind=if ($result.EndsWith('preflight-open.json')) {'preflight'} else {'download'}
  $proof=[ordered]@{kind=$kind;nonce=$Nonce;path=$actual;sha256=$hash;bytes=([IO.FileInfo]::new($actual)).Length}
  $json=$proof | ConvertTo-Json -Compress
  $utf8=[Text.UTF8Encoding]::new($false)
  if ($result.EndsWith('preflight-open.json')) {
    [IO.File]::WriteAllText($result,$json,$utf8)
  } else {
    [IO.File]::AppendAllText($result,$json+[Environment]::NewLine,$utf8)
  }
} catch {
  [IO.File]::AppendAllText((Join-Path $root 'association-error.log'),$_.Exception.Message+[Environment]::NewLine)
  throw
}
