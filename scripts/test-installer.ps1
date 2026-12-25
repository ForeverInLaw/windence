<#
.SYNOPSIS
Installs, starts and removes the setup EXE on a clean Windows runner.
.DESCRIPTION
Checks the per-user install, onboarding and that uninstalling keeps the
profile, which the Store version shares. It does not check Spotify login,
audio or an update from an older version.
#>
[CmdletBinding()]
param([Parameter(Mandatory = $true)][string]$InstallerPath)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'windows-package.ps1')
$profile = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'Cadence'
$directory = Join-Path $env:LOCALAPPDATA 'Programs\Windence'
$uninstaller = Join-Path $directory 'unins000.exe'
$silent = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
$process = $null
if ((Test-Path $profile) -or (Test-Path $directory) -or
    (Get-Process Windence, Cadence -ErrorAction SilentlyContinue)) {
    throw 'Use a clean Windows runner; an existing profile or app could invalidate this test'
}
try {
    $setup = Start-Process $InstallerPath -ArgumentList $silent -Wait -PassThru
    if ($setup.ExitCode -ne 0) { throw "Setup failed with exit code $($setup.ExitCode)" }
    foreach ($file in @('Windence.exe', 'vcruntime140.dll', 'LICENSE', 'THIRD_PARTY_NOTICES.md')) {
        if (-not (Test-Path (Join-Path $directory $file))) { throw "Setup did not install $file" }
    }
    $env:SPOTIFY_CLIENT_ID = $null
    Start-Process (Join-Path $directory 'Windence.exe')
    $process = Wait-WindenceWindow
    if (-not (Test-Path (Join-Path $profile 'cadence.sqlite3'))) {
        throw 'The installed app did not use the profile shared with the Store version'
    }
    Stop-Process -Id $process.Id -Force
    $process.WaitForExit()
    $removal = Start-Process $uninstaller -ArgumentList $silent -Wait -PassThru
    if ($removal.ExitCode -ne 0) { throw "Uninstall failed with exit code $($removal.ExitCode)" }
    if (Test-Path (Join-Path $directory 'Windence.exe')) { throw 'Uninstall left the app behind' }
    if (-not (Test-Path (Join-Path $profile 'cadence.sqlite3'))) { throw 'Uninstall removed the profile' }
    Write-Host "Installed, opened and removed $(Split-Path $InstallerPath -Leaf). The profile stayed."
} finally {
    if ($process -and -not $process.HasExited) { Stop-Process -Id $process.Id -Force }
    if (Test-Path $uninstaller) { Start-Process $uninstaller -ArgumentList $silent -Wait }
    if (Test-Path $profile) { Remove-Item $profile -Recurse -Force }
}
