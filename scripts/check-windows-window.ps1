param(
    [Parameter(Mandatory=$true)][string]$Exe,
    [string]$Pdf = '',
    [ValidateSet('auto','glow-first','dx12','glow')][string]$Renderer = 'auto'
)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$previousRenderer = $env:PDFSEE_RENDERER
$previousNoDialog = $env:PDFSEE_STARTUP_NO_DIALOG
$env:PDFSEE_RENDERER = $Renderer
$env:PDFSEE_STARTUP_NO_DIALOG = '1'
$probe = @'
using System;
using System.Runtime.InteropServices;
public static class PDFSeeWindowProbe {
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, int attr, out int value, int size);
}
'@
if (-not ('PDFSeeWindowProbe' -as [type])) { Add-Type $probe }
$work = Join-Path ([IO.Path]::GetTempPath()) ('pdfsee-window-' + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $work | Out-Null
$stdout = Join-Path $work 'stdout.log'
$stderr = Join-Path $work 'stderr.log'
$log = Join-Path $env:LOCALAPPDATA 'PDFSee/startup.log'
$previousLines = if (Test-Path -LiteralPath $log) { @(Get-Content -LiteralPath $log).Count } else { 0 }
$app = $null
try {
    $parameters = @{
        FilePath = $Exe
        WorkingDirectory = Split-Path $Exe
        PassThru = $true
        RedirectStandardOutput = $stdout
        RedirectStandardError = $stderr
    }
    if ($Pdf) { $parameters.ArgumentList = '"'+(Resolve-Path -LiteralPath $Pdf).Path+'"' }
    $app = Start-Process @parameters
    $visible = $false
    for ($i = 0; $i -lt 60; $i++) {
        Start-Sleep -Seconds 1
        $app.Refresh()
        if ($app.HasExited) { throw "PDFSee exited during GUI startup: $($app.ExitCode)" }
        $hwnd = $app.MainWindowHandle
        if ($hwnd -ne [IntPtr]::Zero) {
            $cloaked = 0
            $hr = [PDFSeeWindowProbe]::DwmGetWindowAttribute($hwnd, 14, [ref]$cloaked, 4)
            if ($hr -eq 0 -and $cloaked -eq 0 -and [PDFSeeWindowProbe]::IsWindowVisible($hwnd) -and $app.Responding) {
                if (-not $Pdf -or $app.MainWindowTitle -like "*$([IO.Path]::GetFileName($Pdf))*") {
                    Write-Host "PASS: visible responsive window ($Renderer): $($app.MainWindowTitle)"
                    $visible = $true
                    break
                }
            }
        }
    }
    if (-not $visible) { throw "PDFSee did not produce the expected visible responsive window ($Renderer)" }
    # Check the first successful frame survives startup; don't count a fleeting window.
    Start-Sleep -Seconds 2
    $app.Refresh()
    if ($app.HasExited -or -not $app.Responding) { throw 'PDFSee exited or stopped responding after showing the window' }
    if (-not $app.CloseMainWindow() -or -not $app.WaitForExit(15000)) { throw 'PDFSee did not close normally' }
    if ($app.ExitCode -ne 0) { throw "PDFSee exited with $($app.ExitCode)" }
    if (-not (Test-Path -LiteralPath $log)) { throw 'Missing startup diagnostic log' }
    # Ignore old launches even when Windows recycles a PID.
    $entries = Get-Content -LiteralPath $log | Select-Object -Skip $previousLines | Where-Object { $_.Contains("[PID $($app.Id)]") }
    if (-not ($entries -match 'Graphics adapter:')) { throw 'No initialized graphics adapter recorded' }
    if ($Renderer -eq 'dx12' -and -not ($entries -match 'Graphics adapter: .*Dx12')) { throw 'Expected D3D12 adapter' }
    $probed = $entries -match 'OpenGL hardware probe:'
    if ($Renderer -eq 'glow-first' -and -not $probed) { throw 'OpenGL probe did not run' }
    if ($Renderer -eq 'auto') {
        if (-not ($entries -match 'Starting PDFSee .* with HardwareDx12')) { throw 'Expected hardware DX12 first' }
        if (($entries -match 'Graphics adapter: .*Dx12, Cpu') -and -not $probed) { throw 'Skipped OpenGL before software DX12' }
        if (($entries -match 'Graphics adapter: .*Dx12, (DiscreteGpu|IntegratedGpu)') -and $probed) { throw 'Unexpected OpenGL probe on hardware DX12' }
    }
    if ($Renderer -ne 'glow' -and ($entries -match 'Graphics adapter: OpenGL') -and
        -not ($entries -match 'OpenGL hardware probe: Ok\(true\)')) { throw 'OpenGL started without a successful probe' }
    $entries | Write-Host
} finally {
    if ($null -ne $app) {
        $app.Refresh()
        if (-not $app.HasExited) { Stop-Process -Id $app.Id -Force }
    }
    foreach ($file in @($stdout,$stderr)) {
        if (Test-Path -LiteralPath $file) { Get-Content -LiteralPath $file | Write-Host }
    }
    if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log -Tail 20 | Write-Host }
    $env:PDFSEE_RENDERER = $previousRenderer
    $env:PDFSEE_STARTUP_NO_DIALOG = $previousNoDialog
    Remove-Item -LiteralPath $work -Recurse -Force
}
