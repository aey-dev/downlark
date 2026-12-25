# My Download Manager (MDM)

Windows için saf Rust ve **Slint yazılım renderer** ile geliştirilmiş; düşük kaynak tüketimli, yüksek hızlı, güvenli ve parçalı indirme yöneticisi.

[![CI](https://github.com/aey-dev/mdm/actions/workflows/ci.yml/badge.svg)](https://github.com/aey-dev/mdm/actions/workflows/ci.yml)
[![Release](https://github.com/aey-dev/mdm/actions/workflows/release.yml/badge.svg)](https://github.com/aey-dev/mdm/actions/workflows/release.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Platform: Windows x64](https://img.shields.io/badge/Platform-Windows%20x64-0078D6.svg)](#kurulum)
[![Status: Beta](https://img.shields.io/badge/Status-Beta-orange.svg)](#durum-ve-yol-haritası)

> [!NOTE]
> **Beta Sürüm:** Proje aktif geliştirme aşamasındadır. Çekirdek indirme motoru, IPC güvenliği, eklentiler ve release hattı otomatik testlerle doğrulanmaktadır (`164/164` test); canlı tarayıcı ve uzun süreli saha kullanımında geri bildirimlere açıktır.

---

## Neden My Download Manager?

Modern indirme yöneticilerinin çoğu WebView2/Electron, Node.js veya JVM/Swing taşır; boşta bile yüzlerce MB RAM tüketir ve yerel HTTP portları açar. MDM tamamen yerli (native) bir mimariyle bu yükleri ortadan kaldırır:

| Özellik | My Download Manager |
|---|---|
| **Arayüz & Render** | Slint `1.19.1` (`winit-software`, `fluent-dark`) — WebView2 / Electron / JVM **yok** |
| **İkili Boyutlar** | Uygulama `~17 MiB` · Native Host `~0.33 MiB` |
| **Boşta Bellek & CPU** | `~27 MiB` RSS (arka planda) · `~0%` boşta CPU (gizli pencerede 0 Hz çizim, 0 DB okuması) |
| **Tarayıcı Köprüsü** | Named Pipe (`\\.\pipe\mydownloadmanager`) + `mdm-native-host` — boşta dinleyen TCP/HTTP portu **yok** |
| **Disk Yazma** | Tek hedef dosyaya random-access + birleştirici `mdm-writer` thread'i — parça birleştirme kopyası **yok** |
| **TLS & Ağ** | `reqwest 0.12` + Windows Schannel (`native-tls`) — ekstra OpenSSL/BoringSSL yükü **yok** |
| **Kalıcılık** | Tek `rusqlite` (WAL, `synchronous = NORMAL`) veritabanı — dosya başına JSON çöpü **yok** |

---

## Özellikler

### İndirme Motoru & Performans
- **Dinamik segmentasyon:** `SafeZone` (`1 MiB`) kilit-azaltılmış bölme, `4 KiB` hizalı `req_end` split-hint, bitişik boş aralığı açık sokette devralma (`takeOverChunk`) ve adaptif `4 → 64 MiB` istek boyutlandırması.
- **Yavaş kuyruk yarışı (`TailRacer`):** Hız sınırı kapalıyken yavaşlayan son segmentte otomatik yedek yarış.
- **Birleştirici yazıcı & bellek bütçesi:** Adanmış `mdm-writer` OS thread'i, çift `File` handle (ayrı `sync_data` ile Windows `FlushFileBuffers` bloklamasını önleme) ve global `64 MiB` `Semaphore` TCP backpressure.
- **Gerçek tekil hız sınırlayıcı (GCRA):** `u128` aritmetik ile tüm indirmeler arasında paylaşılan hız sınırı, canlı hız artışında anında uyanma ve `EnabledWhenBusy` (kullanıcı etkinliğinde sınırla) desteği.
- **Disk fiziği & çökme koruması:** NTFS `FSCTL_SET_SPARSE` (yalnızca tamamlanıp doğrulandığında temizlenir), FAT32/exFAT için devam edilebilir `PartAllocation` (`512 KiB` / `8 MiB`), `DeletePending` kurtarma (`.saved`) ve `parts::OWNERS` sahiplik koruması.

### Veri Bütünlüğü & Dayanıklılık
- **Sessiz bozulma korumaları:** Segment `0` ve boyutu bilinmeyen `resume` dahil sınırlı `Range` isteklerinde `200 OK` reddi, `Content-Range` başlangıç/toplam doğrulaması, `0` bayt desteği, `256 B` probe tuzağı ve `416` düz-GET fallback'i.
- **Validator doğrulaması:** `If-Range` (güçlü `ETag` → `Last-Modified`), `whole_file_md5` toleransı, validator olmayan sunucularda `64 KiB` `verify_overlap_64k`, zorunlu `gzip`/`deflate` açma ve `text/html` / `cf-mitigated` hata sayfası koruması.
- **Akıllı retry & link yenileme:** İlerleme sıfırlamalı `0 ms` yeniden bağlanma, equal-jitter backoff, `Retry-After` (saniye & HTTP-date), `403`/`429`/`503` bağlantı limiti öğrenimi (`HostLimits`), süresi dolan yönlendirme kurtarma (`LinkRefresher`, `MirrorPool`) ve Türkçe `(Başlık / Açıklama / Çözüm)` hata rehberi.
- **Akışlı checksum:** Yeniden adlandırma öncesi iptal edilebilir `MD5`, `SHA-1`, `SHA-256` ve `SHA-512` doğrulaması (uyuşmazlıkta mevcut sağlam dosya korunur).

### Kuyruk, Zamanlayıcı & Toplu İndirme
- Çoklu kuyruk yönetimi (`Genel` + özel kuyruklar, kuyruk hız limitleri, `TOP`/`UP`/`DOWN`/`BOTTOM` sıralama).
- Özgüllük sıralı kategori kuralları (ReDoS-bağışık `O(P×V)` glob eşleştirici).
- Gece yarısı taşmasını destekleyen `0 Hz` (`sleep_until`) zamanlayıcı (`ONE_TIME` / `WEEKLY`, 30 dk catch-up ve `sleep`/`hibernate`/`lock`/`shutdown` güç eylemleri).
- `[01-10]` wildcard üreteci, shell'siz `cURL` içe aktarıcı, URL listesi ekleme ve güvenli JSON liste dışa/içe aktarma (`GHSA-p4jr` filtreli).

### Tarayıcı Eklentisi & Medya
- **Çift MV3 hedefi:** Tek kaynaktan sıfır bağımlılıklı `extension/build.mjs` ile **Firefox 128+** (`webRequestBlocking` + non-blocking `filterResponseData` tee) ve **Chromium / Edge / Brave 116+** (`onDeterminingFilename` + `MAIN` world `hls-hook.js`).
- **Yakalama kalitesi:** `statusCode === 200`, `GENERIC_MIMES` koruması, `onSendHeaders` korelasyonu, `deadlineMs` ile çift indirme önleme, `Alt` bypass tuşu, `popup` arayüzü ve DOM/`srcset` toplu link toplayıcı.
- **Medya & altyazı:** Saf Rust HLS `.m3u8` / DASH `.mpd` ayrıştırıcıları (XXE engelli), WebVTT → UTF-8 BOM `.srt` dönüşümü ve isteğe bağlı (gömülmemiş, on-demand) `yt-dlp -J` / `ffmpeg concatf:` desteği.

### Güvenlik & Gizlilik
- Named Pipe yalnızca geçerli kullanıcı SID'sine (`D:(A;;GA;;;<SID>)`) açılır ve uzak istemcileri reddeder; çerçeve boyutu bellek ayrılmadan önce `4 MiB` ile sınırlandırılır.
- `mdm-native-host`, tarayıcı çağıran kimliğini `caller_allowed` ile doğrular; `ping`/`hello` yanıtları hiçbir zaman dosya yolu döndürmez.
- `Authorization` başlıkları yalnızca RAM'de tutulur; çerezler gizli sekmelerde okunmaz/yazılmaz ve normal indirme bitince veritabanından temizlenir.
- `ACCOUNT_LOCK_SITES`, `SameSite=Strict` çapraz site koruması, `sanitize_filename` (Windows ayrılmış adları, BiDi, `MAX_PATH`, traversal), `:Zone.Identifier` (Mark of the Web) ve `ExcludeClipboardContentFromMonitorProcessing` pano gizliliği etkindir.
- **DRM kırma yoktur:** `SAMPLE-AES` ve `ContentProtection` korumalı akışlar açıkça reddedilir.

---

## Mimari

```mermaid
flowchart LR
    EXT["Firefox / Chromium MV3\nextension/"] -->|"stdio (4B LE + JSON)"| NH["mdm-native-host.exe\nnative-host/ + proto/"]
    NH -->|"Named Pipe (User SID DACL)"| IPC["IPC Sunucusu\napp/src/ipc.rs"]
    NH -.->|"Kapalıysa\nCREATE_BREAKAWAY_FROM_JOB"| APP["my-download-manager.exe"]
    IPC --> QM["QueueManager\napp/src/engine/queue.rs"]
    UI["Slint 1.19.1 (winit-software)\napp/ui/app.slint"] <-->|"Delta güncelleme\n(gizliyken 0 Hz)"| QM
    QM --> ENG["İndirme Motoru & SegmentTable\napp/src/engine/"]
    ENG --> WR["mdm-writer Thread\n(64 MiB Semaphore + Sparse)"]
    ENG --> DB["SQLite (WAL, NORMAL)\napp/src/engine/persist.rs"]
```

| Klasör | İçerik |
|---|---|
| `app/` | `mdm_lib` + `my-download-manager` masaüstü uygulaması (Tokio, Reqwest, Rusqlite, Slint) |
| `proto/` | `mdm-proto` — paylaşılan IPC çerçeveleme, DTO'lar, `caller_allowed`, taşınabilir mod ve tarayıcı kaydı |
| `native-host/` | `mdm-native-host` — minimal (`serde_json` + `mdm-proto`) Native Messaging köprüsü (`static_vcruntime`) |
| `extension/` | Tek kaynak + `build.mjs` → `dist/firefox/` ve `dist/chromium/` MV3 eklentileri (`node:test`) |
| `scripts/` | PowerShell kurulum (`install-app.ps1`), taşınabilir paketleme (`portable-pack.ps1`), kaldırma ve test yardımcıları |
| `fuzz/` | Ana workspace'ten izole `cargo-fuzz` hedefleri (`file_name`, `range_header`, `ipc_frame`, `hls_playlist`, `dash_manifest`) |

---

## Kurulum

### 1. Hazır Sürüm (Önerilen — Beta)
[GitHub Releases](https://github.com/aey-dev/mdm/releases) sayfasından `mdm-portable-windows-x64.zip` dosyasını indirip çıkarın ve `my-download-manager.exe` dosyasını çalıştırın. (`portable.txt` bulunduğunda tüm ayarlar ve veritabanı `.\data\` içinde saklanır.)

### 2. Yerel Kurulum Betiği (Kullanıcı Profiline Kurulum)
```powershell
# Derlenmiş ikilileri kur + Native Messaging kaydı + masaüstü kısayolu
powershell -File scripts/install-app.ps1 -BinDir target\release

# Taşınabilir paket oluşturma
powershell -File scripts/portable-pack.ps1 -BinDir target\release

# Kaldırma (kullanıcı verilerini korumak için varsayılan olarak sorar)
powershell -File scripts/uninstall-app.ps1
```

### 3. Kaynaktan Derleme
**Gereksinimler:** Windows x64, Rust `stable` (`x86_64-pc-windows-msvc` + Visual Studio C++ Build Tools), Node.js 22+ (eklenti için).

```powershell
cargo build --workspace --release
node extension/build.mjs
```

---

## Tarayıcı Eklentisini Yükleme

- **Firefox (128+):** `about:debugging` → **Bu Firefox** → **Geçici Eklenti Yükle** → `extension/dist/firefox/manifest.json` (veya Release'teki `mdm-extension-firefox.zip`). Kimlik: `my-download-manager@local`.
- **Chrome / Edge / Brave / Chromium (116+):** `chrome://extensions` → **Geliştirici modu** → **Paketlenmemiş öğe yükle** → `extension/dist/chromium` (veya Release'teki `mdm-extension-chromium.zip` içeriği). Sabit RSA-2048 açık anahtarından türetilen kimlik: `clfbglfpfmgfdfkpkdbakicjbbhjpeen`.

---

## CLI Kullanımı

| Bayrak | Açıklama |
|---|---|
| `--background` | Pencere açmadan sistem tepsisinde başlatır |
| `--add <URL>` | Çalışan örneğe veya yeni başlatılan uygulamaya indirme ekler |
| `--headless` | Arayüz açmadan verilen `--add` indirmesini tamamlayıp çıkar |
| `--import <DOSYA.json>` | Güvenli JSON içe aktarma (`GHSA-p4jr` filtreli) |
| `--export <DOSYA.json>` | İndirme listesini JSON olarak dışa aktarma |

---

## Doğrulama ve SmartScreen Notu

Tüm release dosyaları doğrudan bu depodan **GitHub Actions** ile derlenir; UPX/packer kullanılmaz ve her sürüme `SHA256SUMS.txt` ile kriptografik build provenance attestation eklenir:

```powershell
# SHA-256 doğrulama
Get-FileHash .\mdm-portable-windows-x64.zip -Algorithm SHA256

# GitHub CLI ile derleme kaynağı doğrulama
gh attestation verify .\my-download-manager-windows-x64.exe --repo aey-dev/mdm
```

Kod imzalama sertifikası bulunmayan yeni açık kaynak Windows ikililerinde ilk çalıştırmada Windows SmartScreen uyarısı görülmesi normaldir.

---

## Geliştirme ve Katkı

Depoda çalışan geliştiriciler ve yapay zekâ ajanları için mimari, güvenlik ve bakım kuralları [AGENTS.md](AGENTS.md) dosyasında tanımlanmıştır. Değişiklik göndermeden önce aşağıdaki kontrollerin tümü geçmelidir:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --package my-download-manager --features media
node extension/build.mjs
node --test extension/tests/extension.test.mjs
```

### Durum ve Yol Haritası
- [x] M1–M3: Dinamik segment motoru, `mdm-writer` + sparse, IPC güvenliği, Firefox/Chromium MV3, GCRA hız limiti ve Slint yazılım renderer
- [x] M4–M5: Çoklu kuyruk/kategori, zamanlayıcı, checksum, `cURL`/wildcard, HLS/DASH ayrıştırıcıları ve canlı medya kablolaması
- [ ] Beta saha testleri: gerçek tarayıcı (Firefox gizli/Container, Chromium MV3) ve harici `ffmpeg`/`yt-dlp` doğrulamaları
- [ ] İleride: runtime `METHOD=AES-128` HLS segment çözümü ve isteğe bağlı imzalı güncelleme kontrolü

---

## Lisans

Copyright (C) 2026 aey-dev

Bu proje **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** lisansı ile sunulmaktadır. Ayrıntılar için [LICENSE](LICENSE) dosyasına bakın. Bu lisans, kullanılan Slint arayüz kütüphanesinin açık kaynak GPLv3 koşullarıyla uyumludur.
