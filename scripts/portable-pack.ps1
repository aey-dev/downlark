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

$extDistDst = Join-Path $OutDir "extension\dist"
New-Item -ItemType Directory -Force -Path (Join-Path $OutDir "extension") | Out-Null
Copy-Item -Path $extDistSrc -Destination $extDistDst -Recurse -Force

Write-Utf8NoBom -Path (Join-Path $OutDir "portable.txt") -Content "Portable mode enabled. Application data is stored in .\data\`n"

$readme = @'
My Download Manager - Portable Surum / Portable Edition
=======================================================

Kullanim (TR):
1. Bu klasoru istediginiz konuma tasiyabilirsiniz.
2. portable.txt dosyasi bulundugu surece veritabani, ayarlar ve native host
   manifest dosyalari .\data\ klasorunde saklanir.
3. Uygulamayi baslatmak icin my-download-manager.exe dosyasini calistirin.
   Ilk acilista tarayici native messaging kayitlari otomatik guncellenir.
4. Tarayici eklentisini yukleyin:
   - Firefox: about:debugging -> Bu Firefox -> Gecici Eklenti Yukle ->
     extension\dist\firefox\manifest.json
   - Chrome/Edge/Brave/Chromium: chrome://extensions -> Gelistirici modu ->
     Paketlenmemis oge yukle -> extension\dist\chromium

Usage (EN):
1. Move this folder anywhere you like.
2. While portable.txt is present, database, settings, and native messaging
   manifests are stored inside .\data\.
3. Launch my-download-manager.exe. Native messaging host registration is
   updated automatically on startup.
4. Load the browser extension from extension\dist\firefox or
   extension\dist\chromium.
'@

Write-Utf8NoBom -Path (Join-Path $OutDir "PORTABLE-README.txt") -Content $readme

Write-Host "Portable paket olusturuldu: $OutDir"
Get-ChildItem -Path $OutDir | Select-Object Name, Length
