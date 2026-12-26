param(
  [string]$BinDir = "",
  [string]$OutDir = "",
  [switch]$AllowDebug
)

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutDir)) {
  $OutDir = Join-Path $root "dist\MyDownloadManager-portable"
}

if ([string]::IsNullOrWhiteSpace($BinDir)) {
  $meta = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
  $targetRoot = $meta.target_directory
  $appSrc = Join-Path $targetRoot "release\my-download-manager.exe"
  $hostSrc = Join-Path $targetRoot "release\mdm-native-host.exe"
  if ($AllowDebug.IsPresent -and (-not (Test-Path $appSrc) -or -not (Test-Path $hostSrc))) {
    $appSrc = Join-Path $targetRoot "debug\my-download-manager.exe"
    $hostSrc = Join-Path $targetRoot "debug\mdm-native-host.exe"
    Write-Warning "Release ikilileri bulunamadi; debug ikilileri paketleniyor."
  }
} else {
  $resolvedBin = (Resolve-Path -Path $BinDir).Path
  $appSrc = Join-Path $resolvedBin "my-download-manager.exe"
  $hostSrc = Join-Path $resolvedBin "mdm-native-host.exe"
}

if (-not (Test-Path $appSrc)) { throw "Uygulama ikilisi bulunamadi: $appSrc" }
if (-not (Test-Path $hostSrc)) { throw "Native host ikilisi bulunamadi: $hostSrc" }

$extDistSrc = Join-Path $root "extension\dist"
if (-not (Test-Path $extDistSrc)) {
  throw "extension\dist bulunamadi. Once calistirin: node extension/build.mjs"
}

function Write-Utf8NoBom {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Content
  )
  $utf8NoBom = New-Object System.Text.UTF8Encoding $false
  [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

if (Test-Path $OutDir) {
  Remove-Item -Path $OutDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

Copy-Item -Path $appSrc -Destination (Join-Path $OutDir "my-download-manager.exe") -Force
Copy-Item -Path $hostSrc -Destination (Join-Path $OutDir "mdm-native-host.exe") -Force

foreach ($asset in @("LICENSE", "OFL-Inter.txt")) {
  $srcAsset = Join-Path $root $asset
  if (Test-Path $srcAsset) {
    Copy-Item -Path $srcAsset -Destination (Join-Path $OutDir $asset) -Force
  }
}

$extDst = Join-Path $OutDir "extension"
New-Item -ItemType Directory -Force -Path $extDst | Out-Null
$extFirefoxXpi = Join-Path $extDistSrc "mdm-extension-firefox.xpi"
if (Test-Path $extFirefoxXpi) {
  Copy-Item -Path $extFirefoxXpi -Destination (Join-Path $extDst "mdm-extension-firefox.xpi") -Force
}
$extChromiumSrc = Join-Path $extDistSrc "chromium"
if (Test-Path $extChromiumSrc) {
  Copy-Item -Path $extChromiumSrc -Destination (Join-Path $extDst "chromium") -Recurse -Force
}
$extFirefoxSrc = Join-Path $extDistSrc "firefox"
if (Test-Path $extFirefoxSrc) {
  Copy-Item -Path $extFirefoxSrc -Destination (Join-Path $extDst "firefox") -Recurse -Force
}

Write-Utf8NoBom -Path (Join-Path $OutDir "portable.txt") -Content "Portable mode enabled. Application data is stored in .\data\`n"

$readme = @'
My Download Manager - Portable Surum / Portable Edition
=======================================================

Kullanim (TR):
1. Bu klasoru istediginiz konuma (USB bellek dahil) tasiyabilirsiniz.
2. portable.txt dosyasi bulundugu surece veritabani, ayarlar ve native host
   manifest dosyalari .\data\ klasorunde saklanir.
3. USB'de veya bilgisayarda iz birakmamak icin tarayici kaydi OTOMATIK yapilmaz.
   Tarayici entegrasyonu isterseniz: Ayarlar -> Tarayici -> "Native Host Kaydet / Onar"
   butonuna tiklayin; cikarirken ayni ekrandan "Kayitlari Temizle" ile silebilirsiniz.
4. Tarayici eklentisini yukleyin:
   - Firefox: extension\mdm-extension-firefox.xpi veya about:debugging ->
     extension\firefox\manifest.json
   - Chrome/Edge/Brave/Vivaldi: chrome://extensions -> Gelistirici modu ->
     Paketlenmemis oge yukle -> extension\chromium

Usage (EN):
1. Move this folder anywhere you like (including a USB drive).
2. While portable.txt is present, database, settings, and native messaging
   manifests are stored inside .\data\.
3. To leave zero traces on the host PC, browser registration is NOT automatic.
   To enable it, open Settings -> Browser -> "Register / Repair Native Host";
   before unplugging, click "Unregister / Clean" on the same page.
4. Load the browser extension from extension\mdm-extension-firefox.xpi (Firefox)
   or extension\chromium (Chrome/Edge/Brave/Vivaldi).
'@

Write-Utf8NoBom -Path (Join-Path $OutDir "PORTABLE-README.txt") -Content $readme

Write-Host "Portable paket olusturuldu: $OutDir"
Get-ChildItem -Path $OutDir | Select-Object Name, Length
