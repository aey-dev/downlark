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

  $hostSrc = Join-Path $targetRoot "release\mdm-native-host.exe"
  if (-not (Test-Path $hostSrc)) {
    $hostSrc = Join-Path $targetRoot "debug\mdm-native-host.exe"
  }

  $appSrc = Join-Path $targetRoot "release\my-download-manager.exe"
  if (-not (Test-Path $appSrc)) {
    $appSrc = Join-Path $targetRoot "debug\my-download-manager.exe"
  }
} else {
  $resolvedBin = (Resolve-Path -Path $BinDir).Path
  $hostSrc = Join-Path $resolvedBin "mdm-native-host.exe"
  $appSrc = Join-Path $resolvedBin "my-download-manager.exe"
}

if (-not (Test-Path $hostSrc)) {
  throw "mdm-native-host.exe bulunamadi: $hostSrc. Once native-host derleyin veya -BinDir belirtin."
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

$manifestDir = Join-Path $env:LOCALAPPDATA "my-download-manager"
New-Item -ItemType Directory -Force -Path $manifestDir | Out-Null
$firefoxManifestPath = Join-Path $manifestDir "$HostName.json"
$chromiumManifestPath = Join-Path $manifestDir "$HostName.chromium.json"

$firefoxManifest = [ordered]@{
  name = $HostName
  description = "My Download Manager native messaging host"
  path = $hostSrc
  type = "stdio"
  allowed_extensions = @($FirefoxExtId)
} | ConvertTo-Json -Depth 4

$chromiumManifest = [ordered]@{
  name = $HostName
  description = "My Download Manager native messaging host"
  path = $hostSrc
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

if (Test-Path $appSrc) {
  [Environment]::SetEnvironmentVariable("MDM_APP_EXE", $appSrc, "User")
}

Write-Host "Native host kaydedildi:"
Write-Host "  firefox manifest: $firefoxManifestPath"
Write-Host "  chrome manifest:  $chromiumManifestPath"
Write-Host "  host:             $hostSrc"
if (Test-Path $appSrc) { Write-Host "  app:              $appSrc" }
Write-Host "Firefox eklentisi:  $root\extension\dist\firefox\manifest.json (veya $root\extension\manifest.json)"
Write-Host "Chromium eklentisi: $root\extension\dist\chromium"
