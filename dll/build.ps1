# Builds napoleon-fixes and makes the release folder + zip:
#   dist/napoleon-fixes-<version>/{dinput8.dll, napoleon-fixes.ini, README.txt}
#   dist/napoleon-fixes-<version>.zip
# Usage: powershell -ExecutionPolicy Bypass -File build.ps1 [-Test]
#   -Test: for a pre-release: the ini in the zip has the network test settings switched on.
param([switch]$Test)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot

cargo test --release
if ($LASTEXITCODE -ne 0) { throw 'tests failed' }
cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'build failed' }
cargo run --release --example smoke
if ($LASTEXITCODE -ne 0) { throw 'smoke test failed' }

$version = (Select-String -LiteralPath Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$name = "napoleon-fixes-$version"
$dist = Join-Path $PSScriptRoot 'dist'  # whole path: .NET does not follow Set-Location
$out = Join-Path $dist $name
if (Test-Path -LiteralPath $out) { Remove-Item -LiteralPath $out -Recurse -Force }
New-Item -ItemType Directory -Force -Path $out | Out-Null

Copy-Item -LiteralPath 'target\i686-pc-windows-msvc\release\napoleon_fixes.dll' -Destination (Join-Path $out 'dinput8.dll')
Copy-Item -LiteralPath 'napoleon-fixes.ini' -Destination $out
if ($Test) {
    $ini = Join-Path $out 'napoleon-fixes.ini'
    $text = [IO.File]::ReadAllText($ini)
    $on = [ordered]@{ relay_join = 'true'; relay_host = 'true'; join_window_seconds = '40'; socket_timeout_seconds = '25'; join_fix = 'true'; steam_route = 'true' }
    foreach ($k in $on.Keys) {
        if ($text -notmatch "(?m)^$k = ") { throw "no $k in the ini" }
        $text = $text -replace "(?m)^$k = [^\r\n]*", "$k = $($on[$k])"
    }
    [IO.File]::WriteAllText($ini, $text)
}
Copy-Item -LiteralPath 'README.txt' -Destination $out

$zip = Join-Path $dist "$name.zip"
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
Compress-Archive -Path (Join-Path $out '*') -DestinationPath $zip
# The installer checks the download against this (format: "<hash>  <file name>").
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLower()
[IO.File]::WriteAllText("$zip.sha256", "$hash  $name.zip`n")
Write-Host "built $zip ($hash)"
