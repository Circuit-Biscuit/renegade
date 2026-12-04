<#
.SYNOPSIS
  Sets Renegade's version, commits and tags it (docs/specs/updater.md, "Release pipeline", D131).

.DESCRIPTION
  Sets -Version (x.y.z) in the workspace's Cargo.toml and in crates\renegade-sandboxed\Cargo.toml
  (its own workspace, D21), updates both Cargo.lock files, turns CHANGELOG.md's
  "## [Unreleased]" entries into "## [x.y.z] - <today>" under a new, empty Unreleased, then
  commits "chore(release): x.y.z" and tags it vx.y.z. It pushes nothing: push the commit and the
  tag, then start the Release workflow on the tag.

  Refuses: a version that is not x.y.z or not above the current one, uncommitted changes, an
  Unreleased section with nothing in it, an existing tag.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\bump.ps1 0.2.0
#>
param([Parameter(Mandatory)][string]$Version)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

function Invoke-Native([string]$Exe, [string[]]$Arguments) {
  $ErrorActionPreference = 'Continue'
  & $Exe @Arguments
  $ErrorActionPreference = 'Stop'
  if ($LASTEXITCODE -ne 0) { throw "$Exe $($Arguments -join ' ') failed ($LASTEXITCODE)" }
}

if ($Version -notmatch '^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$') { throw "$Version is not x.y.z." }
$workspace = Join-Path $root 'Cargo.toml'
$sandboxed = Join-Path $root 'crates\renegade-sandboxed\Cargo.toml'
$changelog = Join-Path $root 'CHANGELOG.md'
$pattern = '(?m)^version = "([^"]+)"'

$current = [regex]::Match([IO.File]::ReadAllText($workspace), $pattern).Groups[1].Value
if ([version]$Version -le [version]$current) { throw "$Version is not above the current version, $current." }
Push-Location $root
try {
  if (git status --porcelain) { throw 'Commit or set aside your changes first.' }
  if (git tag --list "v$Version") { throw "Tag v$Version exists." }

  $text = [IO.File]::ReadAllText($changelog)
  $unreleased = [regex]::Match($text, '(?ms)^## \[Unreleased\]\s*$(.*?)(?=^## \[|\z)')
  if (-not $unreleased.Success -or -not $unreleased.Groups[1].Value.Trim()) {
    throw 'CHANGELOG.md has nothing under ## [Unreleased]: say what this release changes.'
  }
  $date = Get-Date -Format 'yyyy-MM-dd'
  $text = $text.Remove($unreleased.Index, "## [Unreleased]".Length).Insert($unreleased.Index, "## [Unreleased]`n`n## [$Version] - $date")
  $utf8 = New-Object Text.UTF8Encoding $false
  [IO.File]::WriteAllText($changelog, $text, $utf8)

  # The first `version = ` line: [workspace.package]'s in the root, [package]'s in the sandboxed crate.
  foreach ($toml in $workspace, $sandboxed) {
    $content = [IO.File]::ReadAllText($toml)
    [IO.File]::WriteAllText($toml, ([regex]$pattern).Replace($content, "version = `"$Version`"", 1), $utf8)
  }
  Invoke-Native cargo @('update', '--workspace', '--offline')
  Invoke-Native cargo @('update', '--workspace', '--offline', '--manifest-path', $sandboxed)

  Invoke-Native git @('add', 'Cargo.toml', 'Cargo.lock', 'crates/renegade-sandboxed/Cargo.toml', 'crates/renegade-sandboxed/Cargo.lock', 'CHANGELOG.md')
  Invoke-Native git @('commit', '-q', '-m', "chore(release): $Version")
  Invoke-Native git @('tag', "v$Version")
  Write-Host "Version $Version committed and tagged v$Version. Next: git push origin HEAD v$Version, then start the Release workflow on v$Version."
} finally { Pop-Location }
