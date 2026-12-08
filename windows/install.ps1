# Baude for Windows: a dedicated WSL distro that runs Baude, shown as ordinary Windows apps.
# Safe to run again: each step is skipped or refreshed if it's already done.
#   powershell -ExecutionPolicy Bypass -File install.ps1
param(
    [string]$Distro = "Baude",
    [string]$Image = "Ubuntu-26.04",
    [string]$RepoUrl = "https://github.com/nassir90/Baude",
    [string]$RepoCheckout = "",          # a Windows checkout to copy from; by default the one this script is in
    [switch]$NoContextMenu               # skip Explorer's "Open in Baude"
)
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$store = Join-Path $env:LOCALAPPDATA "BaudeWSL\distro"
$wslg = Join-Path $env:WINDIR "System32\wslg.exe"
if (-not $RepoCheckout -and (Test-Path (Join-Path (Split-Path -Parent $here) ".git"))) {
    $RepoCheckout = Split-Path -Parent $here
}
if (-not (Test-Path $wslg)) { throw "WSLg isn't here: Windows 11, or Windows 10 with WSL from the Microsoft Store, is needed" }

function ConvertTo-LinuxPath([string]$p) {
    $full = [IO.Path]::GetFullPath($p)
    "/mnt/" + $full.Substring(0, 1).ToLower() + ($full.Substring(2) -replace "\\", "/")
}
function Get-Distros { (wsl.exe -l -q) -replace "`0", "" | ForEach-Object { $_.Trim() } | Where-Object { $_ } }
function Invoke-Wsl {
    & wsl.exe @args
    if ($LASTEXITCODE -ne 0) { throw "wsl $($args -join ' ') failed ($LASTEXITCODE)" }
}

# ---- 1. the distro
if ((Get-Distros) -notcontains $Distro) {
    Write-Host "Creating WSL distro '$Distro' from $Image ..."
    New-Item -ItemType Directory -Force $store | Out-Null
    Invoke-Wsl --install $Image --name $Distro --location $store --no-launch
} else {
    Write-Host "WSL distro '$Distro' exists."
}

# ---- 2. what the Linux side needs to know about this Windows user
$linuxUser = ($env:USERNAME.ToLower() -replace "[^a-z0-9_-]", "")
if (-not $linuxUser -or $linuxUser -notmatch "^[a-z_]") { $linuxUser = "baude" }
$downloads = (New-Object -ComObject Shell.Application).NameSpace("shell:Downloads").Self.Path
$config = [ordered]@{
    LINUX_USER    = $linuxUser
    WIN_HOME      = $env:USERPROFILE
    WIN_DESKTOP   = [Environment]::GetFolderPath("Desktop")
    WIN_DOCUMENTS = [Environment]::GetFolderPath("MyDocuments")
    WIN_PICTURES  = [Environment]::GetFolderPath("MyPictures")
    WIN_DOWNLOADS = $downloads
    REPO_URL      = $RepoUrl
    REPO_WIN      = $RepoCheckout
}
$lines = $config.GetEnumerator() | ForEach-Object { "{0}='{1}'" -f $_.Key, ($_.Value -replace "'", "'\''") }
[IO.File]::WriteAllText((Join-Path $here "config.env"), (($lines -join "`n") + "`n"), (New-Object Text.UTF8Encoding $false))

# ---- 3. provision: root, restart (wsl.conf takes effect), then the user
$linHere = ConvertTo-LinuxPath $here
Write-Host "Installing packages (several minutes the first time) ..."
Invoke-Wsl -d $Distro -u root -- bash "$linHere/provision-root.sh"
Invoke-Wsl --terminate $Distro
Write-Host "Setting up Baude ..."
Invoke-Wsl -d $Distro -u $linuxUser -- bash "$linHere/provision-user.sh"

# ---- 4. Windows shortcuts: no console window, Baude's own icons, started in the Windows home
$apps = Get-Content (Join-Path $here "icons\apps.json") -Raw | ConvertFrom-Json
$menu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Baude"
New-Item -ItemType Directory -Force $menu | Out-Null
$shell = New-Object -ComObject WScript.Shell
foreach ($app in $apps) {
    $lnk = $shell.CreateShortcut((Join-Path $menu "$($app.name).lnk"))
    $lnk.TargetPath = $wslg
    $lnk.Arguments = "-d $Distro --cd `"$($env:USERPROFILE)`" -- /usr/local/bin/baude-launch $($app.command)"
    $lnk.WorkingDirectory = $env:USERPROFILE
    $lnk.Description = if ($app.comment) { $app.comment } else { $app.name }
    if ($app.icon) { $lnk.IconLocation = (Join-Path $here "icons\$($app.icon)") + ",0" }
    $lnk.Save()
    Write-Host "Start Menu: Baude\$($app.name)"
}
$baudeIcon = Join-Path $here "icons\baude.ico"

# ---- 5. toasts under Baude's name
$aumid = "HKCU:\Software\Classes\AppUserModelId\Baude.WSL"
New-Item -Force $aumid | Out-Null
Set-ItemProperty $aumid -Name DisplayName -Value "Baude"
if (Test-Path $baudeIcon) { Set-ItemProperty $aumid -Name IconUri -Value $baudeIcon }

# ---- 6. Explorer: right-click a folder (or inside one) -> Open in Baude
if (-not $NoContextMenu) {
    foreach ($key in "Directory\shell\BaudeWSL", "Directory\Background\shell\BaudeWSL") {
        $path = "HKCU:\Software\Classes\$key"
        New-Item -Force "$path\command" | Out-Null
        Set-ItemProperty $path -Name "(default)" -Value "Open in Baude"
        if (Test-Path $baudeIcon) { Set-ItemProperty $path -Name Icon -Value $baudeIcon }
        Set-ItemProperty "$path\command" -Name "(default)" -Value "`"$wslg`" -d $Distro --cd `"%V`" -- /usr/local/bin/baude-launch baude"
    }
    Write-Host "Explorer: Open in Baude"
}

Write-Host ""
Write-Host "Done. Sign claude in once:   wsl -d $Distro -- claude"
Write-Host "Then start Baude from the Start Menu."
