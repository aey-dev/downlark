param(
  [switch]$RemoveData,
  [switch]$Yes
)

$ErrorActionPreference = "Stop"

$HostName = "com.mydownloadmanager.host"
$AppAumid = "com.mydownloadmanager.app"
$LegacyAppAumid = "MyDownloadManager.App"
$installDir = Join-Path $env:LOCALAPPDATA "Programs\MyDownloadManager"
$manifestDir = Join-Path $env:LOCALAPPDATA "my-download-manager"
$appDataDir = Join-Path $env:APPDATA "my-download-manager"

$firefoxManifests = @(
  (Join-Path $manifestDir "$HostName.json"),
  (Join-Path $appDataDir "$HostName.json")
)
$chromiumManifests = @(
  (Join-Path $manifestDir "$HostName.chromium.json"),
  (Join-Path $appDataDir "$HostName.chromium.json")
)

function Normalize-WinPath {
  param([string]$Value)
  if ([string]::IsNullOrWhiteSpace($Value)) { return "" }
  return $Value.Trim().Trim('"').Replace('/', '\').ToLowerInvariant()
}

function Remove-RegistryHostKeyIfMatch {
  param(
    [Parameter(Mandatory = $true)][string]$RegPath,
    [Parameter(Mandatory = $true)][string[]]$ExpectedManifests
  )
  if (-not (Test-Path $RegPath)) { return }
  $item = Get-ItemProperty -Path $RegPath -Name "(default)" -ErrorAction SilentlyContinue
  $current = if ($null -ne $item) { [string]$item.'(default)' } else { "" }
  $normCurrent = Normalize-WinPath $current
  $matched = $false
  foreach ($exp in $ExpectedManifests) {
    if ($normCurrent -eq (Normalize-WinPath $exp)) {
      $matched = $true
      break
    }
  }
  if ($matched) {
    Remove-Item -Path $RegPath -Force -ErrorAction SilentlyContinue
    Write-Host "Kayit anahtari silindi: $RegPath"
  } elseif (-not [string]::IsNullOrWhiteSpace($current)) {
    Write-Host "Atlandi (baska konuma isaret ediyor): $RegPath -> $current"
  }
}

# Stop running app and native host processes before removing files
foreach ($procName in @("my-download-manager", "mdm-native-host")) {
  Get-Process -Name $procName -ErrorAction SilentlyContinue | ForEach-Object {
    try {
      Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
      Write-Host "Calisan islem durduruldu: $procName ($($_.Id))"
    } catch {
      # Ignore if already exited
    }
  }
}

$firefoxKeys = @(
  "HKCU:\Software\Mozilla\NativeMessagingHosts\$HostName",
  "HKCU:\Software\LibreWolf\NativeMessagingHosts\$HostName",
  "HKCU:\Software\Waterfox\NativeMessagingHosts\$HostName"
)
foreach ($key in $firefoxKeys) {
  Remove-RegistryHostKeyIfMatch -RegPath $key -ExpectedManifests $firefoxManifests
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
  Remove-RegistryHostKeyIfMatch -RegPath $key -ExpectedManifests $chromiumManifests
}

# Remove autostart & StartupApproved values
$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
if (Test-Path $runKey) {
  Remove-ItemProperty -Path $runKey -Name "MyDownloadManager" -ErrorAction SilentlyContinue
}
$approvedKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
if (Test-Path $approvedKey) {
  Remove-ItemProperty -Path $approvedKey -Name "MyDownloadManager" -ErrorAction SilentlyContinue
}

# Remove AUMID and Add/Remove Programs entries
foreach ($aumid in @($AppAumid, $LegacyAppAumid)) {
  $aumidKey = "HKCU:\Software\Classes\AppUserModelId\$aumid"
  if (Test-Path $aumidKey) {
    Remove-Item -Path $aumidKey -Recurse -Force -ErrorAction SilentlyContinue
  }
}
# "_is1" is the entry of a copy installed by Downlark-Setup-x64.exe
foreach ($entry in @("MyDownloadManager", "MyDownloadManager_is1")) {
  $uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$entry"
  if (Test-Path $uninstallKey) {
    Remove-Item -Path $uninstallKey -Recurse -Force -ErrorAction SilentlyContinue
  }
}

# Remove manifests (both %LOCALAPPDATA% and legacy %APPDATA%)
foreach ($manifest in ($firefoxManifests + $chromiumManifests)) {
  if (Test-Path $manifest) {
    Remove-Item -Path $manifest -Force -ErrorAction SilentlyContinue
    Write-Host "Manifest silindi: $manifest"
  }
}

# Remove Desktop and Start Menu shortcuts
$desktopDir = [Environment]::GetFolderPath("Desktop")
$programsDir = [Environment]::GetFolderPath("Programs")
$shortcuts = foreach ($dir in @($desktopDir, $programsDir)) {
  Join-Path $dir "Downlark.lnk"
  Join-Path $dir "My Download Manager.lnk"
}
foreach ($lnk in $shortcuts) {
  if (Test-Path $lnk) {
    Remove-Item -Path $lnk -Force -ErrorAction SilentlyContinue
    Write-Host "Kisayol silindi: $lnk"
  }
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

# Clean manifest directory if empty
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
