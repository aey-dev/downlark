param(
  [string]$BinDir = "",
  [switch]$NoStartMenu,
  [switch]$NoDesktop,
  [switch]$NoNativeHost
)

$ErrorActionPreference = "Stop"

$HostName = "com.mydownloadmanager.host"
$FirefoxExtIds = @("my-download-manager@aey-dev.github.io", "my-download-manager@local")
$ChromiumExtId = "clfbglfpfmgfdfkpkdbakicjbbhjpeen"
$AppAumid = "com.mydownloadmanager.app"
$LegacyAppAumid = "MyDownloadManager.App"

$root = Split-Path -Parent $PSScriptRoot

# Read workspace version from Cargo.toml
$cargoText = Get-Content -Path (Join-Path $root "Cargo.toml") -Raw
$version = if ($cargoText -match '(?m)\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"') { $Matches[1] } else { "0.3.0" }

if ([string]::IsNullOrWhiteSpace($BinDir)) {
  $meta = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
  $targetRoot = $meta.target_directory
  $appSrc = Join-Path $targetRoot "release\my-download-manager.exe"
  $hostSrc = Join-Path $targetRoot "release\mdm-native-host.exe"
} else {
  $resolvedBin = (Resolve-Path -Path $BinDir).Path
  $appSrc = Join-Path $resolvedBin "my-download-manager.exe"
  $hostSrc = Join-Path $resolvedBin "mdm-native-host.exe"
}

if (-not (Test-Path $appSrc)) {
  throw "Release uygulama bulunamadi: $appSrc (cargo build -p my-download-manager --release veya -BinDir belirtin)"
}
if (-not (Test-Path $hostSrc)) {
  throw "Release native host bulunamadi: $hostSrc (cargo build -p mdm-native-host --release veya -BinDir belirtin)"
}

function Install-BinaryWithRename {
  param(
    [Parameter(Mandatory = $true)][string]$Source,
    [Parameter(Mandatory = $true)][string]$Destination
  )

  if (Test-Path $Destination) {
    $stamp = (Get-Date).ToString("yyyyMMddHHmmssfff")
    $backup = "$Destination.$stamp.old.exe"
    Move-Item -Path $Destination -Destination $backup -Force
    try {
      Copy-Item -Path $Source -Destination $Destination -Force
    } catch {
      Move-Item -Path $backup -Destination $Destination -Force -ErrorAction SilentlyContinue
      throw
    }
    Remove-Item -Path $backup -Force -ErrorAction SilentlyContinue
  } else {
    Copy-Item -Path $Source -Destination $Destination -Force
  }
}

function Write-Utf8NoBom {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Content
  )
  $utf8NoBom = New-Object System.Text.UTF8Encoding $false
  [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

function Set-RegistryDefault {
  param(
    [Parameter(Mandatory = $true)][string]$RegPath,
    [Parameter(Mandatory = $true)][string]$Value
  )
  New-Item -Path $RegPath -Force | Out-Null
  Set-ItemProperty -Path $RegPath -Name "(default)" -Value $Value
}

$installDir = Join-Path $env:LOCALAPPDATA "Programs\MyDownloadManager"
New-Item -ItemType Directory -Force -Path $installDir | Out-Null

# Clean up unlocked .old.exe leftovers from previous updates
Get-ChildItem -Path $installDir -Filter "*.old.exe" -File -ErrorAction SilentlyContinue | ForEach-Object {
  Remove-Item -Path $_.FullName -Force -ErrorAction SilentlyContinue
}

$appExe = Join-Path $installDir "my-download-manager.exe"
$hostExe = Join-Path $installDir "mdm-native-host.exe"

Install-BinaryWithRename -Source $appSrc -Destination $appExe
Install-BinaryWithRename -Source $hostSrc -Destination $hostExe

# Copy license, font attribution, uninstaller, and extension artifacts
foreach ($asset in @("LICENSE", "OFL-Inter.txt")) {
  $srcAsset = Join-Path $root $asset
  if (Test-Path $srcAsset) {
    Copy-Item -Path $srcAsset -Destination (Join-Path $installDir $asset) -Force
  }
}
$uninstallSrc = Join-Path $PSScriptRoot "uninstall-app.ps1"
if (Test-Path $uninstallSrc) {
  Copy-Item -Path $uninstallSrc -Destination (Join-Path $installDir "uninstall-app.ps1") -Force
}
$extDistSrc = Join-Path $root "extension\dist"
if (Test-Path $extDistSrc) {
  $extDst = Join-Path $installDir "extension"
  New-Item -ItemType Directory -Force -Path $extDst | Out-Null
  Copy-Item -Path $extDistSrc -Destination $extDst -Recurse -Force
}

$manifestDir = Join-Path $env:LOCALAPPDATA "my-download-manager"
$firefoxManifestPath = Join-Path $manifestDir "$HostName.json"
$chromiumManifestPath = Join-Path $manifestDir "$HostName.chromium.json"

if (-not $NoNativeHost) {
  New-Item -ItemType Directory -Force -Path $manifestDir | Out-Null

  $firefoxManifest = [ordered]@{
    name = $HostName
    description = "Downlark native messaging host"
    path = $hostExe
    type = "stdio"
    allowed_extensions = $FirefoxExtIds
  } | ConvertTo-Json -Depth 4

  $chromiumManifest = [ordered]@{
    name = $HostName
    description = "Downlark native messaging host"
    path = $hostExe
    type = "stdio"
    allowed_origins = @("chrome-extension://$ChromiumExtId/")
  } | ConvertTo-Json -Depth 4

  Write-Utf8NoBom -Path $firefoxManifestPath -Content $firefoxManifest
  Write-Utf8NoBom -Path $chromiumManifestPath -Content $chromiumManifest

  $firefoxKeys = @(
    "HKCU:\Software\Mozilla\NativeMessagingHosts\$HostName",
    "HKCU:\Software\LibreWolf\NativeMessagingHosts\$HostName",
    "HKCU:\Software\Waterfox\NativeMessagingHosts\$HostName"
  )
  foreach ($key in $firefoxKeys) {
    Set-RegistryDefault -RegPath $key -Value $firefoxManifestPath
  }

  $chromiumKeys = @(
    "HKCU:\Software\Google\Chrome\NativeMessagingHosts\$HostName",
    "HKCU:\Software\Chromium\NativeMessagingHosts\$HostName",
    "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\$HostName",
    "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\$HostName",
    "HKCU:\Software\BraveSoftware\Brave-Browser-Beta\NativeMessagingHosts\$HostName",
    "HKCU:\Software\BraveSoftware\Brave-Browser-Nightly\NativeMessagingHosts\$HostName",
    "HKCU:\Software\Vivaldi\NativeMessagingHosts\$HostName"
  )
  foreach ($key in $chromiumKeys) {
    Set-RegistryDefault -RegPath $key -Value $chromiumManifestPath
  }
}

# Register AUMID for toast notifications
$aumidKey = "HKCU:\Software\Classes\AppUserModelId\$AppAumid"
New-Item -Path $aumidKey -Force | Out-Null
Set-ItemProperty -Path $aumidKey -Name "DisplayName" -Value "Downlark"
$legacyAumidKey = "HKCU:\Software\Classes\AppUserModelId\$LegacyAppAumid"
if (Test-Path $legacyAumidKey) {
  Remove-Item -Path $legacyAumidKey -Recurse -Force -ErrorAction SilentlyContinue
}

# Register Add/Remove Programs entry
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\MyDownloadManager"
$installedUninstall = Join-Path $installDir "uninstall-app.ps1"
New-Item -Path $uninstallKey -Force | Out-Null
Set-ItemProperty -Path $uninstallKey -Name "DisplayName" -Value "Downlark"
Set-ItemProperty -Path $uninstallKey -Name "DisplayVersion" -Value $version
Set-ItemProperty -Path $uninstallKey -Name "Publisher" -Value "Downlark Contributors"
Set-ItemProperty -Path $uninstallKey -Name "InstallLocation" -Value $installDir
Set-ItemProperty -Path $uninstallKey -Name "DisplayIcon" -Value "$appExe,0"
$psExe = Join-Path $env:SystemRoot "System32\WindowsPowerShell\v1.0\powershell.exe"
Set-ItemProperty -Path $uninstallKey -Name "UninstallString" -Value "`"$psExe`" -NoProfile -ExecutionPolicy Bypass -File `"$installedUninstall`""
Set-ItemProperty -Path $uninstallKey -Name "NoModify" -Type DWord -Value 1
Set-ItemProperty -Path $uninstallKey -Name "NoRepair" -Type DWord -Value 1

$shell = New-Object -ComObject WScript.Shell

# Remove a pre-rename shortcut only when it points at this installation
function Remove-LegacyShortcut([string]$Folder) {
  $legacy = Join-Path $Folder "My Download Manager.lnk"
  if ((Test-Path $legacy) -and ($shell.CreateShortcut($legacy).TargetPath -eq $appExe)) {
    Remove-Item -Path $legacy -Force -ErrorAction SilentlyContinue
  }
}

if (-not $NoDesktop) {
  $desktop = [Environment]::GetFolderPath("Desktop")
  Remove-LegacyShortcut $desktop
  $shortcutPath = Join-Path $desktop "Downlark.lnk"
  $shortcut = $shell.CreateShortcut($shortcutPath)
  $shortcut.TargetPath = $appExe
  $shortcut.WorkingDirectory = $installDir
  $shortcut.WindowStyle = 1
  $shortcut.Description = "Downlark"
  $shortcut.IconLocation = "$appExe,0"
  $shortcut.Save()
}

if (-not $NoStartMenu) {
  $programsDir = [Environment]::GetFolderPath("Programs")
  Remove-LegacyShortcut $programsDir
  $startShortcutPath = Join-Path $programsDir "Downlark.lnk"
  $startShortcut = $shell.CreateShortcut($startShortcutPath)
  $startShortcut.TargetPath = $appExe
  $startShortcut.WorkingDirectory = $installDir
  $startShortcut.WindowStyle = 1
  $startShortcut.Description = "Downlark"
  $startShortcut.IconLocation = "$appExe,0"
  $startShortcut.Save()
}

Write-Host "Kuruldu (v$version):"
Write-Host "  uygulama:         $appExe"
Write-Host "  host:             $hostExe"
if (-not $NoNativeHost) {
  Write-Host "  firefox manifest: $firefoxManifestPath"
  Write-Host "  chrome manifest:  $chromiumManifestPath"
}
Write-Host "Firefox eklentisi:  $root\extension\dist\mdm-extension-firefox.xpi"
Write-Host "Chromium eklentisi: $root\extension\dist\chromium"
