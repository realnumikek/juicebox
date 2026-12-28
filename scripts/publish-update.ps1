<#
.SYNOPSIS
    Hands the newest installer in the release folder to your server, which passes it on to everyone's app.
.DESCRIPTION
    Raise `version` in Cargo.toml and build with release.ps1 first. The installer is signed here, with a key
    that never leaves this PC. Apps look for updates when they start and every three hours.
.PARAMETER Server
    How ssh reaches the server, for example user@host or a name from your ssh config.
.PARAMETER Folder
    The server's data folder. The default is where install-user.sh puts it.
.PARAMETER Key
    The signing key, made once with: npx tauri signer generate --ci -w FILE
#>
param(
    [Parameter(Mandatory)][string]$Server,
    [string]$Folder = 'juicebox/data',
    [string]$Key = (Join-Path $env:USERPROFILE '.juicebox-keys\update.key')
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot

function Assert-Success([string]$what) { if ($LASTEXITCODE -ne 0) { throw "$what failed" } }

$version = [regex]::Match([IO.File]::ReadAllText((Join-Path $root 'Cargo.toml')), '(?m)^version = "([0-9.]+)"').Groups[1].Value
$name = "juicebox_${version}_x64-setup.exe"
$installer = Join-Path $root "release\$name"
if (-not (Test-Path $installer)) { throw "$name isn't in the release folder. Build it with release.ps1 first." }
if (-not (Test-Path $Key)) { throw "The signing key is missing: $Key" }
if ($Folder -notmatch '^[A-Za-z0-9/._-]+$') { throw 'That folder name has characters that are not allowed.' }

$published = (ssh -o BatchMode=yes $Server "cat $Folder/update/update.json 2>/dev/null || echo '{}'") -join "`n" | ConvertFrom-Json
Assert-Success 'Reaching the server'
if ($published.version -and [version]$published.version -ge [version]$version) {
    throw "The server already has version $($published.version). Raise the version in Cargo.toml."
}

Push-Location (Join-Path $root 'app')
try {
    # An empty password, given through the environment so that nobody is asked for it.
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ''
    npx.cmd tauri signer sign -f $Key $installer | Out-Null
    Assert-Success 'Signing'
} finally { Pop-Location }

$json = Join-Path ([IO.Path]::GetTempPath()) 'juicebox-update.json'
@{ version = $version; file = $name; signature = [IO.File]::ReadAllText("$installer.sig").Trim() } | ConvertTo-Json -Compress |
    ForEach-Object { [IO.File]::WriteAllText($json, $_) }

# The installer goes first and the note about it last, so no app ever sees half an update.
ssh -o BatchMode=yes $Server "mkdir -p $Folder/update"
Assert-Success 'Preparing the folder'
scp -q -o BatchMode=yes $installer "${Server}:$Folder/update/$name"
Assert-Success 'Uploading the installer'
scp -q -o BatchMode=yes $json "${Server}:$Folder/update/update.json.new"
Assert-Success 'Uploading the note'
ssh -o BatchMode=yes $Server "cd $Folder/update && mv -f update.json.new update.json && find . -name 'juicebox_*.exe' ! -name '$name' -delete"
Assert-Success 'Publishing'
Remove-Item $json

Write-Host "Version $version is published. Apps get it within three hours, or when they start." -ForegroundColor Green
