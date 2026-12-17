# Builds the Windows installers into dist\:
#   Fasditor-Setup-<version>.exe  (Inno Setup, per-user)
#   Fasditor-<version>.msi        (WiX 3, per-user)
#
# Needs the release exe (built here unless -SkipBuild) and:
#   - Inno Setup 7 or 6  (ISCC.exe in Program Files, or on PATH)
#   - WiX Toolset 3.x    (candle.exe/light.exe on PATH, or under
#                         %LOCALAPPDATA%\fasditor-tools\wix314)
[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$InnoOnly,
    [switch]$MsiOnly
)

$ErrorActionPreference = "Stop"

$repo = Split-Path -Parent $PSScriptRoot
$installerDir = Join-Path $PSScriptRoot "installer"
$dist = Join-Path $repo "dist"

if (-not $SkipBuild) {
    & cargo build --release --manifest-path (Join-Path $repo "Cargo.toml")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$cargo = Get-Content (Join-Path $repo "Cargo.toml") -Raw
if ($cargo -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
    throw "Could not read the version from Cargo.toml"
}
$version = $Matches[1]

New-Item -ItemType Directory -Path $dist -Force | Out-Null

function Find-Tool($name, $extra) {
    $cmd = Get-Command $name -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    foreach ($candidate in $extra) {
        if ($candidate -and (Test-Path -LiteralPath $candidate)) { return $candidate }
    }
    return $null
}

if (-not $MsiOnly) {
    $pf = $env:ProgramFiles
    $pf86 = ${env:ProgramFiles(x86)}
    $iscc = Find-Tool "ISCC.exe" @(
        "$pf\Inno Setup 7\ISCC.exe",
        "$pf\Inno Setup 6\ISCC.exe",
        "$pf86\Inno Setup 7\ISCC.exe",
        "$pf86\Inno Setup 6\ISCC.exe"
    )
    if (-not $iscc) {
        throw "Inno Setup not found. Install it from https://jrsoftware.org/isdl.php and re-run."
    }
    & $iscc "/DAppVersion=$version" (Join-Path $installerDir "fasditor.iss")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Host "Built $(Join-Path $dist "Fasditor_${version}_x64-setup.exe")"
}

if (-not $InnoOnly) {
    $wix = Split-Path -Parent (Find-Tool "candle.exe" @(
        "$env:LOCALAPPDATA\fasditor-tools\wix314\candle.exe",
        "${env:ProgramFiles(x86)}\WiX Toolset v3.14\bin\candle.exe"
    ))
    if (-not $wix) {
        throw "WiX Toolset 3 not found. Download wix314-binaries.zip from https://github.com/wixtoolset/wix3/releases and extract it to %LOCALAPPDATA%\fasditor-tools\wix314."
    }
    $obj = Join-Path $installerDir "obj"
    New-Item -ItemType Directory -Path $obj -Force | Out-Null
    Push-Location $installerDir
    try {
        & (Join-Path $wix "candle.exe") -nologo -arch x64 -ext WixUIExtension `
            "-dAppVersion=$version" `
            -out (Join-Path $obj "fasditor.wixobj") "fasditor.wxs"
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        & (Join-Path $wix "light.exe") -nologo -spdb -ext WixUIExtension -cultures:en-us `
            -out (Join-Path $dist "Fasditor_${version}_x64_en-US.msi") `
            (Join-Path $obj "fasditor.wixobj")
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }
    Write-Host "Built $(Join-Path $dist "Fasditor_${version}_x64_en-US.msi")"
}
