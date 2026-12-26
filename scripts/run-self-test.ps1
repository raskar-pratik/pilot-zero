#Requires -Version 5.1
<#
.SYNOPSIS
  Automated verification gate runner for Pilot Zero.
  Auto-discovers MSVC vcvars64.bat, configures D:\ Rust/Cargo paths,
  and runs typecheck, UI tests, Vite build, Clippy, Rust tests,
  release capture benchmark, and Tauri --self-test.
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$SkipFrontend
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
        'C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat'
    )
    foreach ($c in $candidates) {
        if (Test-Path $c) { return $c }
    }
    return $null
}

$VcVars = Find-VcVars64
if (-not $VcVars) {
    throw 'Could not locate MSVC vcvars64.bat.'
}

$MsvcLib = 'D:\BuildTools\VC\Tools\MSVC\14.44.35207\lib\x64'
$MsvcInc = 'D:\BuildTools\VC\Tools\MSVC\14.44.35207\include'
$SdkUmLib = 'C:\Program Files (x86)\Windows Kits\10\Lib\10.0.26100.0\um\x64'
$SdkUcrtLib = 'C:\Program Files (x86)\Windows Kits\10\Lib\10.0.26100.0\ucrt\x64'
$SdkUmInc = 'C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\um'
$SdkShInc = 'C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\shared'
$SdkUcrtInc = 'C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\ucrt'

function Invoke-WithMsvc([string]$Command) {
    $extraLib = (@($MsvcLib, $SdkUmLib, $SdkUcrtLib) | Where-Object { Test-Path $_ }) -join ';'
    $extraInc = (@($MsvcInc, $SdkUmInc, $SdkShInc, $SdkUcrtInc) | Where-Object { Test-Path $_ }) -join ';'
    $cmdLine = "call `"$VcVars`" >nul && set `"LIB=%LIB%;$extraLib`" && set `"INCLUDE=%INCLUDE%;$extraInc`" && cd /d `"$RepoRoot`" && $Command"
    cmd.exe /c $cmdLine
    if ($LASTEXITCODE -ne 0) {
        throw "Command failed with exit code ${LASTEXITCODE}: $Command"
    }
}

Set-Location $RepoRoot

if (-not $SkipFrontend) {
    Write-Host '=== GATE 1: Frontend typecheck + Vitest + Vite build ===' -ForegroundColor Cyan
    npm run typecheck
    if ($LASTEXITCODE -ne 0) { throw 'typecheck failed' }
    npm run test:ui
    if ($LASTEXITCODE -ne 0) { throw 'test:ui failed' }
    npm run build
    if ($LASTEXITCODE -ne 0) { throw 'vite build failed' }
}

Write-Host '=== GATE 2: Clippy (-D warnings) ===' -ForegroundColor Cyan
Invoke-WithMsvc 'cargo clippy --workspace --all-targets -- -D warnings'

Write-Host '=== GATE 3: Workspace tests ===' -ForegroundColor Cyan
Invoke-WithMsvc 'cargo test --workspace -- --nocapture'

Write-Host '=== GATE 4: Release capture benchmark ===' -ForegroundColor Cyan
Invoke-WithMsvc 'cargo test -p pilotzero-tests --test capture_bench --release -- --nocapture'

if (-not $SkipBuild) {
    Write-Host '=== GATE 5: Release binary & --self-test ===' -ForegroundColor Cyan
    $TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $RepoRoot 'target' }
    $ReleaseExe = Join-Path $TargetDir 'release\pilotzero.exe'
    if (Test-Path $ReleaseExe) {
        & $ReleaseExe --self-test
        if ($LASTEXITCODE -ne 0) { throw '--self-test failed' }
    } else {
        Write-Host "Release exe not built yet; run `npm run tauri:build`." -ForegroundColor Yellow
    }
}

Write-Host 'ALL GATES PASSED' -ForegroundColor Green
