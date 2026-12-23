param([Parameter(Mandatory=$true)][string]$OpenedPath)
$ErrorActionPreference='Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:MINTERNET_TEST_ROOT) { throw 'Disposable hosted runner only' }
$expected=[IO.Path]::GetFullPath($env:MINTERNET_TEST_FILE)
$actual=[IO.Path]::GetFullPath($OpenedPath)
if (![StringComparer]::OrdinalIgnoreCase.Equals($expected,$actual)) { throw 'Open handler received wrong synthetic file' }
if (![IO.File]::Exists($actual)) { throw 'Synthetic file is missing' }
$hash=(Get-FileHash -LiteralPath $actual -Algorithm SHA256).Hash.ToLowerInvariant()
if ($hash -ne $env:MINTERNET_TEST_FILE_SHA) { throw 'Opened synthetic file bytes differ' }
# The associated handler only hashes the selected harmless data; it never executes it.
$proof=[ordered]@{path=$actual;sha256=$hash;bytes=(Get-Item -LiteralPath $actual).Length}
$proof | ConvertTo-Json -Compress | Add-Content -LiteralPath (Join-Path $env:MINTERNET_TEST_ROOT 'opened.jsonl') -Encoding UTF8
