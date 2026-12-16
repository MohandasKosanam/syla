<#
.SYNOPSIS
    SYLA (v1.0.0) Installer for Windows (PowerShell).
.DESCRIPTION
    Builds from local source when inside a SYLA repository checkout or with -FromSource,
    otherwise downloads the prebuilt release archive + verifies SHA-256 checksum.
#>
param(
    [switch]$FromSource,
    [string]$Version = "v1.0.0",
    [string]$Repo = "MohandasKosanam/syla",
    [string]$InstallDir = "$env:LOCALAPPDATA\syla\bin",
    [string]$ArchivePath = ""
)

$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

$isLocalRepo = (Test-Path "Cargo.toml") -and ((Get-Content "Cargo.toml" -Raw) -match "syla_cli")
if ($FromSource -or $isLocalRepo) {
    Write-Host "Building SYLA from local source..."
    cargo build --release --bin syla
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Copy-Item "target\release\syla.exe" (Join-Path $InstallDir "syla.exe") -Force
} else {
    $archive = "syla-$Version-x86_64-pc-windows-msvc.zip"
    $baseUrl = "https://github.com/$Repo/releases/download/$Version/$archive"
    $tmp = Join-Path $env:TEMP ("syla_install_" + $PID)
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    try {
        if ($ArchivePath) {
            # Local archive mode: verify the sidecar checksum and install
            # without a network download (used for release qualification).
            $localZip = (Resolve-Path $ArchivePath).Path
            $localSha = "$localZip.sha256"
            if (-not (Test-Path $localSha)) {
                throw "SHA-256 sidecar not found: $localSha"
            }
            $archive = Split-Path $localZip -Leaf
            $expected = ((Get-Content $localSha -Raw).Trim() -split "\s+")[0].ToLower()
            $actual = (Get-FileHash $localZip -Algorithm SHA256).Hash.ToLower()
            if ($actual -ne $expected) {
                throw "SHA-256 checksum mismatch for $archive (expected $expected, got $actual)"
            }
            Expand-Archive -Path $localZip -DestinationPath $tmp -Force
        } else {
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
        }
        Copy-Item (Join-Path $tmp "syla.exe") (Join-Path $InstallDir "syla.exe") -Force
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}

$installedExe = Join-Path $InstallDir "syla.exe"
Write-Host "Installed SYLA to $installedExe"
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (-not $userPath -or ($userPath -split ";" | Where-Object { $_ -ieq $InstallDir }).Count -eq 0) {
    Write-Host "Note: Add `$InstallDir` to your PATH to invoke `syla` globally."
}
& $installedExe --version
