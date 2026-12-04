<#
.SYNOPSIS
  Builds Renegade's own CEF (M12, D149): the CEF the `cef` crate is generated for, with H.264,
  HEVC and AAC (D36), laid out so that CEF_PATH can point the app's build at it.

.DESCRIPTION
  Runs CEF's automate-git.py (docs/specs/engine-build.md) into -Dir, on any drive but outside
  this repository, and leaves <Dir>\cef\<cef version>\cef_windows_x86_64\, the layout the
  `cef-dll-sys` build script reads.
  Then:  $env:CEF_PATH = '<Dir>\cef'; cargo build
  Unset CEF_PATH to go back to the stock download in .cef.

  The leanest form: no Chromium history, Chromium's "small" checkout (no test data), release
  only, no debug symbols, only the targets the distribution needs. Download caches go once the
  checkout is done; the checkout, its build and depot_tools go once the distribution is laid
  out (-Keep keeps them, for a quicker next build). About 45 GB at the peak (measured; it
  refuses to start with less than 60 GB free) and 0.4 GB kept.

  Needs 16 GB of RAM (32 GB better), Visual Studio 2022 17.13.4 or later with "Desktop
  development with C++" and ATL/MFC, the Windows SDK 10.0.28000 with Debugging Tools for
  Windows, git and Python 3 on PATH. About 8 hours on 16 cores. Run it again after a failure:
  nothing is deleted then, and automate-git.py resumes. A "midl.exe output different" failure
  is taken care of (the spec, "First run"). -Jobs 10 caps the compile at 10 jobs, at
  below-normal priority, for a machine that must stay usable (or stay up) meanwhile.
  patches\engine\*.patch are applied after CEF's own (the spec, "Our patches").

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\build-engine.ps1 -Dir C:\cef
#>
param(
  [Parameter(Mandatory)][string]$Dir,
  [int]$MinFreeGB = 60,
  [switch]$Keep,
  # At most this many compile jobs, at below-normal priority (0: one a core, normal priority).
  [int]$Jobs = 0
)
$ErrorActionPreference = 'Stop'
# Child processes inherit a below-normal priority class: python, siso and every compiler.
if ($Jobs -gt 0) { (Get-Process -Id $PID).PriorityClass = 'BelowNormal' }

# The CEF the `cef` crate is generated for: its bindings match this exact commit, so the build
# must too. Change all four with each `cef` bump (Cargo.lock's cef-dll-sys version ends in
# +<CefVersion>; the commit and Chromium version are in .cef\<CefVersion>\...\archive.json).
$CefVersion = '156.0.31'
$CefCommit = 'e603d97'
$CefBranch = '8078'
$Chromium = '156.0.8078.100'

# Codecs (D36), Widevine through the component updater (D36), Google's API keys left out (D20).
# No debug symbols, for disk and time (an engine crash is debugged on a build with them).
# Everything else stays CEF's own release defaults. NaCl needs nothing: Chromium 156 has none.
$GnDefines = 'is_official_build=true symbol_level=0 blink_symbol_level=0 proprietary_codecs=true ffmpeg_branding=Chrome enable_widevine=true use_official_google_api_keys=false'

$root = Split-Path -Parent $PSScriptRoot
$lock = Get-Content (Join-Path $root 'Cargo.lock') -Raw
if ($lock -notmatch "name = `"cef-dll-sys`"\r?\nversion = `"[^`"]*\+$([regex]::Escape($CefVersion))`"") {
  throw "Cargo.lock's cef-dll-sys is not CEF ${CefVersion}: update the pins at the top of this script"
}

# Chromium 156 needs this SDK (setup_toolchain.py, vs_toolchain.py, windows_version.cc) and a
# dbghelp.dll in its Debuggers folder (vs_toolchain.py checks only that it exists; an older
# SDK's Debugging Tools do). Without them it fails only at gn gen, after the hours of checkout.
$Sdk = '10.0.28000'
$kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10'
if (-not (Test-Path (Join-Path $kits "Include\$Sdk.0"))) {
  throw "Windows SDK $Sdk is not installed (Visual Studio Installer, Individual components)"
}
if (-not (Test-Path (Join-Path $kits 'Debuggers\x64\dbghelp.dll'))) {
  throw "no Debugging Tools for Windows in $kits\Debuggers: install the SDK's `"Debugging Tools for Windows`" (Apps, Windows Software Development Kit, Modify)"
}

$Dir = [IO.Path]::GetFullPath($Dir)
$rootFull = [IO.Path]::GetFullPath($root).TrimEnd('\') + '\'
if (($Dir.TrimEnd('\') + '\').StartsWith($rootFull, [StringComparison]::OrdinalIgnoreCase)) {
  throw "-Dir must be outside the repository ($root)"
}
New-Item -ItemType Directory -Force $Dir | Out-Null
$drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($Dir))
$freeGB = [math]::Floor($drive.AvailableFreeSpace / 1GB)
# Only before a fresh start: a resumed run's checkout already holds most of the peak.
if ($freeGB -lt $MinFreeGB -and -not (Test-Path (Join-Path $Dir 'code'))) {
  throw "$($drive.Name) has ${freeGB} GB free; the build needs $MinFreeGB GB (-MinFreeGB to change)"
}
foreach ($tool in 'git', 'python') {
  if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { throw "$tool is not on PATH" }
}

$code = Join-Path $Dir 'code'
$depotTools = Join-Path $Dir 'depot_tools'
$cache = Join-Path $Dir 'cache'
# Every download and cache on -Dir's drive, where the cleanup finds them; no shared git cache.
$env:CIPD_CACHE_DIR = Join-Path $cache 'cipd'
$env:VPYTHON_VIRTUALENV_ROOT = Join-Path $Dir 'vpython'
Remove-Item Env:GIT_CACHE_PATH -ErrorAction SilentlyContinue
$env:GN_DEFINES = $GnDefines
$env:CEF_ARCHIVE_FORMAT = 'tar.bz2'
$env:GYP_MSVS_VERSION = '2022'
$env:DEPOT_TOOLS_WIN_TOOLCHAIN = '0'
# Python's installer can put .PY first in PATHEXT; `gclient` then finds gclient.py beside
# gclient.bat and opens it in the .py file's editor instead of running it (and the sync
# "succeeds" with no checkout). This process only.
$env:PATHEXT = ($env:PATHEXT -split ';' | Where-Object { $_ -notin '.PY', '.PYW' }) -join ';'

# automate-git.py from the same branch it builds.
$automate = Join-Path $Dir 'automate-git.py'
Invoke-WebRequest -UseBasicParsing -OutFile $automate `
  "https://raw.githubusercontent.com/chromiumembedded/cef/$CefBranch/tools/automate/automate-git.py"
# automate-git.py has no job limit and autoninja reads none from the environment for siso, only
# its -j (which it turns into siso's -local_jobs): put one into automate-git.py's command.
if ($Jobs -gt 0) {
  $text = Get-Content -Raw $automate
  if (-not $text.Contains("command = 'autoninja '")) { throw "automate-git.py builds without `"command = 'autoninja '`": -Jobs needs a new hook" }
  [IO.File]::WriteAllText($automate, $text.Replace("command = 'autoninja '", "command = 'autoninja -j $Jobs '"))
}

# automate-git.py writes chromium\.gclient only when there is none, so ours comes first: its own
# spec plus Chromium's "small" checkout, which skips test data and benchmarks (DEPS). Android,
# ChromeOS and Fuchsia are not checked out on Windows unless .gclient asks for them.
$chromiumDir = Join-Path $code 'chromium'
New-Item -ItemType Directory -Force $chromiumDir | Out-Null
$gclient = "solutions = [{'managed': False, 'name': 'src', " +
  "'url': 'https://chromium.googlesource.com/chromium/src.git@$Chromium', " +
  "'custom_vars': {'checkout_pgo_profiles': True, 'source_tarball': False, " +
  "'siso_version': 'latest', 'checkout_configuration': 'small'}, " +
  "'custom_deps': {}, 'deps_file': 'DEPS', 'safesync_url': ''}]"
Set-Content -Encoding ascii (Join-Path $chromiumDir '.gclient') $gclient

$common = @(
  $automate,
  "--download-dir=$code",
  "--depot-tools-dir=$depotTools",
  "--branch=$CefBranch",
  "--checkout=$CefCommit",
  '--x64-build',
  '--no-debug-build',
  '--minimal-distrib-only',
  '--no-distrib-docs',
  '--no-chromium-history',
  '--with-pgo-profiles',
  # cefsimple and CEF's bootstrap, which the distribution needs; no cefclient, no tests.
  '--build-target=cefsimple'
)
function Invoke-Python([string[]]$arguments) {
  # Python and git report progress on stderr, which Windows PowerShell would take for a failure.
  $ErrorActionPreference = 'Continue'
  & python @arguments
  $ErrorActionPreference = 'Stop'
  if ($LASTEXITCODE -ne 0) { throw "$(Split-Path -Leaf $arguments[0]) failed ($LASTEXITCODE)" }
}
# The checkout, then the download caches go, then the build from that checkout.
Invoke-Python ($common + '--no-build', '--no-distrib')
if (Test-Path $cache) { Remove-Item -Recurse -Force $cache }

# Our engine patches, patches\engine\*.patch (-p0 against chromium\src, as CEF's own are): each
# copied into the checkout's cef\patch\patches as renegade-<name>.patch, with an entry appended
# to its patch.cfg, so CEF's patcher.py applies them after CEF's own when the build starts
# (gclient_hook.py). patch.cfg starts again from the clean CEF clone every run, and on a kept
# checkout (-Keep) the files our previous copies touched are reverted first (CEF's
# patch_updater.py; patcher.py then reapplies CEF's own), so an edited patch applies cleanly and
# a deleted one is gone, without a new checkout.
$srcCef = Join-Path $chromiumDir 'src\cef'
$cefPatches = Join-Path $srcCef 'patch\patches'
$ours = @(Get-ChildItem (Join-Path $root 'patches\engine\*.patch') | Sort-Object Name)
foreach ($old in Get-ChildItem (Join-Path $cefPatches 'renegade-*.patch')) {
  Invoke-Python (Join-Path $srcCef 'tools\patch_updater.py'), '--revert', '--patch', $old.BaseName
  Remove-Item $old.FullName
}
$cfg = (Get-Content -Raw (Join-Path $code 'cef\patch\patch.cfg')) + "`n# Renegade's engine patches (build-engine.ps1)`npatches += [`n"
foreach ($patch in $ours) {
  Copy-Item $patch.FullName (Join-Path $cefPatches "renegade-$($patch.Name)")
  $cfg += "  {'name': 'renegade-$($patch.BaseName)'},`n"
}
[IO.File]::WriteAllText((Join-Path $srcCef 'patch\patch.cfg'), $cfg + "]`n")

# The build. Chromium compares MIDL's output with copies in third_party\win_build_output\midl,
# and an SDK other than the one those were made with (10.0.28000.1839 here, against CEF's
# .2270) differs by a few bytes in two type libraries: the step fails and prints the
# `copy /y <temp>\* <copies>` that takes our MIDL's output. Take it and go on, up to 4 times
# (one failure each, as the build stops at the first); any other failure stops the script.
# ninja's output goes to a log file, where the copy line can be read.
$buildLog = Join-Path $code "build-$CefBranch-release.log"
$outDir = Join-Path $chromiumDir 'src\out\Release_GN_x64'
for ($try = 1; ; $try++) {
  Write-Host "Compiling (attempt $try); ninja's output: $buildLog"
  try {
    Invoke-Python ($common + '--no-update', '--force-build', '--build-log-file')
    break
  } catch {
    $copies = @(Select-String -Path $buildLog -Pattern '^\s*copy /y (\S+)\\\* (\S+)\s*$' -ErrorAction SilentlyContinue)
    if ($try -ge 4 -or -not $copies) { Get-Content -Tail 40 $buildLog -ErrorAction SilentlyContinue; throw }
    foreach ($copy in $copies) {
      $from, $to = $copy.Matches[0].Groups[1].Value, (Join-Path $outDir $copy.Matches[0].Groups[2].Value)
      Copy-Item -Force "$from\*" $to
      Write-Host "MIDL output differed: took ours into $([IO.Path]::GetFullPath($to))"
    }
  }
}

# The minimal distribution, checked against the pins, then laid out as download-cef does
# (Release and Resources merged, beside cmake, include, libcef_dll and CMakeLists.txt).
$name = "cef_binary_$CefVersion+g$CefCommit+chromium-$($Chromium)_windows64_minimal"
$distrib = Join-Path $chromiumDir "src\cef\binary_distrib\$name"
$archive = "$distrib.tar.bz2"
if (-not (Test-Path $distrib) -or -not (Test-Path $archive)) {
  throw "no $name in $(Split-Path $distrib): the build made a different version"
}
$out = Join-Path $Dir "cef\$CefVersion\cef_windows_x86_64"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item -Recurse "$distrib\Release\*", "$distrib\Resources\*" $out
Copy-Item -Recurse (Join-Path $distrib 'cmake'), (Join-Path $distrib 'include'), (Join-Path $distrib 'libcef_dll') $out
Copy-Item (Join-Path $distrib 'CMakeLists.txt'), (Join-Path $distrib 'CREDITS.html') $out
# cef-dll-sys reads the version from archive.json's name.
$sha1 = (Get-FileHash -Algorithm SHA1 $archive).Hash.ToLowerInvariant()
[ordered]@{ type = 'minimal'; name = "$name.tar.bz2"; sha1 = $sha1 } | ConvertTo-Json |
  Set-Content -Encoding ascii (Join-Path $out 'archive.json')

if (-not $Keep) {
  foreach ($gone in $code, $depotTools, $env:VPYTHON_VIRTUALENV_ROOT, $automate) {
    if (Test-Path $gone) { Remove-Item -Recurse -Force $gone }
  }
}
$keptGB = [math]::Round(((Get-ChildItem -Recurse -File $Dir | Measure-Object Length -Sum).Sum) / 1GB, 1)

Write-Host "Built $name with: $GnDefines"
Write-Host "Patches:  $(if ($ours) { ($ours.BaseName) -join ', ' } else { 'none' })"
Write-Host "Kept in ${Dir}: $keptGB GB"
Write-Host "Use it:   `$env:CEF_PATH = '$(Join-Path $Dir 'cef')'; cargo build"
Write-Host "Stock:    Remove-Item Env:CEF_PATH; cargo build"
