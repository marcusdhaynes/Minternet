param([switch]$HashPreflightOnly)
$ErrorActionPreference='Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:MINTERNET_TEST_ROOT) { throw 'Disposable hosted runner only' }
function Measure-ExactFixture([string]$actual) {
    $expected=[IO.Path]::GetFullPath($env:MINTERNET_TEST_FILE)
    $actual=[IO.Path]::GetFullPath($actual)
    if (![StringComparer]::OrdinalIgnoreCase.Equals($expected,$actual)) { throw 'Drop was not exact synthetic file' }
    # This independent Windows PowerShell process may not load optional
    # command modules. Hash and measure the same validated byte stream.
    $stream=[IO.File]::OpenRead($actual)
    try {
        $sha=[Security.Cryptography.SHA256]::Create()
        try {
            $bytes=$stream.Length
            $digest=[BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','').ToLowerInvariant()
        } finally { $sha.Dispose() }
    } finally { $stream.Dispose() }
    if ($digest -ne $env:MINTERNET_TEST_FILE_SHA) { throw 'Dropped bytes differ' }
    return [ordered]@{path=$actual;sha256=$digest;bytes=$bytes}
}
if ($HashPreflightOnly) {
    # Exercise the exact hashing function in the actual external receiver
    # runtime on a DISTINCT harmless file. This never emits a FileDrop proof.
    $preflight=Join-Path $env:MINTERNET_TEST_ROOT 'association-preflight.mntrverify'
    $proof=Measure-ExactFixture $preflight
    $proof['kind']='receiver-hash-preflight'
    $proof | ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $env:MINTERNET_TEST_ROOT 'drop-hash-preflight.json') -Encoding UTF8
    return
}

Add-Type @'
using System.Runtime.InteropServices;
public static class DropDPI {
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
'@
[void][DropDPI]::SetProcessDPIAware()
Add-Type -AssemblyName System.Windows.Forms,System.Drawing
if (![Windows.Forms.SystemInformation]::UserInteractive) { throw 'No interactive Windows desktop' }
$area=[Windows.Forms.Screen]::PrimaryScreen.WorkingArea
if ($area.Width -lt 1000 -or $area.Height -lt 480) { throw 'Desktop too small for independent OS drop target' }
$form=New-Object Windows.Forms.Form
$form.Text='Minternet CI independent CF_HDROP target'
$form.StartPosition='Manual'
$form.Location=New-Object Drawing.Point ([int]($area.X+$area.Width*0.70),[int]($area.Y+70))
$form.Size=New-Object Drawing.Size ([int]($area.Width*0.28),[int]([Math]::Min(320,$area.Height-100)))
$form.TopMost=$true
$form.AllowDrop=$true
$form.BackColor=[Drawing.Color]::LightGreen
$form.Add_Shown({
    $point=$form.PointToScreen((New-Object Drawing.Point ([int]($form.ClientSize.Width/2),[int]($form.ClientSize.Height/2))))
    [ordered]@{x=$point.X;y=$point.Y;pid=$PID;screenWidth=$area.Width;screenHeight=$area.Height} |
      ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $env:MINTERNET_TEST_ROOT 'target-ready.json') -Encoding UTF8
})
$form.Add_DragEnter({
    param($sender,$event)
    # Explicitly reject text/URI-only drags. Require OS file-list data.
    $event.Effect=[Windows.Forms.DragDropEffects]::None
    if ($event.Data.GetDataPresent([Windows.Forms.DataFormats]::FileDrop,$false)) {
        $event.Effect=[Windows.Forms.DragDropEffects]::Copy
    }
})
$form.Add_DragOver({
    param($sender,$event)
    $event.Effect=if ($event.Data.GetDataPresent([Windows.Forms.DataFormats]::FileDrop,$false)) {[Windows.Forms.DragDropEffects]::Copy} else {[Windows.Forms.DragDropEffects]::None}
})
$form.Add_DragDrop({
    param($sender,$event)
    $proof=[ordered]@{fileDrop=$false;formats=@($event.Data.GetFormats($false));paths=@();sha256='';bytes=0}
    try{
        if (!$event.Data.GetDataPresent([Windows.Forms.DataFormats]::FileDrop,$false)) { throw 'No CF_HDROP/FileDrop format' }
        $proof.fileDrop=$true
        $paths=@($event.Data.GetData([Windows.Forms.DataFormats]::FileDrop,$false))
        $proof.paths=$paths
        if ($paths.Count -ne 1) { throw 'Expected exactly one synthetic file' }
        $measured=Measure-ExactFixture ([string]$paths[0])
        $proof.sha256=$measured.sha256
        $proof.bytes=$measured.bytes
    }catch{$proof['error']=$_.Exception.Message}
    $proof | ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $env:MINTERNET_TEST_ROOT 'dropped.json') -Encoding UTF8
})
[Windows.Forms.Application]::Run($form)
