<#
.SYNOPSIS
  Checks what a Renegade build's engine reports, through DevTools (Runtime.evaluate): our own
  CEF's codecs (M12, D149), and whatever later engine patches add. Needs no administrator rights.

.DESCRIPTION
  Starts Renegade with a fresh profile and --remote-debugging-port, opens -Url, evaluates each
  check's expression in that page and compares the answer with what it expects. Prints one line
  a check and exits with the number that failed (0: all passed).

  An engine patch's pull request adds its rows to $Checks below (an expression may return a
  promise; it is awaited) and puts this script's output in the pull request. -Stock flips the
  rows that differ on stock CEF, to show the check tells the two apart.

.EXAMPLE
  $env:CEF_PATH = '<dir>\cef'; cargo build; Remove-Item Env:CEF_PATH
  powershell -ExecutionPolicy Bypass -File tests\platform\engine-check.ps1
#>
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\debug\renegade.exe'),
  [string]$Url = 'https://example.org/',
  # Another Renegade with DevTools on the same port would answer instead (S6): keep it apart.
  [int]$Port = 9334,
  # Expect stock CEF's answers instead of ours.
  [switch]$Stock
)
$ErrorActionPreference = 'Stop'

# Name, expression, what our build answers, what stock CEF answers (S7). Codecs first (D36).
$video = "document.createElement('video')"
$Checks = @(
  @('H.264 baseline', "$video.canPlayType('video/mp4; codecs=`"avc1.42E01E`"')", 'probably', ''),
  @('H.264 high', "$video.canPlayType('video/mp4; codecs=`"avc1.640028`"')", 'probably', ''),
  @('AAC', "$video.canPlayType('audio/mp4; codecs=`"mp4a.40.2`"')", 'probably', ''),
  @('HEVC', "$video.canPlayType('video/mp4; codecs=`"hvc1.1.6.L93.B0`"')", 'probably', ''),
  @('MSE H.264 + AAC', "MediaSource.isTypeSupported('video/mp4; codecs=`"avc1.42E01E, mp4a.40.2`"')", $true, $false),
  @('MSE H.264 high', "MediaSource.isTypeSupported('video/mp4; codecs=`"avc1.640028`"')", $true, $false),
  @('MSE HEVC', "MediaSource.isTypeSupported('video/mp4; codecs=`"hvc1.1.6.L93.B0`"')", $true, $false),
  @('MSE VP9', "MediaSource.isTypeSupported('video/webm; codecs=`"vp9`"')", $true, $true),
  @('MSE AV1', "MediaSource.isTypeSupported('video/mp4; codecs=`"av01.0.05M.08`"')", $true, $true),
  @('MSE Opus', "MediaSource.isTypeSupported('audio/webm; codecs=`"opus`"')", $true, $true)
)

$Exe = (Resolve-Path $Exe).Path
$profileDir = Join-Path $env:TEMP "renegade-engine-check-$PID"
$app = Start-Process -FilePath $Exe -PassThru -ArgumentList "--profile=`"$profileDir`"", "--remote-debugging-port=$Port", $Url
$ws = New-Object System.Net.WebSockets.ClientWebSocket
$failed = 0
try {
  # The page's DevTools target, once the engine lists it.
  $target = $null
  $deadline = (Get-Date).AddSeconds(60)
  while (-not $target) {
    if ((Get-Date) -gt $deadline -or $app.HasExited) { throw "no DevTools target for $Url on port $Port" }
    Start-Sleep -Milliseconds 500
    try {
      # In parentheses: Windows PowerShell passes the JSON array down the pipe as one object.
      $target = (Invoke-RestMethod "http://127.0.0.1:$Port/json/list") |
        Where-Object { $_.type -eq 'page' -and $_.url.StartsWith($Url) } | Select-Object -First 1
    } catch { }
  }
  $ws.ConnectAsync([Uri]$target.webSocketDebuggerUrl, [Threading.CancellationToken]::None).Wait()

  $script:id = 0
  function Invoke-Evaluate([string]$expression) {
    $script:id++
    $request = @{ id = $script:id; method = 'Runtime.evaluate'
      params = @{ expression = $expression; returnByValue = $true; awaitPromise = $true } } | ConvertTo-Json -Compress
    $bytes = [Text.Encoding]::UTF8.GetBytes($request)
    $ws.SendAsync([ArraySegment[byte]]$bytes, 'Text', $true, [Threading.CancellationToken]::None).Wait()
    $buffer = New-Object byte[] 65536
    while ($true) {
      $text = ''
      do {
        $r = $ws.ReceiveAsync([ArraySegment[byte]]$buffer, [Threading.CancellationToken]::None).Result
        $text += [Text.Encoding]::UTF8.GetString($buffer, 0, $r.Count)
      } while (-not $r.EndOfMessage)
      $answer = $text | ConvertFrom-Json
      if ($answer.id -ne $script:id) { continue }
      if ($answer.error) { throw "DevTools: $($answer.error.message)" }
      if ($answer.result.exceptionDetails) { return "exception: $($answer.result.exceptionDetails.exception.description)" }
      return $answer.result.result.value
    }
  }

  $deadline = (Get-Date).AddSeconds(30)
  while ((Invoke-Evaluate 'document.readyState') -ne 'complete') {
    if ((Get-Date) -gt $deadline) { throw "$Url did not finish loading" }
    Start-Sleep -Milliseconds 500
  }
  Write-Host "Engine: $(Invoke-Evaluate 'navigator.userAgent')"
  Write-Host "Page:   $Url ($(if ($Stock) { 'expecting stock CEF' } else { 'expecting our build' }))"
  foreach ($check in $Checks) {
    $expected = if ($Stock) { $check[3] } else { $check[2] }
    $got = Invoke-Evaluate $check[1]
    $ok = $got -is $expected.GetType() -and $got -eq $expected
    if (-not $ok) { $failed++ }
    Write-Host ('{0}  {1,-18} {2}' -f $(if ($ok) { 'pass' } else { 'FAIL' }), $check[0], $(if ($ok) { "$got" } else { "got '$got', expected '$expected'" }))
  }
} finally {
  $ws.Dispose()
  if (-not $app.HasExited) {
    [void]$app.CloseMainWindow()
    if (-not $app.WaitForExit(20000)) { Stop-Process -Id $app.Id -Force }
  }
  Start-Sleep -Seconds 2
  Remove-Item -Recurse -Force $profileDir -ErrorAction SilentlyContinue
}
Write-Host "$($Checks.Count - $failed) of $($Checks.Count) passed"
exit $failed
