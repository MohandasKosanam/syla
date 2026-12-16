<#
.SYNOPSIS
    SYLA Installer for Windows (PowerShell).
.DESCRIPTION
    Installs the canonical SYLA compiler (syla.exe) from a verified SYLA
    release archive, or builds it from a SYLA source checkout with -FromSource.
    Every downloaded or extracted executable must identify itself as SYLA
    before it is installed. This installer never downloads or installs the
    historical Syle compiler and never modifies a separate SYLE installation.
#>
param(
    [switch]$FromSource,
    [string]$Version = "v1.0.0-rc.2",
    [string]$Repo = "MohandasKosanam/syla",
    [string]$InstallDir = "$env:LOCALAPPDATA\syla\bin",
    [string]$ArchivePath = "",
    [switch]$NoPathUpdate
)

$ErrorActionPreference = "Stop"
$Product = "SYLA"
$ExeName = "syla.exe"
$LegacyVersion = "v1.0.0"

function Assert-SylaBinary([string]$BinaryPath) {
    if (-not (Test-Path $BinaryPath -PathType Leaf)) {
        throw "Expected SYLA executable not found: $BinaryPath"
    }
    $output = & $BinaryPath --version 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0) {
        throw "The executable failed --version (exit $LASTEXITCODE); refusing to install it."
    }
    $line = ($output -split "`r?`n")[0].Trim()
    if ($line -notmatch '^SYLA\s' -or $line -match '(?i)syle') {
        throw "The executable does not identify as SYLA (`$line`); refusing to install it."
    }
    return $line
}

function Add-InstallDirToUserPath([string]$Dir) {
    $trimmed = $Dir.TrimEnd('\')
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $parts = @()
    if ($userPath) { $parts = @($userPath -split ';' | Where-Object { $_ -ne "" }) }
    $present = @($parts | Where-Object { $_.TrimEnd('\') -ieq $trimmed }).Count -gt 0
    if (-not $present) {
        $newPath = if ($parts.Count -gt 0) { (($parts + $Dir) -join ';') } else { $Dir }
        [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
        Write-Host "Added $Dir to the user PATH. Open a new terminal to use syla."
    }
    $sessionParts = @($env:Path -split ';' | Where-Object { $_ -ne "" })
    if (-not (@($sessionParts | Where-Object { $_.TrimEnd('\') -ieq $trimmed }).Count -gt 0)) {
        $env:Path = "$env:Path;$Dir"
    }
}

$sourceBinary = $null
$downloadUrl = $null

$isLocalRepo = (Test-Path "Cargo.toml") -and ((Get-Content "Cargo.toml" -Raw) -match "syla_cli")
if ($FromSource -or ($isLocalRepo -and -not $ArchivePath)) {
    Write-Host "Building SYLA from local source..."
    cargo build --release --locked --bin syla
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $sourceBinary = Join-Path (Get-Location) "target\release\syla.exe"
    $versionLine = Assert-SylaBinary $sourceBinary
    Write-Host "Verified local build: $versionLine"
} else {
    $tmp = Join-Path $env:TEMP ("syla_install_" + $PID)
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    try {
        if ($ArchivePath) {
            # Local archive mode: verify the sidecar checksum and install
            # without a network download (used for release qualification).
            $localZip = (Resolve-Path $ArchivePath).Path
            $leaf = Split-Path $localZip -Leaf
            if ($leaf -notmatch '^syla-' -or $leaf -match '(?i)syle') {
                throw "Refusing archive '$leaf': only canonical 'syla-*' archives can be installed."
            }
            $localSha = "$localZip.sha256"
            if (-not (Test-Path $localSha)) {
                throw "SHA-256 sidecar not found: $localSha"
            }
            $expected = ((Get-Content $localSha -Raw).Trim() -split "\s+")[0].ToLower()
            $actual = (Get-FileHash $localZip -Algorithm SHA256).Hash.ToLower()
            if ($actual -ne $expected) {
                throw "SHA-256 checksum mismatch for $leaf (expected $expected, got $actual)"
            }
            Expand-Archive -Path $localZip -DestinationPath $tmp -Force
        } else {
            if ($Version -eq "1.0.0") { $Version = $LegacyVersion }
            if ($Version -eq $LegacyVersion) {
                throw "Version $LegacyVersion is the historical Syle release and contains no SYLA archives. Use a SYLA release candidate such as v1.0.0-rc.2 (or build from source)."
            }
            $archive = "syla-$Version-x86_64-pc-windows-msvc.zip"
            if ($archive -notmatch '^syla-' -or $archive -match '(?i)syle') {
                throw "Refusing legacy archive name '$archive'."
            }
            $baseUrl = "https://github.com/$Repo/releases/download/$Version/$archive"
            $downloadUrl = $baseUrl
            $zipPath = Join-Path $tmp $archive
            $shaPath = Join-Path $tmp "$archive.sha256"
            Write-Host "Downloading $baseUrl..."
            try {
                Invoke-WebRequest -Uri $baseUrl -OutFile $zipPath -UseBasicParsing
                Invoke-WebRequest -Uri "$baseUrl.sha256" -OutFile $shaPath -UseBasicParsing
            } catch {
                throw "No published SYLA release archive was found at $baseUrl. No legacy binary was installed. Build from source instead: git clone https://github.com/$Repo.git; cd syla; git checkout syle-autonomous-correction; cargo build --release --locked --bin syla -- Or pass -ArchivePath <local syla-*.zip>."
            }
            $expected = ((Get-Content $shaPath -Raw).Trim() -split "\s+")[0].ToLower()
            $actual = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower()
            if ($actual -ne $expected) {
                throw "SHA-256 checksum mismatch for $archive (expected $expected, got $actual)"
            }
            Expand-Archive -Path $zipPath -DestinationPath $tmp -Force
        }
        $extracted = Join-Path $tmp $ExeName
        $versionLine = Assert-SylaBinary $extracted
        Write-Host "Verified archive binary: $versionLine"
        if (-not (Test-Path $InstallDir)) { New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null }
        Copy-Item $extracted (Join-Path $InstallDir $ExeName) -Force
    } catch {
        Write-Error $_.Exception.Message
        exit 1
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}

if ($sourceBinary) {
    if (-not (Test-Path $InstallDir)) { New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null }
    Copy-Item $sourceBinary (Join-Path $InstallDir $ExeName) -Force
}

$installedExe = Join-Path $InstallDir $ExeName
$finalVersion = Assert-SylaBinary $installedExe
if (-not $NoPathUpdate) { Add-InstallDirToUserPath $InstallDir }
Write-Host "Installed SYLA to $installedExe"
& $installedExe --version
