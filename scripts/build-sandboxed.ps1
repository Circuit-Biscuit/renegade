<#
.SYNOPSIS
  Builds Renegade's sandboxed form (D21): renegade.dll with CEF's sandbox, and CEF's bootstrap
  executable beside it as renegade.exe, with CEF's runtime files.

.DESCRIPTION
  On Windows CEF's sandbox needs the program as a DLL that CEF's own bootstrap executable loads
  in every process (spike S1). crates/renegade-sandboxed builds that DLL in a workspace of its
  own, so the sandbox feature never reaches the plain build that `cargo run` uses.

  Needs what `cargo build` needs: the MSVC tools, CMake and Ninja; CEF is downloaded once into
  .cef (or CEF_PATH).

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\build-sandboxed.ps1
  target\sandboxed\debug\renegade.exe --profile=profile\sandboxed
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\build-sandboxed.ps1 -Release
#>
param([switch]$Release)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$targetDir = Join-Path $root 'target\sandboxed'
$profileName = if ($Release) { 'release' } else { 'debug' }
$cargoArgs = @('build', '--manifest-path', (Join-Path $root 'crates\renegade-sandboxed\Cargo.toml'), '--target-dir', $targetDir)
if ($Release) { $cargoArgs += '--release' }
Push-Location $root
try {
  # Cargo reports progress on stderr, which Windows PowerShell would take for a failure.
  $ErrorActionPreference = 'Continue'
  & cargo @cargoArgs
  $ErrorActionPreference = 'Stop'
  if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
} finally { Pop-Location }

$out = Join-Path $targetDir $profileName
if (-not (Test-Path (Join-Path $out 'renegade.dll'))) { throw "no renegade.dll in $out" }
# CEF's GUI bootstrap, from the CEF download the build used.
$cef = if ($env:CEF_PATH) { $env:CEF_PATH } else { Join-Path $root '.cef' }
$bootstrap = Get-ChildItem -Path $cef -Recurse -Filter 'bootstrap.exe' -File | Select-Object -First 1
if (-not $bootstrap) { throw "no bootstrap.exe under $cef" }
$exe = Join-Path $out 'renegade.exe'
Copy-Item $bootstrap.FullName $exe -Force
# Renegade's icon in place of CEF's (D124): the images of packaging\windows\renegade.ico as icon
# resources 1 to 7, and the icon group CEF's bootstrap uses (32512) naming them. The bootstrap
# is not signed, so changing its resources breaks nothing.
Add-Type -Namespace Renegade -Name Res -MemberDefinition @'
[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern IntPtr BeginUpdateResource(string file, bool deleteExisting);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern bool UpdateResource(IntPtr update, IntPtr type, IntPtr name, ushort lang, byte[] data, uint size);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern bool EndUpdateResource(IntPtr update, bool discard);
'@
$ico = [IO.File]::ReadAllBytes((Join-Path $root 'packaging\windows\renegade.ico'))
$count = [BitConverter]::ToUInt16($ico, 4)
$update = [Renegade.Res]::BeginUpdateResource($exe, $false)
if ($update -eq [IntPtr]::Zero) { throw "cannot open $exe for its icon" }
$group = New-Object IO.MemoryStream
$group.Write($ico, 0, 6)
for ($i = 0; $i -lt 8; $i++) {
  if ($i -ge $count) {
    # CEF's bootstrap has an eighth image; nothing names it once the group is replaced.
    [void][Renegade.Res]::UpdateResource($update, [IntPtr]3, [IntPtr]($i + 1), 1033, $null, 0)
    continue
  }
  $entry = 6 + 16 * $i
  $size = [BitConverter]::ToUInt32($ico, $entry + 8)
  $image = New-Object byte[] $size
  [Array]::Copy($ico, [BitConverter]::ToUInt32($ico, $entry + 12), $image, 0, $size)
  if (-not [Renegade.Res]::UpdateResource($update, [IntPtr]3, [IntPtr]($i + 1), 1033, $image, $size)) { throw 'icon image' }
  $group.Write($ico, $entry, 12)
  $group.Write([BitConverter]::GetBytes([uint16]($i + 1)), 0, 2)
}
$bytes = $group.ToArray()
if (-not [Renegade.Res]::UpdateResource($update, [IntPtr]14, [IntPtr]32512, 1033, $bytes, $bytes.Length)) { throw 'icon group' }
if (-not [Renegade.Res]::EndUpdateResource($update, $false)) { throw "cannot write the icon into $exe" }
if (-not (Test-Path (Join-Path $out 'libcef.dll'))) {
  # The build copies CEF's runtime files next to its output; if not, take them from CEF.
  Copy-Item (Join-Path $bootstrap.DirectoryName '*') $out -Recurse -Force -Exclude 'bootstrap*.exe', '*.lib', 'include', 'cmake', 'libcef_dll', 'CMakeLists.txt', 'archive.json'
}
# Chromium starts some services in an AppContainer (WebXR's device service, the on-device model),
# and those start only if the AppContainer can read the program's folder. Grant what Chrome's
# installer grants: read and execute for the chromeInstallFiles and lpacChromeInstallFiles
# capabilities. Without it they fail with "Sandbox cannot access executable" (S6).
$installFiles = 'S-1-15-3-1024-3424233489-972189580-2057154623-747635277-1604371224-316187997-3786583170-1043257646',
  'S-1-15-3-1024-2302894289-466761758-1166120688-1039016420-2430351297-4240214049-4028510897-3317428798'
& icacls $out /grant:r ($installFiles | ForEach-Object { "*${_}:(OI)(CI)(RX)" }) | Out-Null
if ($LASTEXITCODE -ne 0) { throw "icacls failed ($LASTEXITCODE)" }
Write-Host "Sandboxed build: $(Join-Path $out 'renegade.exe') (loads renegade.dll)"
