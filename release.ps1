param(
    [string]$Compiler='ISCC.exe',
    [string]$SigningThumbprint,
    [string]$SignTool='signtool.exe',
    [string]$TimestampUrl
)
$ErrorActionPreference='Stop'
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
        if($SigningThumbprint -notmatch '^[a-fA-F0-9]{40}$' -or $TimestampUrl -notmatch '^https?://[A-Za-z0-9./_-]+$'){throw 'Provide certificate thumbprint and RFC 3161 timestamp endpoint'}
        $tool=(Get-Command $SignTool -CommandType Application -ErrorAction Stop).Source
        & $tool sign /sha1 $SigningThumbprint /fd SHA256 /tr $TimestampUrl /td SHA256 .\ProcDoze.exe
        if($LASTEXITCODE){throw 'Executable signing failed'}
        $options+='/DSigned'
        $options+=('/Srelease=$q'+$tool+'$q sign /sha1 '+$SigningThumbprint+' /fd SHA256 /tr '+$TimestampUrl+' /td SHA256 $f')
    }
    & $Compiler @options setup.iss
    if($LASTEXITCODE){throw 'Installer build failed'}
    $path=Join-Path (Split-Path $PSScriptRoot) 'ProcDoze-1.1.0-win-x64.exe'
    if($SigningThumbprint -and (Get-AuthenticodeSignature $path).Status -ne 'Valid'){throw 'Installer signature validation failed'}
    Get-FileHash -Algorithm SHA256 -LiteralPath $path
} finally {
    Pop-Location
}
