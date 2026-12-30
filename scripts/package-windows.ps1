#Requires -Version 7.4
# Run from the repository root after scripts/build-core.sh.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

# The prebuilt standard library keeps the panic formatter even with panic=abort.
$compiler = 'nightly-2026-12-26'
$target = 'x86_64-pc-windows-msvc'
rustup toolchain install $compiler --profile minimal -c rust-src --no-self-update
cargo "+$compiler" build --release --locked --target $target -p clept -p clept-window `
    '-Zbuild-std=std,panic_abort' -Zbuild-std-features=optimize_for_size `
    --config 'target.x86_64-pc-windows-msvc.rustflags=["-Cpanic=immediate-abort","-Zunstable-options","-Zlocation-detail=none"]'

$version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages.Where({ $_.name -eq 'clept' }).version
$prefix = "clept-$version-windows-x64"
$dist = New-Item -ItemType Directory -Force dist
$work = [IO.Directory]::CreateTempSubdirectory('clept-').FullName
try {
    $sdk = "$work\sdk.7z"
    Invoke-WebRequest 'https://github.com/ip7z/7zip/releases/download/26.06/lzma2606.7z' -OutFile $sdk
    if ((Get-FileHash $sdk).Hash -ne '1d9da340870b12712e9068be178a4436fbad785486b62aed6e2aa88ea1e3bb65') {
        throw 'Unexpected LZMA SDK download'
    }
    7z e $sdk bin/x64/7zdec.exe "-o$work"

    $files = Get-Item "target/$target/release/clept.exe", "target/$target/release/clept-window.exe", LICENSE, THIRD-PARTY-NOTICES.md
    7z a -tzip -mx=9 -mfb=258 -mpass=15 "$work\$prefix-portable.zip" $files.FullName
    # BCJ2 separates call and jump targets. Model each byte of these four-byte addresses by its position.
    7z a -t7z -mx=9 -m0=BCJ2 -m1=LZMA2:d=64m:fb=273:lc=4 `
        -m2=LZMA2:d=16m:lc=1:lp=2:fb=273 -m3=LZMA2:d=16m:lc=1:lp=2:fb=273 `
        -mb0:1 -mb0s1:2 -mb0s2:3 "$work\app.7z" $files.FullName
    $size = [Math]::Ceiling(($files | Measure-Object Length -Sum).Sum / 1KB)
    makensis -V3 "-DVERSION=$version" "-DPAYLOAD=$work\app.7z" "-DDECODER=$work\7zdec.exe" `
        "-DINSTALLED_KB=$size" "-DICON=$PWD\assets\icon.ico" "-DOUTPUT=$work\$prefix-Setup.exe" packaging/windows/installer.nsi
    Move-Item "$work\$prefix-*" $dist.FullName -Force
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force
}
