# Builds Proven-Setup.exe and the update.json that tells installed copies about it. Needs Inno Setup 6.
param([string]$Programs = 'target/release', [string]$Out = 'target/installer', [string]$Version)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$Programs = (Resolve-Path $Programs).Path
$Out = (New-Item -ItemType Directory -Force $Out).FullName
if (-not $Version) {
  $Version = ((cargo metadata --no-deps --locked --format-version 1 --manifest-path "$root/Cargo.toml" | ConvertFrom-Json).packages | Where-Object name -eq 'proven-window').version
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Not a version: '$Version'" }
$Version | Set-Content "$Programs/installed-version.txt"
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" /Qp "/DVersion=$Version" "/DPrograms=$Programs" "/O$Out" "$PSScriptRoot/proven.iss"
if ($LASTEXITCODE) { throw 'The installer was not built' }
$setup = Get-Item "$Out/Proven-Setup.exe"
[ordered]@{ version = $Version; size = $setup.Length; sha256 = (Get-FileHash $setup).Hash } | ConvertTo-Json | Set-Content "$Out/update.json"
Get-Content "$Out/update.json"
