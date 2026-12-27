# Prepares this session for building Roomwright. Usage: . .\tools\env.ps1
#
# rustc needs a `dlltool`, and the one bundled with Rust's GNU toolchain needs an
# assembler that isn't bundled. This builds our small replacement and puts it
# first on PATH. Nothing outside the project folder changes.
$rwRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$rwBin = Join-Path $rwRoot 'target\tools\release'
Push-Location (Join-Path $rwRoot 'tools\dlltool')
try { cargo build --quiet --release --locked --target-dir (Join-Path $rwRoot 'target\tools') } finally { Pop-Location }
if ($LASTEXITCODE -ne 0) { throw 'Could not build tools\dlltool' }
if (($env:PATH -split ';') -notcontains $rwBin) { $env:PATH = "$rwBin;$env:PATH" }
