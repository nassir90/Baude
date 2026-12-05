# Removes Baude for Windows: the shortcuts, the Explorer entry, the toast identity and, with -RemoveDistro,
# the WSL distro itself (its chats and settings go with it).
param(
    [string]$Distro = "Baude",
    [switch]$RemoveDistro
)
$ErrorActionPreference = "Stop"

$menu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Baude"
if (Test-Path $menu) { Remove-Item -Recurse -Force $menu }
foreach ($key in "Directory\shell\BaudeWSL", "Directory\Background\shell\BaudeWSL", "AppUserModelId\Baude.WSL") {
    $path = "HKCU:\Software\Classes\$key"
    if (Test-Path $path) { Remove-Item -Recurse -Force $path }
}
Write-Host "Shortcuts and Explorer entry removed."

if ($RemoveDistro) {
    wsl.exe --unregister $Distro
    $store = Join-Path $env:LOCALAPPDATA "BaudeWSL"
    if (Test-Path $store) { Remove-Item -Recurse -Force $store }
    Write-Host "Distro '$Distro' removed."
} else {
    Write-Host "Distro '$Distro' kept (run again with -RemoveDistro to delete it and its data)."
}
