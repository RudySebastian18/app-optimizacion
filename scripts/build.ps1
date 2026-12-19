param([switch]$NoBundle)
$ErrorActionPreference = 'Stop'
$projectPath = Split-Path $PSScriptRoot
Set-Location -LiteralPath $projectPath
$buildRoot = 'D:\AppOpti\.build'
$env:CARGO_HOME = Join-Path $buildRoot 'cargo'
$env:CARGO_BUILD_JOBS = '4'
$env:TEMP = Join-Path $buildRoot 'tmp'
$env:TMP = $env:TEMP
$env:npm_config_cache = Join-Path $buildRoot 'npm'
New-Item -ItemType Directory -Path $env:CARGO_HOME, $env:TEMP, $env:npm_config_cache -Force | Out-Null
$arguments = @('run', 'tauri', '--', 'build')
if ($NoBundle) { $arguments += '--no-bundle' }
& npm.cmd @arguments
if ($LASTEXITCODE -ne 0) { throw 'Falló la compilación de v3.0.' }
