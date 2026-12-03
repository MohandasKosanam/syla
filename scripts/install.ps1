<#
.SYNOPSIS
    Syle (v1.0.0) Installer for Windows (PowerShell).
.DESCRIPTION
    Builds from local source when inside a Syle repository checkout or with -FromSource,
    otherwise downloads the prebuilt release archive + verifies SHA-256 checksum.
#>
param(
    [switch]$FromSource,
    [string]$Version = "v1.0.0",
    [string]$Repo = "MohandasKosanam/syle-a",
    [string]$InstallDir = "$env:LOCALAPPDATA\syle\bin"
)

$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

$isLocalRepo = (Test-Path "Cargo.toml") -and ((Get-Content "Cargo.toml" -Raw) -match "syle_cli")
if ($FromSource -or $isLocalRepo) {
    Write-Host "Building Syle from local source..."
    cargo build --release --bin syle
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Copy-Item "target\release\syle.exe" (Join-Path $InstallDir "syle.exe") -Force
} else {
    $archive = "syle-$Version-x86_64-pc-windows-msvc.zip"
    $baseUrl = "https://github.com/$Repo/releases/download/$Version/$archive"
    $tmp = Join-Path $env:TEMP ("syle_install_" + $PID)
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    try {
        $zipPath = Join-Path $tmp $archive
        $shaPath = Join-Path $tmp "$archive.sha256"
        Write-Host "Downloading $baseUrl..."
        Invoke-WebRequest -Uri $baseUrl -OutFile $zipPath -UseBasicParsing
        Invoke-WebRequest -Uri "$baseUrl.sha256" -OutFile $shaPath -UseBasicParsing
        $expected = ((Get-Content $shaPath -Raw).Trim() -split "\s+")[0].ToLower()
        $actual = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower()
        if ($actual -ne $expected) {
            throw "SHA-256 checksum mismatch for $archive (expected $expected, got $actual)"
        }
        Expand-Archive -Path $zipPath -DestinationPath $tmp -Force
        Copy-Item (Join-Path $tmp "syle.exe") (Join-Path $InstallDir "syle.exe") -Force
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}

$installedExe = Join-Path $InstallDir "syle.exe"
Write-Host "Installed Syle to $installedExe"
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (-not $userPath -or ($userPath -split ";" | Where-Object { $_ -ieq $InstallDir }).Count -eq 0) {
    Write-Host "Note: Add `$InstallDir` to your PATH to invoke `syle` globally."
}
& $installedExe --version
