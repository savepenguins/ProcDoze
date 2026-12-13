param(
    [string]$Compiler='ISCC.exe',
    [switch]$RequireSignature,
    [string]$SigningThumbprint,
    [string]$SignTool,
    [string]$TimestampUrl
)
$ErrorActionPreference='Stop'
if (($RequireSignature -or $TimestampUrl -or $SignTool) -and !$SigningThumbprint) {
    throw 'Signing requested but no certificate thumbprint was provided.'
}
if ($SigningThumbprint) {
    if($SigningThumbprint -notmatch '^[a-fA-F0-9]{40}$' -or $TimestampUrl -notmatch '^https?://[A-Za-z0-9./_-]+$'){throw 'Provide certificate thumbprint and RFC 3161 timestamp endpoint'}
    $cert=Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert | Where-Object Thumbprint -eq $SigningThumbprint
    if(!$cert -or !$cert.HasPrivateKey -or !$cert.Verify()){throw 'A trusted code signing certificate with its private key is required.'}
    if(!$SignTool){
        $sdk=Get-ItemPropertyValue 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots' KitsRoot10
        $SignTool=Get-ChildItem (Join-Path $sdk 'bin\10.*\x64\signtool.exe') | Sort-Object {[version]$_.Directory.Parent.Name} -Descending | Select-Object -First 1 -ExpandProperty FullName
        if(!$SignTool){throw 'Install Windows SDK signing tools or supply -SignTool.'}
    }
    $tool=(Get-Command $SignTool -CommandType Application -ErrorAction Stop).Source
}
function Assert-ReleaseSignature([string]$Path) {
    & $tool verify /pa /tw $Path
    if($LASTEXITCODE){throw "Signature or timestamp verification failed for $Path"}
    $signature=Get-AuthenticodeSignature -LiteralPath $Path
    if($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -ne $SigningThumbprint -or !$signature.TimeStamperCertificate){
        throw "Missing timestamp, incorrect signer or invalid signature for $Path"
    }
}
Push-Location -LiteralPath $PSScriptRoot
try {
    $target = (cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json).target_directory
    if($LASTEXITCODE){throw 'Cannot read Cargo metadata'}
    $prior=$env:CARGO_ENCODED_RUSTFLAGS
    $optionsRust=@()
    if ($prior) {$optionsRust+=$prior} elseif ($env:RUSTFLAGS) {$optionsRust+=$env:RUSTFLAGS -split '\s+'}
    $optionsRust+="--remap-path-prefix=$PSScriptRoot=/src/ProcDoze"
    $optionsRust+="--remap-path-prefix=$env:USERPROFILE=/builder"
    $env:CARGO_ENCODED_RUSTFLAGS=$optionsRust -join [char]31
    try { cargo build --release --locked -j 1 } finally { $env:CARGO_ENCODED_RUSTFLAGS=$prior }
    if($LASTEXITCODE){throw 'Rust build failed'}
    Copy-Item -LiteralPath (Join-Path $target 'release\procdoze.exe') -Destination .\ProcDoze.exe -Force
    $options=@('/Qp')
    if($SigningThumbprint){
        & $tool sign /sha1 $SigningThumbprint /fd SHA256 /tr $TimestampUrl /td SHA256 .\ProcDoze.exe
        if($LASTEXITCODE){throw 'Executable signing failed'}
        Assert-ReleaseSignature .\ProcDoze.exe
        $options+='/DSigned'
        $options+=('/Srelease=$q'+$tool+'$q sign /sha1 '+$SigningThumbprint+' /fd SHA256 /tr '+$TimestampUrl+' /td SHA256 $f')
    }
    & $Compiler @options setup.iss
    if($LASTEXITCODE){throw 'Installer build failed'}
    $path=Join-Path (Split-Path $PSScriptRoot) 'ProcDoze-1.1.1-win-x64.exe'
    if($SigningThumbprint){Assert-ReleaseSignature $path}
    else{Write-Warning 'Unsigned build. Use -RequireSignature for a signed release.'}
    Get-FileHash -Algorithm SHA256 -LiteralPath $path
} finally {
    Pop-Location
}