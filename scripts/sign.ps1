<#
.SYNOPSIS
  Signs Renegade's programs with the Authenticode certificate the updater pins (D130).

.DESCRIPTION
  Signs each -Path with SHA-256, with the certificate whose public half is -Signer
  (packaging\signing\renegade-selfsigned.cer by default): the one scripts\new-signing-keys.ps1
  created in the current user's certificate store, or, with -Pfx, one exported with its private
  key (the Release workflow's secret; its password in the environment variable
  RENEGADE_SIGNING_PASSWORD). A certificate other than -Signer is refused, since the updater
  would refuse what it signed. PowerShell's own Set-AuthenticodeSignature signs: no Windows SDK.
  A self-signed certificate is not trusted by Windows, so the status it reports is
  "UnknownError"; the signature is there all the same, and the updater checks it with its key.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\sign.ps1 -Path target\package\Renegade\renegade.exe
#>
param(
  [Parameter(Mandatory)][string[]]$Path,
  [string]$Signer = (Join-Path (Split-Path -Parent $PSScriptRoot) 'packaging\signing\renegade-selfsigned.cer'),
  [string]$Pfx,
  [string]$TimestampServer
)
$ErrorActionPreference = 'Stop'
$pinned = [IO.File]::ReadAllBytes((Resolve-Path $Signer))

if ($Pfx) {
  $password = $env:RENEGADE_SIGNING_PASSWORD
  $cert = New-Object Security.Cryptography.X509Certificates.X509Certificate2 (Resolve-Path $Pfx).Path, $password
} else {
  $cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
    Where-Object { [Convert]::ToBase64String($_.RawData) -eq [Convert]::ToBase64String($pinned) } |
    Select-Object -First 1
  if (-not $cert) { throw "The certificate in $Signer is not in the current user's store (scripts\new-signing-keys.ps1 makes it), and no -Pfx was given." }
}
if ([Convert]::ToBase64String($cert.RawData) -ne [Convert]::ToBase64String($pinned)) { throw "The certificate is not the one in $Signer." }
if (-not $cert.HasPrivateKey) { throw 'The certificate has no private key here.' }

foreach ($file in $Path) {
  $arguments = @{ FilePath = $file; Certificate = $cert; HashAlgorithm = 'SHA256' }
  if ($TimestampServer) { $arguments.TimestampServer = $TimestampServer }
  $result = Set-AuthenticodeSignature @arguments
  if (-not $result.SignerCertificate -or $result.SignerCertificate.Thumbprint -ne $cert.Thumbprint -or $result.Status -notin 'Valid', 'UnknownError') {
    throw "Signing $file failed: $($result.Status) $($result.StatusMessage)"
  }
  Write-Host "Signed $file"
}
