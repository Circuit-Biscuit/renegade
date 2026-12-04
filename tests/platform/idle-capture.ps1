<#
.SYNOPSIS
  What an idle Renegade sends over the network: a fresh profile's first start, then a restart of
  the same profile, each left alone on the new-tab page. Needs no administrator rights.

.DESCRIPTION
  Two views, because each can miss what the other sees:
  - Chromium's own net log (--log-net-log): every request, name lookup and socket of the
    engine's network stack, however short.
  - Windows' view of the processes (Get-NetTCPConnection, Get-NetUDPEndpoint), polled every
    second: connections made outside the network stack, if they last that long.
  It prints what it found and keeps the raw files in -Out. Those files name this machine's
  addresses and paths: do not commit them.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tests\platform\idle-capture.ps1 -Minutes 10
#>
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\debug\renegade.exe'),
  [int]$Minutes = 10,
  [string]$Out = (Join-Path $env:TEMP 'renegade-idle-capture'),
  # More switches for the engine, to try one out.
  [string[]]$ExtraArgs = @()
)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
if (Test-Path $Out) { Remove-Item -Recurse -Force $Out }
New-Item -ItemType Directory -Force $Out | Out-Null
$profileDir = Join-Path $Out 'profile'

function Get-RenegadeProcessIds {
  # Every process of this profile: the browser and the engine's renderer, GPU and utility ones.
  $pattern = [regex]::Escape($profileDir)
  @(Get-CimInstance Win32_Process -Filter "Name='renegade.exe'" |
      Where-Object { $_.CommandLine -match $pattern -or $_.CommandLine -match [regex]::Escape((Join-Path $profileDir 'engine')) } |
      ForEach-Object { [int]$_.ProcessId })
}

function Invoke-IdleRun([string]$name) {
  $netlog = Join-Path $Out "netlog-$name.json"
  Write-Host "== $name : $Minutes min idle on the new-tab page"
  $p = Start-Process -FilePath $Exe -PassThru -ArgumentList (@("--profile=`"$profileDir`"", "--log-net-log=`"$netlog`"") + $ExtraArgs)
  $seen = @{}
  $deadline = (Get-Date).AddMinutes($Minutes)
  while ((Get-Date) -lt $deadline -and -not $p.HasExited) {
    $ids = Get-RenegadeProcessIds
    if ($ids.Count -gt 0) {
      Get-NetTCPConnection -OwningProcess $ids -ErrorAction SilentlyContinue |
        Where-Object { $_.RemoteAddress -notin '0.0.0.0', '::', '127.0.0.1', '::1' } |
        ForEach-Object { $seen["tcp $($_.RemoteAddress):$($_.RemotePort) ($($_.State))"] = $true }
      Get-NetUDPEndpoint -OwningProcess $ids -ErrorAction SilentlyContinue |
        ForEach-Object { $seen["udp socket $($_.LocalAddress):$($_.LocalPort)"] = $true }
    }
    Start-Sleep -Seconds 1
  }
  if (-not $p.HasExited) {
    [void]$p.CloseMainWindow()
    if (-not $p.WaitForExit(20000)) { Stop-Process -Id $p.Id -Force; Write-Host '  (did not close in 20 s: killed; the net log may be cut short)' }
  }
  Start-Sleep -Seconds 2
  Write-Host '  Windows saw (TCP connections to other machines, UDP sockets):'
  if ($seen.Count -eq 0) { Write-Host '    nothing' } else { $seen.Keys | Sort-Object | ForEach-Object { Write-Host "    $_" } }
  Write-Host '  The engine''s net log has:'
  Show-NetLog $netlog
}

function Show-NetLog([string]$path) {
  if (-not (Test-Path $path)) { Write-Host '    no net log written'; return }
  $text = Get-Content -Raw $path
  # A log cut short by a kill lacks its closing brackets.
  if ($text.TrimEnd() -notmatch '\}\s*$') { $text = $text.TrimEnd().TrimEnd(',') + ']}' }
  $log = $text | ConvertFrom-Json
  $names = @{}
  $log.constants.logEventTypes.PSObject.Properties | ForEach-Object { $names[[int]$_.Value] = $_.Name }
  $found = @{}
  foreach ($e in $log.events) {
    if (-not $e.params) { continue }
    $type = $names[[int]$e.type]
    # This machine's own end of a socket says nothing about where anything went.
    if ($type -in 'UDP_LOCAL_ADDRESS', 'TCP_CONNECT_ATTEMPT_LOCAL') { continue }
    foreach ($key in 'url', 'host', 'address') {
      $value = $e.params.$key
      if (-not ($value -is [string]) -or $value -eq '') { continue }
      if ($value -match '^(renegade|data|chrome|devtools|about|blob):') { continue }
      $note = ''
      if ($value -match '127\.0\.0\.1|^\[::1\]|localhost') { $note = ' (this machine)' }
      elseif ($type -eq 'UDP_CONNECT' -or ($type -eq 'SOCKET_CONNECT' -and $key -eq 'address')) { $note = ' (UDP connect: picks a route, sends nothing by itself)' }
      $found["$key $value$note"] = $type
    }
  }
  if ($found.Count -eq 0) { Write-Host '    no request, name lookup or socket to the network' }
  else { $found.Keys | Sort-Object | ForEach-Object { Write-Host "    $_   [$($found[$_])]" } }
}

Invoke-IdleRun 'first-start'
Invoke-IdleRun 'restart'
Write-Host @"

What to expect (ARCHITECTURE section 12):
  first start only: https://easylist.to/..., https://ublockorigin.github.io/...,
  https://pgl.yoyo.org/..., https://raw.githubusercontent.com/... (StevenBlack's hosts)
                          Shield's filter lists, downloaded once for the new profile, and
                          Windows seeing their HTTPS connections until they close.
                          Off: Settings > Shield. Not again on the restart: they are fresh.
  https://github.com/Circuit-Biscuit/renegade/releases/latest/download/manifest.json(.sig)
                          Renegade's own update check (D169), at each start, redirected to
                          release-assets.githubusercontent.com. Off: Settings > Updates.
  wpad:80                 Windows' proxy auto-detection ("Automatically detect settings"),
                          asked on this network only. Off: that Windows setting.
  http://127.0.0.1:9/...  the component updater, sent to a closed port on this machine.
  [...]:443 UDP connect   Chromium's IPv6 check on the way to the wpad lookup; no packet.
Anything else, and anything in "Windows saw", is a connection to report.
Raw files (they name this machine's addresses; do not commit them): $Out
"@
