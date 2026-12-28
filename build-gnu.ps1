param([Parameter(Mandatory)][string] $LlvmBin)

$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$llvm = (Resolve-Path -LiteralPath $LlvmBin).Path
$rust = rustc +stable-x86_64-pc-windows-gnu --print sysroot
if ($LASTEXITCODE -ne 0) { throw 'Rust GNU toolchain is unavailable' }
$bundled = Join-Path $rust 'lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained'
$env:PATH = "$llvm;$bundled;$env:PATH"
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = Join-Path $llvm 'ld.lld.exe'
$env:CARGO_ENCODED_RUSTFLAGS = @('-C', "dlltool=$(Join-Path $llvm 'llvm-dlltool.exe')", '-C', 'link-self-contained=yes', '-C', 'linker-flavor=ld.lld') -join [char]31
$env:CARGO_TARGET_DIR = Join-Path $PSScriptRoot 'target-lld'
cargo +stable-x86_64-pc-windows-gnu test --offline --locked --no-default-features
if ($LASTEXITCODE -ne 0) { throw 'Offline recovery test failed' }
$env:CARGO_PROFILE_RELEASE_OPT_LEVEL = '1'
cargo +stable-x86_64-pc-windows-gnu build --offline --release --locked
if ($LASTEXITCODE -ne 0) { throw 'FerrumDrive build failed' }
New-Item -Path dist -ItemType Directory -Force | Out-Null
$loader = 'target-lld\release\WebView2Loader.dll'
$signature = Get-AuthenticodeSignature -LiteralPath $loader
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notlike 'CN=Microsoft Corporation,*') {
    throw 'Microsoft WebView2 loader signature verification failed'
}
Copy-Item -LiteralPath 'target-lld\release\FerrumDrive.exe', $loader -Destination 'dist'
$hashes = Get-FileHash -Algorithm SHA256 -LiteralPath 'dist\FerrumDrive.exe', 'dist\WebView2Loader.dll'
$hashes | ForEach-Object {
    "$($_.Hash.ToLowerInvariant())  $([IO.Path]::GetFileName($_.Path))"
} | Set-Content -Encoding ascii 'dist\SHA256SUMS.txt'
$hashes



