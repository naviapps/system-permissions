param(
    [Parameter(Mandatory = $true)][string] $Work,
    [Parameter(Mandatory = $true)][string] $Fixture
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted') {
    throw 'The MSIX fixture requires a disposable GitHub-hosted Windows runner.'
}

$suffix = [Guid]::NewGuid().ToString('N').Substring(0, 12)
$layout = Join-Path $Work 'layout'
$package = Join-Path $Work 'permissions.msix'
$certificatePath = Join-Path $Work 'fixture.cer'
$sdkVersion = $env:WINDOWSSDKVERSION.TrimEnd([char[]] '\/')
$sdkBin = Join-Path $env:WINDOWSSDKDIR "bin\$sdkVersion\$env:VSCMD_ARG_HOST_ARCH"
$makeAppx = Join-Path $sdkBin 'makeappx.exe'
$signTool = Join-Path $sdkBin 'signtool.exe'

$metadata = @(& $Fixture '--stage-msix' $layout $suffix)
if ($LASTEXITCODE -ne 0 -or $metadata.Count -ne 3) {
    throw 'Could not prepare the MSIX fixture layout.'
}
$identity, $publisher, $alias = $metadata

& $makeAppx pack /d $layout /p $package
if ($LASTEXITCODE -ne 0) { throw "MSIX creation failed ($LASTEXITCODE)." }

$certificate = New-SelfSignedCertificate -Type CodeSigningCert -Subject $publisher `
    -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddDays(1)
$thumbprint = $certificate.Thumbprint
$trusted = "Cert:\LocalMachine\TrustedPeople\$thumbprint"
try {
    Export-Certificate -Cert $certificate -FilePath $certificatePath | Out-Null
    Import-Certificate -FilePath $certificatePath -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
    & $signTool sign /fd SHA256 /sha1 $thumbprint $package
    if ($LASTEXITCODE -ne 0) { throw "MSIX signing failed ($LASTEXITCODE)." }
    Add-AppxPackage -Path $package
    $installed = @(Get-AppxPackage -Name $identity)
    if ($installed.Count -ne 1 -or $installed[0].Architecture -ne 'X64') {
        throw 'The expected x64 MSIX registration was not found.'
    }
    $executable = Join-Path $env:LOCALAPPDATA "Microsoft\WindowsApps\$alias"
    & $executable $installed[0].PackageFullName
    if ($LASTEXITCODE -ne 0) { throw "MSIX desktop acceptance failed ($LASTEXITCODE)." }
}
finally {
    try {
        Get-AppxPackage -Name $identity | ForEach-Object {
            Remove-AppxPackage -Package $_.PackageFullName
        }
        if (Get-AppxPackage -Name $identity) { throw 'MSIX fixture remains installed.' }
    }
    finally {
        try {
            if (Test-Path -LiteralPath $trusted) { Remove-Item -LiteralPath $trusted }
        }
        finally { Remove-Item -LiteralPath "Cert:\CurrentUser\My\$thumbprint" -DeleteKey }
    }
}
