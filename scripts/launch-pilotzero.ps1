#Requires -Version 5.1
<#
.SYNOPSIS
  Zero-touch launcher for Pilot Zero on Windows.
  Auto-discovers MSVC vcvars64.bat, configures Rust/Cargo on D:\,
  and runs either the prebuilt release executable or `npm run tauri:dev`.
#>
[CmdletBinding()]
param(
    [switch]$Dev,
    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = Split-Path -Parent $ScriptDir

if (Test-Path 'D:\.rustup') { $env:RUSTUP_HOME = 'D:\.rustup' }
if (Test-Path 'D:\.cargo')  { $env:CARGO_HOME = 'D:\.cargo' }
if (Test-Path 'D:\opendive-target') { $env:CARGO_TARGET_DIR = 'D:\opendive-target' }
$env:CARGO_HTTP_MULTIPLEXING = 'false'
$env:CARGO_REGISTRIES_CRATES_IO_PROTOCOL = 'sparse'

$ExtraPaths = @()
if ($env:CARGO_HOME -and (Test-Path "$env:CARGO_HOME\bin")) {
    $ExtraPaths += "$env:CARGO_HOME\bin"
}
$WinSdkBin = 'C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64'
if (Test-Path $WinSdkBin) {
    $ExtraPaths += $WinSdkBin
}
if ($ExtraPaths.Count -gt 0) {
    $env:Path = ($ExtraPaths -join ';') + ';' + $env:Path
}

function Find-VcVars64 {
    $candidates = @(
        'D:\BuildTools\VC\Auxiliary\Build\vcvars64.bat',
        'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat',
        'C:\Program Files\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat',
        'C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat',
        'C:\Program Files\Microsoft Visual Studio\2022\Professional\VC\Auxiliary\Build\vcvars64.bat',
        'C:\Program Files\Microsoft Visual Studio\2022\Enterprise\VC\Auxiliary\Build\vcvars64.bat'
    )
    foreach ($c in $candidates) {
        if (Test-Path $c) { return $c }
    }
    $vswhere = 'C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe'
    if (Test-Path $vswhere) {
        $installPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath 2>$null
        if ($installPath) {
            $p = Join-Path $installPath 'VC\Auxiliary\Build\vcvars64.bat'
            if (Test-Path $p) { return $p }
        }
    }
    return $null
}

$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $RepoRoot 'target' }
$ReleaseExe = Join-Path $TargetDir 'release\pilotzero.exe'

if ($SelfTest) {
    if (-not (Test-Path $ReleaseExe)) {
        throw "Release binary not found at $ReleaseExe. Run scripts\run-self-test.ps1 to build and test."
    }
    & $ReleaseExe --self-test
    exit $LASTEXITCODE
}

if (-not $Dev -and (Test-Path $ReleaseExe)) {
    Start-Process -FilePath $ReleaseExe -WorkingDirectory $RepoRoot
    exit 0
}

$VcVars = Find-VcVars64
if (-not $VcVars) {
    throw 'Could not locate MSVC vcvars64.bat. Ensure VS Build Tools C++ workload is installed.'
}

Write-Host "Using MSVC environment: $VcVars" -ForegroundColor Cyan
$cmd = "call `"$VcVars`" >nul && cd /d `"$RepoRoot`" && npm run tauri:dev"
cmd.exe /c $cmd
exit $LASTEXITCODE
