# Installs Fasditor for the current Windows user: copies the release
# executable to %LOCALAPPDATA%\Programs\Fasditor, adds a Start Menu
# shortcut, and registers the Explorer "Open with Fasditor" entries
# (files, folders, folder background) plus file associations.
#
# Everything is per-user (HKCU and %LOCALAPPDATA%), so no administrator
# rights are needed. Nothing in the registry changes until this runs, and
# -Uninstall removes exactly what it created.
#
#   cargo build --release
#   powershell -ExecutionPolicy Bypass -File scripts\install-windows.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\install-windows.ps1 -Uninstall
[CmdletBinding()]
param(
    [switch]$Uninstall,
    [string]$SourceExe = ""
)

$ErrorActionPreference = "Stop"

$repo = Split-Path -Parent $PSScriptRoot
if (-not $SourceExe) {
    $SourceExe = Join-Path $repo "target\release\fasditor.exe"
}

$installDir = Join-Path $env:LOCALAPPDATA "Programs\Fasditor"
$installedExe = Join-Path $installDir "fasditor.exe"
$startMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Fasditor.lnk"

# ProgID shared by the file associations offered in Settings > Default apps.
$progId = "Fasditor.Text"
$extensions = @(
    ".txt", ".md", ".json", ".js", ".ts", ".html", ".css", ".py", ".rs",
    ".toml", ".xml", ".php", ".yml", ".yaml", ".ini", ".log", ".csv"
)

$verbKeys = @(
    "HKCU:\Software\Classes\*\shell\Fasditor",
    "HKCU:\Software\Classes\Directory\shell\Fasditor",
    "HKCU:\Software\Classes\Directory\Background\shell\Fasditor"
)
$appKey = "HKCU:\Software\Classes\Applications\fasditor.exe"
$progKey = "HKCU:\Software\Classes\$progId"
$capsKey = "HKCU:\Software\Fasditor\Capabilities"

function Remove-Key($path) {
    if (Test-Path -LiteralPath $path) {
        Remove-Item -LiteralPath $path -Recurse -Force
    }
}

function Set-Default($path, $value) {
    Set-ItemProperty -LiteralPath $path -Name "(Default)" -Value $value
}

# One context-menu verb: label, icon and the command line Windows runs.
# `argument` is the literal %1 (file/folder) or %V (folder background).
function Add-ShellVerb($path, $argument) {
    New-Item -Path $path -Force | Out-Null
    Set-Default $path "Open with Fasditor"
    Set-ItemProperty -LiteralPath $path -Name "Icon" -Value $installedExe
    New-Item -Path "$path\command" -Force | Out-Null
    Set-Default "$path\command" "`"$installedExe`" `"$argument`""
}

if ($Uninstall) {
    foreach ($key in $verbKeys) { Remove-Key $key }
    Remove-Key $appKey
    Remove-Key $progKey
    Remove-Key "HKCU:\Software\Fasditor"
    if (Test-Path -LiteralPath "HKCU:\Software\RegisteredApplications") {
        Remove-ItemProperty -LiteralPath "HKCU:\Software\RegisteredApplications" `
            -Name "Fasditor" -ErrorAction SilentlyContinue
    }
    if (Test-Path -LiteralPath $startMenu) {
        Remove-Item -LiteralPath $startMenu -Force
    }
    if (Test-Path -LiteralPath $installedExe) {
        Remove-Item -LiteralPath $installedExe -Force
    }
    if ((Test-Path -LiteralPath $installDir) -and
        -not (Get-ChildItem -LiteralPath $installDir -Force)) {
        Remove-Item -LiteralPath $installDir -Force
    }
    Write-Host "Fasditor removed: context menu, file associations, shortcut and $installDir"
    exit 0
}

if (-not (Test-Path -LiteralPath $SourceExe)) {
    Write-Error "Release build not found: $SourceExe`nRun 'cargo build --release' first, or pass -SourceExe <path>."
    exit 1
}

New-Item -ItemType Directory -Path $installDir -Force | Out-Null
Copy-Item -LiteralPath $SourceExe -Destination $installedExe -Force

$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut($startMenu)
$link.TargetPath = $installedExe
$link.WorkingDirectory = $installDir
$link.IconLocation = "$installedExe,0"
$link.Description = "Fasditor"
$link.Save()

Add-ShellVerb "HKCU:\Software\Classes\*\shell\Fasditor" "%1"
Add-ShellVerb "HKCU:\Software\Classes\Directory\shell\Fasditor" "%1"
Add-ShellVerb "HKCU:\Software\Classes\Directory\Background\shell\Fasditor" "%V"

# "Open with" list entry (the app name Windows shows in that dialog).
New-Item -Path $appKey -Force | Out-Null
Set-ItemProperty -LiteralPath $appKey -Name "FriendlyAppName" -Value "Fasditor"
New-Item -Path "$appKey\DefaultIcon" -Force | Out-Null
Set-Default "$appKey\DefaultIcon" "$installedExe,0"
New-Item -Path "$appKey\shell\open\command" -Force | Out-Null
Set-Default "$appKey\shell\open\command" "`"$installedExe`" `"%1`""

# ProgID plus capabilities: makes Fasditor appear in Settings > Default apps
# so the owner can choose it as the default for text/code files.
New-Item -Path $progKey -Force | Out-Null
Set-Default $progKey "Text file"
New-Item -Path "$progKey\DefaultIcon" -Force | Out-Null
Set-Default "$progKey\DefaultIcon" "$installedExe,0"
New-Item -Path "$progKey\shell\open\command" -Force | Out-Null
Set-Default "$progKey\shell\open\command" "`"$installedExe`" `"%1`""

New-Item -Path $capsKey -Force | Out-Null
Set-ItemProperty -LiteralPath $capsKey -Name "ApplicationName" -Value "Fasditor"
Set-ItemProperty -LiteralPath $capsKey -Name "ApplicationDescription" `
    -Value "A small, fast code editor."
Set-ItemProperty -LiteralPath $capsKey -Name "ApplicationIcon" -Value "$installedExe,0"
New-Item -Path "$capsKey\FileAssociations" -Force | Out-Null
foreach ($ext in $extensions) {
    Set-ItemProperty -LiteralPath "$capsKey\FileAssociations" -Name $ext -Value $progId
}
New-Item -Path "HKCU:\Software\RegisteredApplications" -Force | Out-Null
Set-ItemProperty -LiteralPath "HKCU:\Software\RegisteredApplications" `
    -Name "Fasditor" -Value "Software\Fasditor\Capabilities"

Write-Host "Fasditor installed: $installedExe"
Write-Host "  Start Menu shortcut, Explorer context menu and file associations added."
Write-Host "  Windows 11 lists classic entries under 'Show more options'."
Write-Host "  Pick Fasditor in Settings > Default apps to make it the default editor."
Write-Host "  Undo with: powershell -ExecutionPolicy Bypass -File scripts\install-windows.ps1 -Uninstall"
