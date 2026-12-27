<#
Installs Cleanzo silently, starts it, checks that its window is really up, then uninstalls it.
For disposable CI machines only: it refuses to run anywhere else.
#>
param([Parameter(Mandatory)][string]$Setup, [Parameter(Mandatory)][string]$Screenshot)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This script installs and removes the app. Run it on CI only.' }

Start-Process $Setup -ArgumentList '/S' -Wait
$dir = Join-Path $env:LOCALAPPDATA 'Cleanzo'
$exe = Get-ChildItem $dir -Filter cleanzo.exe
Write-Host "Installed $($exe.FullName), $([math]::Round($exe.Length / 1MB, 1)) MB"

$canary = Join-Path $env:TEMP 'cleanzo-canary.tmp'
Set-Content $canary 'must survive'
(Get-Item $canary).CreationTime = (Get-Item $canary).LastWriteTime = (Get-Date).AddDays(-60)

$clock = [Diagnostics.Stopwatch]::StartNew()
$app = Start-Process $exe.FullName -PassThru
while ($clock.Elapsed.TotalSeconds -lt 30) {
    $app.Refresh()
    if ($app.HasExited) { throw "The app closed with code $($app.ExitCode)" }
    if ($app.MainWindowTitle -eq 'Cleanzo') { break }
    Start-Sleep -Milliseconds 50
}
if ($app.MainWindowTitle -ne 'Cleanzo') { throw 'The window did not open' }
Write-Host "Window after $($clock.ElapsedMilliseconds) ms"
Start-Sleep 8

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$area = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$image = New-Object Drawing.Bitmap $area.Width, $area.Height
[Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
$image.Save((Join-Path (Get-Location) $Screenshot))

$app.Refresh()
if ($app.HasExited) { throw 'The app stopped while idle' }
$data = Join-Path $env:LOCALAPPDATA 'com.flytorakib.cleanzo'
if (-not (Test-Path (Join-Path $data 'cleanzo.db'))) { throw 'The safety journal was not created' }
Write-Host "App memory: $([math]::Round($app.WorkingSet64 / 1MB)) MB"

# One instance only.
$second = Start-Process $exe.FullName -PassThru
if (-not $second.WaitForExit(10000)) { throw 'A second copy kept running' }

$app.CloseMainWindow() | Out-Null
if (-not $app.WaitForExit(10000)) { throw 'The app did not close' }
if (-not (Test-Path $canary)) { throw 'Starting the app removed a file' }

# It must open its own data again.
if (-not (Test-Path (Join-Path $data 'settings-backup.json'))) { throw 'The settings copy was not created' }
$again = Start-Process $exe.FullName -PassThru
Start-Sleep 5
$again.Refresh()
if ($again.HasExited -or $again.MainWindowTitle -ne 'Cleanzo') { throw 'The app did not start a second time' }
$again.CloseMainWindow() | Out-Null
if (-not $again.WaitForExit(10000)) { throw 'The app did not close the second time' }

Start-Process (Join-Path $dir 'uninstall.exe') -ArgumentList '/S' -Wait
$until = (Get-Date).AddSeconds(20)
while ((Test-Path $exe.FullName) -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 300 }
if (Test-Path $exe.FullName) { throw 'Uninstall left the app behind' }
if (-not (Test-Path (Join-Path $data 'cleanzo.db'))) { throw 'Uninstall removed quarantine data without asking' }
Write-Host 'Smoke test passed'
