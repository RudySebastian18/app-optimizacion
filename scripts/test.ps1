$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Split-Path $PSScriptRoot)
$env:CARGO_HOME = 'D:\AppOpti\.build\cargo'
$env:TEMP = 'D:\AppOpti\.build\tmp'
$env:TMP = $env:TEMP
$env:npm_config_cache = 'D:\AppOpti\.build\npm'
New-Item -ItemType Directory -Path $env:TEMP -Force | Out-Null
& npm.cmd run build
if ($LASTEXITCODE -ne 0) { throw 'Falló el frontend.' }
& cargo test --manifest-path src-tauri\Cargo.toml --locked --offline --lib
if ($LASTEXITCODE -ne 0) { throw 'Fallaron las pruebas de Rust.' }
& (Join-Path $PSScriptRoot 'test-helper-permissions.ps1')
