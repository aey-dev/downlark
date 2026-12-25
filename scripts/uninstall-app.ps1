param(
  [switch]$RemoveData,
  [switch]$Yes
)

$ErrorActionPreference = "Stop"

$HostName = "com.mydownloadmanager.host"
$installDir = Join-Path $env:LOCALAPPDATA "Programs\MyDownloadManager"
$manifestDir = Join-Path $env:LOCALAPPDATA "my-download-manager"
$appDataDir = Join-Path $env:APPDATA "my-download-manager"
$firefoxManifestPath = Join-Path $manifestDir "$HostName.json"
$chromiumManifestPath = Join-Path $manifestDir "$HostName.chromium.json"

function Normalize-WinPath {
  param([string]$Value)
  if ([string]::IsNullOrWhiteSpace($Value)) { return "" }
  return $Value.Trim().Trim('"').Replace('/', '\').ToLowerInvariant()
}

function Remove-RegistryHostKeyIfMatch {
  param(
    [Parameter(Mandatory = $true)][string]$RegPath,
    [Parameter(Mandatory = $true)][string]$ExpectedManifest
  )
  if (-not (Test-Path $RegPath)) { return }
  $item = Get-ItemProperty -Path $RegPath -Name "(default)" -ErrorAction SilentlyContinue
  $current = if ($null -ne $item) { [string]$item.'(default)' } else { "" }
  if ((Normalize-WinPath $current) -eq (Normalize-WinPath $ExpectedManifest)) {
    Remove-Item -Path $RegPath -Force -ErrorAction SilentlyContinue
    Write-Host "Kayit anahtari silindi: $RegPath"
  } elseif (-not [string]::IsNullOrWhiteSpace($current)) {
    Write-Host "Atlandi (baska konuma isaret ediyor): $RegPath -> $current"
  }
}

Remove-RegistryHostKeyIfMatch -RegPath "HKCU:\Software\Mozilla\NativeMessagingHosts\$HostName" -ExpectedManifest $firefoxManifestPath

$chromiumKeys = @(
  "HKCU:\Software\Google\Chrome\NativeMessagingHosts\$HostName",
  "HKCU:\Software\Chromium\NativeMessagingHosts\$HostName",
  "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\$HostName",
  "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\$HostName"
)
foreach ($key in $chromiumKeys) {
  Remove-RegistryHostKeyIfMatch -RegPath $key -ExpectedManifest $chromiumManifestPath
}

# Remove autostart value if set
$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
if (Test-Path $runKey) {
  Remove-ItemProperty -Path $runKey -Name "MyDownloadManager" -ErrorAction SilentlyContinue
}

# Remove manifests
foreach ($manifest in @($firefoxManifestPath, $chromiumManifestPath)) {
  if (Test-Path $manifest) {
    Remove-Item -Path $manifest -Force -ErrorAction SilentlyContinue
    Write-Host "Manifest silindi: $manifest"
  }
}

# Remove desktop shortcut
$desktop = [Environment]::GetFolderPath("Desktop")
$shortcutPath = Join-Path $desktop "My Download Manager.lnk"
if (Test-Path $shortcutPath) {
  Remove-Item -Path $shortcutPath -Force -ErrorAction SilentlyContinue
  Write-Host "Kisayol silindi: $shortcutPath"
}

# Clear user environment variable
[Environment]::SetEnvironmentVariable("MDM_APP_EXE", $null, "User")

# Clean .old.exe leftovers and installed directory
if (Test-Path $installDir) {
  Get-ChildItem -Path $installDir -Filter "*.old.exe" -File -ErrorAction SilentlyContinue | ForEach-Object {
    Remove-Item -Path $_.FullName -Force -ErrorAction SilentlyContinue
  }
  try {
    Remove-Item -Path $installDir -Recurse -Force -ErrorAction Stop
    Write-Host "Kurulum klasoru silindi: $installDir"
  } catch {
    Write-Warning "Kurulum klasoru tamamen silinemedi (uygulama acik olabilir): $installDir"
  }
}

# Optionally clean manifest directory if empty
if ((Test-Path $manifestDir) -and -not (Get-ChildItem -Path $manifestDir -Force -ErrorAction SilentlyContinue)) {
  Remove-Item -Path $manifestDir -Force -ErrorAction SilentlyContinue
}

# Decide whether to remove user DB/settings in %APPDATA%
$shouldRemoveData = $RemoveData.IsPresent
if (-not $shouldRemoveData -and -not $Yes.IsPresent -and (Test-Path $appDataDir)) {
  $answer = Read-Host "Kullanici veritabani ve ayarlar da silinsin mi? ($appDataDir) [e/H]"
  if ($answer -match "^[eEyY]") {
    $shouldRemoveData = $true
  }
}

if ($shouldRemoveData -and (Test-Path $appDataDir)) {
  Remove-Item -Path $appDataDir -Recurse -Force -ErrorAction SilentlyContinue
  Write-Host "Kullanici verileri silindi: $appDataDir"
} elseif (Test-Path $appDataDir) {
  Write-Host "Kullanici verileri korundu: $appDataDir"
}

Write-Host "Kaldirma tamamlandi."
