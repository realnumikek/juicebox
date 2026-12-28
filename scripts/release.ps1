<#
.SYNOPSIS
    Builds everything people need into the release folder: the Windows installer for the app, and an
    archive with the Linux server.
.PARAMETER Arm
    Build the server for ARM servers (for example Hetzner CAX or Oracle Ampere) instead of x86-64.
.PARAMETER ServerOnly
    Skip the app.
.PARAMETER DemoOnly
    Build only the demo, which shows every screen of the app with made-up data.
#>
param([switch]$Arm, [switch]$ServerOnly, [switch]$DemoOnly)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$tools = Join-Path $env:USERPROFILE '.juicebox-build'
$release = Join-Path $root 'release'
$arch = if ($Arm) { 'aarch64' } else { 'x86_64' }
$target = "$arch-unknown-linux-musl"

function Invoke-Tool([string]$what, [scriptblock]$command) {
    Write-Host "== $what" -ForegroundColor Cyan
    & $command
    if ($LASTEXITCODE -ne 0) { throw "$what failed" }
}

New-Item -ItemType Directory -Force $release | Out-Null
Push-Location $root
try {
    if ($DemoOnly) {
        Push-Location (Join-Path $root 'app')
        try {
            if (-not (Test-Path node_modules)) { Invoke-Tool 'Install interface packages' { npm.cmd ci --no-fund --no-audit } }
            Invoke-Tool 'Build the demo' { npm.cmd run demo:build }
        } finally { Pop-Location }
        $metadata = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
        Copy-Item (Join-Path $metadata.target_directory 'release\juicebox-demo.exe') $release -Force
        return
    }

    # Zig works as a C compiler for Linux, so no virtual machine or Docker is needed. The result is
    # one file without dependencies that runs on any distribution.
    $python = Join-Path $tools 'zig\Scripts\python.exe'
    if (-not (Test-Path $python)) {
        Invoke-Tool 'Set up the Linux compiler' { python -m venv (Join-Path $tools 'zig') }
        Invoke-Tool 'Download zig' { & $python -m pip install --quiet --disable-pip-version-check ziglang==0.17.1 cargo-zigbuild==0.25.0 }
    }
    Invoke-Tool 'Add the Linux target' { rustup target add $target }
    $env:PATH = "$(Join-Path $tools 'zig\Scripts');$env:PATH"
    $env:CARGO_ZIGBUILD_ZIG_PATH = Join-Path $tools 'zig\Lib\site-packages\ziglang\zig.exe'
    $linux = Join-Path $tools 'target-linux'
    Invoke-Tool "Build the server for $target" {
        cargo zigbuild --release --locked -p juicebox-server --target $target --target-dir $linux
    }

    $stage = Join-Path $linux 'stage\juicebox-server'
    New-Item -ItemType Directory -Force $stage | Out-Null
    Copy-Item (Join-Path $linux "$target\release\juicebox-server") $stage -Force
    # Shell scripts must keep Unix line endings, whatever git did to them on Windows.
    foreach ($file in 'install.sh', 'install-user.sh', 'juicebox.service') {
        $text = [IO.File]::ReadAllText((Join-Path $root "deploy\$file")).Replace("`r`n", "`n")
        [IO.File]::WriteAllText((Join-Path $stage $file), $text)
    }
    $archive = Join-Path $release "juicebox-server-linux-$arch.tar.gz"
    Invoke-Tool 'Pack the server' { & "$env:SystemRoot\System32\tar.exe" -czf $archive -C (Split-Path $stage) juicebox-server }

    if (-not $ServerOnly) {
        Push-Location (Join-Path $root 'app')
        try {
            if (-not (Test-Path node_modules)) { Invoke-Tool 'Install interface packages' { npm.cmd ci --no-fund --no-audit } }
            Invoke-Tool 'Build the app' { npx.cmd tauri build }
        } finally { Pop-Location }
        $metadata = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
        Get-ChildItem (Join-Path $metadata.target_directory 'release\bundle\nsis\*-setup.exe') |
            Sort-Object LastWriteTime | Select-Object -Last 1 | Copy-Item -Destination $release -Force
    }
} finally { Pop-Location }

Write-Host "`nDone:" -ForegroundColor Green
Get-ChildItem $release | ForEach-Object { '{0,8:N1} MB  {1}' -f ($_.Length / 1MB), $_.FullName }
