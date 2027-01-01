# Runs the status example with and without package identity. It changes the camera switches and
# turns on Developer Mode to register an unsigned package, so it needs a disposable runner.
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'This check changes system settings and needs a GitHub-hosted runner.'
}

function Get-CameraStatus([string]$Program) {
    $output = & $Program
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with $LASTEXITCODE." }
    $output | Out-Host
    ($output -match '^Camera: ') -replace '^Camera: '
}

$env:RUSTFLAGS = '-C target-feature=+crt-static'
mise exec -- cargo build --locked --example status --target x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { throw 'The example does not build.' }
$program = 'target\x86_64-pc-windows-msvc\debug\examples\status.exe'

# The registry keeps the three camera switches of the settings on this version of Windows.
$consent = 'Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam'
$switches = "HKLM:\$consent", "HKCU:\$consent", "HKCU:\$consent\NonPackaged"
foreach ($switch in $switches) { Set-ItemProperty $switch Value Allow }
$status = Get-CameraStatus $program
if ($status -ne 'Granted') { throw "Camera status with every switch on: $status" }
foreach ($switch in $switches) {
    Set-ItemProperty $switch Value Deny
    $status = Get-CameraStatus $program
    if ($status -ne 'Denied') { throw "Camera status with $switch off: $status" }
    Set-ItemProperty $switch Value Allow
}

$layout = Join-Path $env:RUNNER_TEMP 'system-permissions-package'
New-Item -ItemType Directory $layout | Out-Null
Copy-Item $program, "$PSScriptRoot\AppxManifest.xml", "$PSScriptRoot\Logo.png" $layout
$unlock = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock'
if (-not (Test-Path $unlock)) { New-Item $unlock | Out-Null }
Set-ItemProperty $unlock AllowDevelopmentWithoutDevLicense 1 -Type DWord

Add-AppxPackage -Register "$layout\AppxManifest.xml"
try {
    $status = Get-CameraStatus "$env:LOCALAPPDATA\Microsoft\WindowsApps\system-permissions-status.exe"
    if ($status -ne 'NotDetermined') { throw "Packaged camera status: $status" }
} finally {
    Get-AppxPackage NaviApps.SystemPermissions.Test | Remove-AppxPackage
}
