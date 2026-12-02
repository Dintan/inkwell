# One-command Windows-native static ARMv7 Kindle cross-compile (zero WSL, zero Docker)
$ErrorActionPreference = "Stop"
$vc = (Get-ChildItem "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools","C:\Program Files\Microsoft Visual Studio\18" -Recurse -Filter "vcvars64.bat" -ErrorAction SilentlyContinue | Select-Object -First 1).FullName
if (-not $vc) { throw "Could not locate vcvars64.bat" }

$neonFlags = "-C target-cpu=cortex-a53 -C target-feature=+neon"
if ([string]::IsNullOrWhiteSpace($env:RUSTFLAGS)) {
    $env:RUSTFLAGS = $neonFlags
} else {
    $env:RUSTFLAGS = "$($env:RUSTFLAGS) $neonFlags"
}

cmd /c "call `"$vc`" >nul && set `"PATH=%USERPROFILE%\.cargo\bin;%LOCALAPPDATA%\Microsoft\WinGet\Links;%PATH%`" && cd /d $PSScriptRoot && cargo zigbuild --release --target armv7-unknown-linux-musleabihf -p inkwell-app"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$src = Join-Path $PSScriptRoot "target\armv7-unknown-linux-musleabihf\release\inkwell"
$dst = Join-Path $PSScriptRoot "deploy\kindle\extensions\inkwell\bin\inkwell"
Copy-Item -Force $src $dst
Write-Host "Ready for Kindle: $dst ($((Get-Item $dst).Length) bytes)"
