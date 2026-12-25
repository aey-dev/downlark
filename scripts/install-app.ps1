param(
  [string]$BinDir = ""
)

$ErrorActionPreference = "Stop"

$HostName = "com.mydownloadmanager.host"
$FirefoxExtId = "my-download-manager@local"
$ChromiumExtId = "clfbglfpfmgfdfkpkdbakicjbbhjpeen"

$root = Split-Path -Parent $PSScriptRoot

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

$manifestDir = Join-Path $env:LOCALAPPDATA "my-download-manager"
New-Item -ItemType Directory -Force -Path $manifestDir | Out-Null
$firefoxManifestPath = Join-Path $manifestDir "$HostName.json"
$chromiumManifestPath = Join-Path $manifestDir "$HostName.chromium.json"

$firefoxManifest = [ordered]@{
  name = $HostName
  description = "My Download Manager native messaging host"
  path = $hostExe
  type = "stdio"
  allowed_extensions = @($FirefoxExtId)
} | ConvertTo-Json -Depth 4

$chromiumManifest = [ordered]@{
  name = $HostName
  description = "My Download Manager native messaging host"
  path = $hostExe
  type = "stdio"
  allowed_origins = @("chrome-extension://$ChromiumExtId/")
} | ConvertTo-Json -Depth 4

Write-Utf8NoBom -Path $firefoxManifestPath -Content $firefoxManifest
Write-Utf8NoBom -Path $chromiumManifestPath -Content $chromiumManifest

Set-RegistryDefault -RegPath "HKCU:\Software\Mozilla\NativeMessagingHosts\$HostName" -Value $firefoxManifestPath

$chromiumKeys = @(
  "HKCU:\Software\Google\Chrome\NativeMessagingHosts\$HostName",
  "HKCU:\Software\Chromium\NativeMessagingHosts\$HostName",
  "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\$HostName",
  "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\$HostName"
)
foreach ($key in $chromiumKeys) {
  Set-RegistryDefault -RegPath $key -Value $chromiumManifestPath
}

[Environment]::SetEnvironmentVariable("MDM_APP_EXE", $appExe, "User")

$desktop = [Environment]::GetFolderPath("Desktop")
$shortcutPath = Join-Path $desktop "My Download Manager.lnk"
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($shortcutPath)
$shortcut.TargetPath = $appExe
$shortcut.WorkingDirectory = $installDir
$shortcut.WindowStyle = 1
$shortcut.Description = "My Download Manager"
$shortcut.IconLocation = "$appExe,0"
$shortcut.Save()

Write-Host "Kuruldu:"
Write-Host "  uygulama:         $appExe"
Write-Host "  host:             $hostExe"
Write-Host "  firefox manifest: $firefoxManifestPath"
Write-Host "  chrome manifest:  $chromiumManifestPath"
Write-Host "  kisayol:          $shortcutPath"
Write-Host "Firefox eklentisi:  $root\extension\dist\firefox\manifest.json (veya $root\extension\manifest.json)"
Write-Host "Chromium eklentisi: $root\extension\dist\chromium"
