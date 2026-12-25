# My Download Manager

Windows için hafif, düşük bellek tüketimli, parçalı indirme yöneticisi. Arayüz Slint (`1.19.1`, `winit-software`) ile çizilir; WebView2, Node veya yerleşik bir web sunucusu kullanılmaz.

## Mimari

- **`app/` (`mdm_lib`, `my-download-manager`)**: Tokio tabanlı çok parçalı indirme motoru, `native-tls` HTTP/SOCKS istemcisi, `rusqlite` (WAL) kalıcılık katmanı ve düz karanlık temalı Slint arayüzü.
- **`proto/` (`mdm-proto`)**: Named Pipe ve Native Messaging için ortak çerçeveleme, DTO'lar, çağıran doğrulama (`caller_allowed`), taşınabilir mod (`portable.txt`) ve çoklu tarayıcı kayıt yardımcıları.
- **`native-host/` (`mdm-native-host`)**: Tarayıcı eklentisi ile masaüstü uygulaması arasında mesaj başına iş parçacıklı Named Pipe köprüsü (`static_vcruntime`).
- **`extension/`**: Sıfır harici bağımlılıklı, çift hedefli Firefox MV3 (`dist/firefox`) ve Chromium MV3 (`dist/chromium`) tarayıcı eklentisi (`extension/build.mjs`, `node:test`).

## Temel Özellikler (M1–M5)

- **M1 — Güvenilir İndirme Çekirdeği**: Dinamik segment tablosu (`SafeZone`, komşu devralma, kuyruk yarışı), birleştirici yazıcı (`MemoryBudget`, NTFS sparse + FAT32/exFAT, `:Zone.Identifier`), tek-RTT probe (`bytes=0-255`), `0` bayt desteği, `200-on-resume` ve `64 KiB` örtüşme doğrulama korumaları, zorunlu `gzip` açma, web sayfası / tarayıcı doğrulaması tespiti.
- **M2 — Dayanıklılık & Hata Kurtarma**: Okuma zaman aşımı, ilerleme sıfırlamalı yeniden deneme, `429`/`503`/`403` + `Retry-After` ile ana makine bağlantı sınırları (`HostLimits`), süresi dolan yönlendirmeler için otomatik ve elle link yenileme (`LinkRefresher`, `MirrorPool`), Türkçe çözüm önerili hata rehberi.
- **M3 — Performans & Doğrulama**: Tüm indirmeler arasında paylaşılan GCRA hız sınırlayıcı (canlı hız artışında anında uyanma), yeniden adlandırma öncesi akışlı `MD5`/`SHA-1`/`SHA-256`/`SHA-512` doğrulama, engellemesiz `enqueue_fast`, Windows'ta yarışsız iptal/silme (`H-1`).
- **M4 — Kuyruk, Zamanlayıcı & Toplu İndirme**: Çoklu kuyruk ve öncelik sıralaması, özgüllük sıralı kategori kuralları (ReDoS korumalı glob), gece yarısı taşmasını destekleyen 0 Hz zamanlayıcı (`sleep`/`hibernate`/`lock`/`shutdown` geri sayımı), güvenli `[01-10]` wildcard ve shell'siz cURL içe aktarıcı, güvenli JSON dışa/içe aktarma.
- **M5 — Medya & Tarayıcı Yakalama**: Saf Rust HLS `.m3u8` / DASH `.mpd` ayrıştırıcıları (XXE engelli), WebVTT → UTF-8 BOM `.srt` dönüşümü, isteğe bağlı `yt-dlp`/`ffmpeg` entegrasyonu (`media` özelliği), Firefox MV3 (`webRequestBlocking` + non-blocking `filterResponseData` tee) ve Chromium MV3 (`onDeterminingFilename` + `MAIN` world `hls-hook.js`), `ACCOUNT_LOCK_SITES`, katı gizli sekme çerez izolasyonu, `SameSite=Strict` çapraz site koruması ve tamamlanınca çerez temizleme.

## Derleme ve Test

```powershell
# Rust çalışma alanı (MSVC vcvars64 ortamında)
cargo build --workspace --release --offline
cargo test --workspace --offline

# Tarayıcı eklentisi (Node.js)
node extension/build.mjs
node --test extension/tests/extension.test.mjs
```

## Kurulum ve Taşınabilir Mod

```powershell
# Kurulum (Native Messaging manifest + HKCU kayıtları + masaüstü kısayolu)
powershell -File scripts/install-app.ps1

# Taşınabilir paket oluşturma (portable.txt + data/ + extension/dist/)
powershell -File scripts/portable-pack.ps1

# Kaldırma (kullanıcı verilerini korumak için varsayılan olarak sorar)
powershell -File scripts/uninstall-app.ps1
```

## CLI Bayrakları

- `--background`: Uygulamayı pencere açmadan sistem tepsisinde başlatır.
- `--add <URL>`: Çalışan örneğe veya yeni başlatılan uygulamaya indirme ekler.
- `--headless`: Arayüz açmadan verilen `--add` indirmesini tamamlayıp çıkar.
- `--import <DOSYA.json>` / `--export <DOSYA.json>`: Güvenli liste içe/dışa aktarma.

## Tarayıcı Eklentisini Yükleme

- **Firefox (128+)**: `about:debugging` → **Bu Firefox** → **Geçici Eklenti Yükle** → `extension/dist/firefox/manifest.json` (veya kök `extension/manifest.json`). Eklenti kimliği: `my-download-manager@local`.
- **Chromium / Edge / Brave (116+)**: `chrome://extensions` → **Geliştirici modu** → **Paketlenmemiş öğe yükle** → `extension/dist/chromium`. Sabit RSA-2048 açık anahtarından türetilen kimlik: `clfbglfpfmgfdfkpkdbakicjbbhjpeen`.

## Güvenlik Modeli

- Named Pipe yalnızca geçerli kullanıcı SID'sine (`D:(A;;GA;;;<SID>)`) açıktır ve uzak istemcileri reddeder; gelen/giden çerçeve boyutları bellek ayırmadan önce sınırlandırılır (`MAX_IPC_FRAME = 4 MiB`).
- `mdm-native-host`, tarayıcının ilettiği eklenti kimliği/kökenini `caller_allowed` ile doğrular; `ping`/`hello` yanıtları hiçbir zaman dosya yolu veya `data_dir` içermez.
- `Authorization` başlıkları yalnızca RAM'de tutulur; çerezler gizli sekmelerde diske yazılmaz ve normal indirmeler tamamlandığında veritabanından temizlenir.
- `sanitize_filename`, Windows ayrılmış adlarını (`CON`..`LPT9`), sürücü öneklerini, BiDi geçersiz kılma karakterlerini ve yol geçişlerini temizler; JSON içe aktarmada özel komut/araç yolları soyulur (`GHSA-p4jr`).
- `ACCOUNT_LOCK_SITES` üzerindeki indirmelerde çerez okunmaz ve ön-sorgulama yapılmaz; `SameSite=Strict` çerezler çapraz site indirmelere eklenmez.

## Lisans

Copyright (C) 2026 aey-dev

Bu proje **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** lisansı ile sunulmaktadır. Ayrıntılar için [LICENSE](LICENSE) dosyasına bakın. Bu lisans, kullanılan Slint arayüz kütüphanesinin açık kaynak GPLv3 lisans koşullarıyla uyumludur.
