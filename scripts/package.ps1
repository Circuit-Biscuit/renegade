<#
.SYNOPSIS
  Packages Renegade for Windows: the install layout, the portable zip and, with Inno Setup 6,
  the per-user installer (docs/specs/updater.md).

.DESCRIPTION
  Builds the sandboxed form (scripts\build-sandboxed.ps1) and the launcher, then writes to
  target\package\:
    Renegade\                              the install layout: renegade.exe (the launcher),
                                           current.json, versions\<version>\ (the release tool's
                                           --build)
    renegade-<version>-windows-x64-portable.zip    the layout with a `portable` marker: the
                                           profile goes beside it, in profile\
    renegade-<version>-windows-x64-setup.exe       if Inno Setup's ISCC is found: Renegade's
                                           installer window with the Inno setup inside (D170)

  -Sign signs the launcher and the installer with scripts\sign.ps1 (-Pfx and -Signer are passed
  to it). Not renegade.exe and renegade.dll: CEF's bootstrap refuses to load a DLL whose
  signature Windows does not trust, and the self-signed certificate is not trusted (D130).

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -Release -Sign
#>
param([switch]$Release, [switch]$Sign, [string]$Pfx, [string]$Signer)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$profileName = if ($Release) { 'release' } else { 'debug' }

& (Join-Path $PSScriptRoot 'build-sandboxed.ps1') -Release:$Release
$cargoArgs = @('build', '-p', 'renegade-launcher')
if ($Release) { $cargoArgs += '--release' }
Push-Location $root
try {
  $ErrorActionPreference = 'Continue'
  & cargo @cargoArgs
  $ErrorActionPreference = 'Stop'
  if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
} finally { Pop-Location }

$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$built = Join-Path $root "target\sandboxed\$profileName"
$package = Join-Path $root 'target\package'
$layout = Join-Path $package 'Renegade'
$versionDir = Join-Path $layout "versions\$version"
if (Test-Path $package) { Remove-Item -Recurse -Force $package }
New-Item -ItemType Directory -Force $versionDir | Out-Null

Copy-Item (Join-Path $root "target\$profileName\renegade-launcher.exe") (Join-Path $layout 'renegade.exe')
# The program and CEF's runtime files; not the build's by-products (.pdb, .lib, .d, folders) or
# CEF's other bootstrap executables.
Get-ChildItem $built -File |
  Where-Object { $_.Extension -in '.dll', '.exe', '.pak', '.dat', '.bin', '.json', '.html' } |
  Where-Object { $_.Name -notlike 'bootstrap*' -and $_.Name -ne 'archive.json' } |
  Copy-Item -Destination $versionDir
Copy-Item (Join-Path $built 'locales') $versionDir -Recurse
# The third-party notices (D179): ours, and the Rust crates' licences, beside renegade.exe, where
# renegade://licences shows them with Chromium's CREDITS.html (copied above, as an .html file).
Copy-Item (Join-Path $root 'THIRD-PARTY-NOTICES.md'), (Join-Path $root 'LICENSE') $versionDir
& python (Join-Path $PSScriptRoot 'notices.py') (Join-Path $versionDir 'third-party-rust.txt')
if ($LASTEXITCODE -ne 0) { throw "scripts
otices.py failed ($LASTEXITCODE)" }
if (-not (Test-Path (Join-Path $versionDir 'CREDITS.html'))) { throw "CEF's CREDITS.html is missing from $built" }
# Without a byte order mark: the launcher reads it as JSON.
[IO.File]::WriteAllText((Join-Path $layout 'current.json'), "{`"version`":`"$version`"}", (New-Object Text.UTF8Encoding $false))

$signing = @{}
if ($Pfx) { $signing.Pfx = $Pfx }
if ($Signer) { $signing.Signer = $Signer }
function Invoke-Signing([string[]]$Files) {
  if ($Sign) { & (Join-Path $PSScriptRoot 'sign.ps1') -Path $Files @signing }
}
# The launcher. CEF's bootstrap and renegade.dll stay unsigned until the certificate is one
# Windows trusts (D130).
Invoke-Signing @((Join-Path $layout 'renegade.exe'))

$portable = Join-Path $package 'portable\Renegade'
New-Item -ItemType Directory -Force (Split-Path $portable) | Out-Null
Copy-Item $layout $portable -Recurse
New-Item -ItemType File (Join-Path $portable 'portable') | Out-Null
$zip = Join-Path $package "renegade-$version-windows-x64-portable.zip"
Compress-Archive -Path $portable -DestinationPath $zip
Remove-Item -Recurse -Force (Split-Path $portable)
Write-Host "Portable: $zip"

$iscc = @((Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source,
  (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
  (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')) |
  Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) {
  Write-Warning 'Inno Setup 6 (ISCC.exe) not found: no installer.'
  return
}
$inno = Join-Path $package "renegade-$version-inno.exe"
& $iscc /Q "/DVersion=$version" "/DSource=$layout" "/DOutput=$package" "/Frenegade-$version-inno" (Join-Path $root 'packaging\windows\renegade.iss')
if ($LASTEXITCODE -ne 0) { throw "ISCC failed ($LASTEXITCODE)" }
# ponytail: the uninstaller inside stays unsigned; Inno's SignTool directive signs it, when an
# unsigned uninstaller turns out to matter.
Invoke-Signing @($inno)

# The installer (D170): Renegade's own window, crates\renegade-installer, with the Inno setup
# appended and a trailer saying where it is: "RNGDINST", the setup's length and the installed
# version's size, little-endian u64s (its payload.rs). Signed after, as one file.
$cargoArgs = @('build', '-p', 'renegade-installer')
if ($Release) { $cargoArgs += '--release' }
Push-Location $root
try {
  $ErrorActionPreference = 'Continue'
  & cargo @cargoArgs
  $ErrorActionPreference = 'Stop'
  if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
} finally { Pop-Location }
$setup = Join-Path $package "renegade-$version-windows-x64-setup.exe"
$installed = (Get-ChildItem $versionDir -Recurse -File | Measure-Object Length -Sum).Sum
$innoLength = (Get-Item $inno).Length
Copy-Item (Join-Path $root "target\$profileName\renegade-installer.exe") $setup
$out = [IO.File]::Open($setup, 'Append')
try {
  $in = [IO.File]::OpenRead($inno)
  try { $in.CopyTo($out) } finally { $in.Dispose() }
  $out.Write([Text.Encoding]::ASCII.GetBytes('RNGDINST'), 0, 8)
  $out.Write([BitConverter]::GetBytes([uint64]$innoLength), 0, 8)
  $out.Write([BitConverter]::GetBytes([uint64]$installed), 0, 8)
} finally { $out.Dispose() }
Remove-Item $inno
Invoke-Signing @($setup)
Write-Host "Installer: $setup"
