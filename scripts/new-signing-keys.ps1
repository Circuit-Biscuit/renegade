# Creates Renegade's signing keys. Safe to re-run: existing keys are kept.
#
#   1. A self-signed Authenticode certificate. The private key stays in the
#      current user's certificate store. Nothing is added to any trusted store.
#   2. An Ed25519 key for signing update manifests, written OUTSIDE the repository.
#   3. An Ed25519 key for signing packs, written OUTSIDE the repository. Its private half
#      becomes the packs repository's Actions secret PACK_SIGNING_KEY (SECURITY.md).
#
# Only the public halves are written into the repository (packaging/signing/).
# See SECURITY.md.

param(
    [string]$KeyDir = (Join-Path $env:USERPROFILE '.renegade\signing')
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$pubDir = Join-Path $repo 'packaging\signing'
# The owner's name is what Windows shows as the publisher (D180). This file has a UTF-8 BOM so
# that Windows PowerShell 5.1 reads the name right.
$subject = 'CN=Çağlayan Karagözler'

$openssl = (Get-Command openssl -ErrorAction SilentlyContinue).Source
if (-not $openssl) { $openssl = Join-Path $env:ProgramFiles 'Git\usr\bin\openssl.exe' }
if (-not (Test-Path $openssl)) { throw 'openssl not found. Install Git for Windows or put openssl on PATH.' }

if ([IO.Path]::GetFullPath($KeyDir).StartsWith($repo, [StringComparison]::OrdinalIgnoreCase)) { throw 'KeyDir must be outside the repository.' }
New-Item -ItemType Directory -Force $pubDir, $KeyDir | Out-Null

# 1. Code-signing certificate
$cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
    Where-Object { $_.Subject -eq $subject -and $_.NotAfter -gt (Get-Date) } |
    Sort-Object NotAfter -Descending | Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject `
        -KeyAlgorithm RSA -KeyLength 4096 -HashAlgorithm SHA256 `
        -KeyExportPolicy Exportable -CertStoreLocation Cert:\CurrentUser\My `
        -NotAfter (Get-Date).AddYears(5)
    Write-Host "Created code-signing certificate $($cert.Thumbprint)"
} else {
    Write-Host "Kept existing code-signing certificate $($cert.Thumbprint)"
}
Export-Certificate -Cert $cert -FilePath (Join-Path $pubDir 'renegade-selfsigned.cer') | Out-Null

# 2. Update-signing key
$private = Join-Path $KeyDir 'update-signing.key.pem'
if (-not (Test-Path $private)) {
    & $openssl genpkey -algorithm ed25519 -out $private
    if ($LASTEXITCODE -ne 0) { throw 'openssl genpkey failed' }
    Write-Host "Created update-signing key in $KeyDir"
} else {
    Write-Host "Kept existing update-signing key in $KeyDir"
}
& $openssl pkey -in $private -pubout -out (Join-Path $pubDir 'update-signing.pub.pem')
if ($LASTEXITCODE -ne 0) { throw 'openssl pkey failed' }

# 3. Pack-signing key
$private = Join-Path $KeyDir 'pack-signing.key.pem'
if (-not (Test-Path $private)) {
    & $openssl genpkey -algorithm ed25519 -out $private
    if ($LASTEXITCODE -ne 0) { throw 'openssl genpkey failed' }
    Write-Host "Created pack-signing key in $KeyDir"
} else {
    Write-Host "Kept existing pack-signing key in $KeyDir"
}
& $openssl pkey -in $private -pubout -out (Join-Path $pubDir 'pack-signing.pub.pem')
if ($LASTEXITCODE -ne 0) { throw 'openssl pkey failed' }

Write-Host "Public halves written to packaging\signing. Private halves are not in the repository."
