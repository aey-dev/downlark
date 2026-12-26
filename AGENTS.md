# My Download Manager — Proje Kuralları (AGENTS.md)

Bu dosya, bu depoda çalışan tüm yapay zekâ ajanları ve geliştiriciler için geçerli kalıcı mimari, güvenlik, veri bütünlüğü, performans ve bakım kurallarını tanımlar.

## 1. Mimari ve Anti-Bloat Sınırları

- **Arayüz:** `egui` / `eframe` (`glow` OpenGL backend) + `egui-phosphor` + `tray-icon` / `muda` kullanılır (Sistem/Açık/Koyu tema ve isteğe bağlı Windows 11 Mica destekli). WebView2, Electron, Tauri, Node runtime veya JVM **eklenmez**.
- **Ağ & TLS:** `reqwest 0.12` + `native-tls` (Windows Schannel) kullanılır. `gzip`/`brotli` otomatik açma özellikleri, `rustls`/`aws-lc-rs`, `openssl` veya ağır HTTP sunucu crate'leri **açılmaz/eklenmez**.
- **Kalıcılık:** Tek `rusqlite 0.32` (bundled) bağlantısı, `journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000` ve versiyonlu `PRAGMA user_version` migrasyonları korunur. Chunk başına SQLite yazması veya dosya başına JSON parça deposu **yasaktır**.
- **IPC:** Tarayıcı ↔ uygulama iletişimi `mdm-native-host` ve Named Pipe (`\\.\pipe\mydownloadmanager`) üzerinden yürütülür. Boşta dinleyen yerel HTTP/TCP portu (localhost sunucusu) **açılmaz**.
- **Minimal Native Host & Proto:** `proto/` (`mdm-proto`) ve `native-host/` (`mdm-native-host`) yalnızca hafif bağımlılıklar taşır; bunlara `tokio`, `reqwest`, `rusqlite`, `egui` veya `eframe` **eklenmez**.
- **Harici Araçlar:** `ffmpeg`, `yt-dlp` veya `deno` ikilileri repoya veya release paketine **gömülmez**; yalnızca kullanıcı sisteminde veya yönetilen araç klasöründe isteğe bağlı (on-demand) çalıştırılır.

## 2. İndirme Motoru ve Veri Bütünlüğü Değişmezleri

- **`200`-vs-`206` Koruması:** Sınırlı `Range` isteğine `200 OK` dönülmesi (Segment `0` ve boyutu bilinmeyen `resume` dahil) kesinlikle reddedilir; `SeekFrom::Start(offset)` konumuna baştan gövde yazılarak dosya sessizce bozulamaz.
- **`Content-Range` ve Doğrulayıcılar:** Her `206` yanıtında başlangıç offset'i ve toplam boyut doğrulanır. UTF-8 dizgilerde sabit byte dilimleme (`s[..6]`) yerine güvenli `.get(..6)` kullanılır. `If-Range` önceliği: güçlü `ETag` → `Last-Modified` → `whole_file_md5` (`#201`); doğrulayıcı yoksa `64 KiB` `verify_overlap_64k` yapılır.
- **Yazıcı ve Bellek Bütçesi:** Tüm disk yazmaları `mdm-writer` adanmış OS thread'i, çift `File` handle (`seek_write` / `sync_data` ayrı) ve global `64 MiB` `MemoryBudget` (`Semaphore`) üzerinden yürür. `io_poisoned` durumunda yazılmamış/sync edilmemiş offset'ler asla veritabanına commit edilmez.
- **NTFS Sparse & FAT32/exFAT:** `FSCTL_SET_SPARSE` bayrağı pause/cancel sırasında **asla** temizlenmez; yalnızca tamamlanıp doğrulanan dosyada `clear_sparse_and_finish` çağrılır. FAT32/exFAT üzerinde `PartAllocation` (`512 KiB` adım / `8 MiB` flush) korunur.
- **Dosya Sahipliği & Çökme Koruması:** Parça dosyası silme işlemleri `parts::OWNERS` üzerinden denetlenir. `DeletePending` durumunda kurtarma (`.saved`) ve rename öncesi `pieces_make_up_file` + checksum kontrolü bozulmaz; checksum uyuşmazlığında mevcut sağlam dosya üzerine yazılmaz.
- **Dinamik Segmentasyon & Hız Sınırı:** `SegmentTable` içinde `start <= written <= pos <= safe_zone <= end` ve boşluksuz/örtüşmesiz `[0, total)` örtüsü korunur (`app/tests/invariants.rs`). `TailRacer`, hız sınırı açıkken **çalışmaz**. Hız sınırlayıcı görev başına değil, paylaşılan `GcraLimiter` + `u128` aritmetik ile çalışır.
- **Medya & Akış:** `media::` indirmelerinde hedef uzantı değişince mevcut `.mp4` dosyasını ezmemek için `unique_path` kullanılır; segmentler atomik `.part` → rename ile yazılır; `yt-dlp` yönlendirmesinden sonra `site::cookies_may_go` yeniden uygulanır; `media_hints` temizliği `notify_on_complete` ayarına bağlanmaz.
- **Async / Kilit Disiplini:** `parking_lot::MutexGuard` hiçbir `.await` noktası boyunca tutulmaz; SQLite ve bloklayıcı dosya I/O işlemleri `spawn_blocking` veya `mdm-writer` kanalında çalışır.

## 3. Güvenlik, Gizlilik ve Yasal Kurallar

- **Public Repo Hijyeni:** Repoya kişisel dosya yolları (`C:\Users\...`), kullanıcı adları, kişisel e-postalar, özel IP adresleri, API token'ları, özel anahtarlar (private key) veya makineye özel dosyalar (`.cargo/config.toml`, `.cursor/`, `.agent/`) **eklenmez**.
- **Lisans & Telif:** Proje **`GPL-3.0-or-later`** lisanslıdır. Üçüncü taraf kaynak kodları birebir kopyalanmaz; resmi `LICENSE` metni değiştirilmez.
- **DRM ve İstismar Yasağı:** `SAMPLE-AES` / `ContentProtection` gibi DRM korumalarını kıran veya atlatan kod **yazılmaz**; bu akışlar açıkça reddedilir.
- **IPC Güvenliği:** Named Pipe yalnızca geçerli kullanıcı SID'sine (`D:(A;;GA;;;<SID>)`) açılır ve uzak istemcileri reddeder (`PIPE_REJECT_REMOTE_CLIENTS`). Çerçeve boyutu bellek ayrılmadan önce `MAX_IPC_FRAME = 4 MiB` ile sınırlandırılır. `ping`/`hello` yanıtları hiçbir zaman dosya yolu veya `data_dir` döndürmez. `mdm-native-host` gelen çağrıları `caller_allowed` ile doğrular.
- **Kimlik Bilgisi ve Çerezler:** `Authorization` başlıkları yalnızca RAM'de tutulur (`SensitiveHeaders`), diske yazılmaz. Gizli sekmelerde normal çerez deposuna düşülmez; normal indirme tamamlandığında/iptal edildiğinde `cookies` sütunu temizlenir. `ACCOUNT_LOCK_SITES`, `SameSite=Strict` çapraz site koruması ve `GHSA-p4jr` JSON içe aktarma filtresi (özel komut ve araç yollarını soyma) korunur.
- **Dosya Adı ve Shell Güvenliği:** `sanitize_filename` (Windows ayrılmış adları `CON..LPT9`, BiDi karakterleri, `MAX_PATH`/200 sınırları, `file_name_stays_inside`) ve `:Zone.Identifier` (Mark of the Web) ADS yazımı atlanmaz. Harici komutlarda `cmd /c` veya `powershell` shell sarmalayıcısı yerine doğrudan `Command::new(exe).args(...)` kullanılır. `yt-dlp` çağrılarında URL'den önce `--` zorunludur.

## 4. `egui` / `eframe` ve UI Disiplini

- **Gizli/Küçültülmüş Pencere:** Pencere kapatıldığında `ViewportCommand::CancelClose` + Win32 `SW_HIDE` ile tepsiye gizlenir; gizliyken/küçültülmüşken `request_repaint()` çağrılmaz, SQLite okunmaz ve `0%` boşta CPU korunur. Tray tooltip yalnızca `active_summary()` üzerinden adanmış `mdm-tray` thread'inde en fazla 1 Hz ve metin değiştiğinde güncellenir.
- **Hafif Çizim & Boşta Tasarrufu:** Boşta 60 FPS sürekli çizim döngüsü **açılmaz**; zamanlı `request_repaint_after` yalnızca aktif indirme, güç geri sayımı veya toast bildirimi varken planlanır. Windows 10'da Mica desteklenmiyorsa opak yüzeyler çizilir. Tarayıcı eklentisi popup'ında `backdrop-filter` veya ağır bulanıklık kullanılmaz (RTX VSR/HDR koruması `#369`).
- **UI Thread:** `eframe::App::ui` içinde ağ, SQLite ağır yazmaları, dosya seçici (`rfd`) veya bloklayıcı dosya I/O yapılmaz; tüm işlemler async runtime'a veya arka plan thread'ine gönderilip `mpsc` kanalıyla sonuç döndürülür.

## 5. Eklenti ve Protokol Eşgüdümü

- `mdm_proto::CHROMIUM_EXTENSION_ID`, `extension/build.mjs` içindeki sabit RSA-2048 açık anahtarı ve `scripts/*.ps1` içindeki eklenti kimlikleri her zaman birebir eşleşmelidir. Private key asla depoya eklenmez.
- `extension/src/**` altında yapılan her değişiklikten sonra `node extension/build.mjs` çalıştırılarak `extension/dist/firefox`, `extension/dist/chromium` ve kök Firefox aynası güncel tutulur; ardından `node --test extension/tests/extension.test.mjs` geçirilmelidir.

## 6. Derleme, Doğrulama, Release ve Disk Bakımı

- **Zorunlu Doğrulama Kapısı:** Anlamlı her değişiklikten sonra aşağıdaki kontroller yeşil olmalıdır:
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `cargo test --package my-download-manager --features media`
  - `node extension/build.mjs && node --test extension/tests/extension.test.mjs` (eklenti etkilendiyse)
- **`target/` ve Disk Kuralları:** `target/`, `app/target/`, `native-host/target/`, `proto/target/` ve `fuzz/target/` klasörleri taranmaz/indekslenmez. Kullanıcı onayı olmadan `cargo clean` çalıştırılmaz; büyük derleme/test turlarından sonra hatırlatılır.
- **Release ve SmartScreen Hijyeni:** Release ikilileri UPX veya packer ile sıkıştırılmaz. Yayınlar `v*` tag'i ile `.github/workflows/release.yml` üzerinden GitHub Actions'ta derlenir (`SHA256SUMS.txt` + `attest-build-provenance` ile). Yerel geliştirme/kurulum testleri için `scripts/install-app.ps1 -BinDir target\release` kullanılır; `.exe` dosyaları git geçmişine commit edilmez.

## 7. Commit, Push ve Release Protokolü

- **Commit/Push Öncesi Zorunlu Güvenlik Kontrolü:** Her `git commit` ve `git push` işleminden **önce** istisnasız:
  1. `git status` ve `git diff --cached` incelenir; gereksiz, geçici veya makineye özel dosya eklenmediği doğrulanır.
  2. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/security-check.ps1` çalıştırılır (staged dosyaları, yasaklı yolları, kişisel yol/e-posta/özel IP/token/private key desenlerini ve `user.email`'in `@users.noreply.github.com` olmasını denetler). Herhangi bir ihlal varsa commit/push **yapılmaz**.
  3. Commit mesajı kısa, anlaşılır ve Conventional Commits biçiminde tutulur (`<= 60` karakter başlık; ör. `fix: handle utf-8 boundary in Content-Range`).
- **Release Akışı ("release yapalım"):**
  1. Tüm değişikliklerin zorunlu doğrulama kapısından (Bölüm 6) ve `scripts/security-check.ps1 -All` denetiminden geçtiğinden ve `main` dalına push edildiğinden emin olunur.
  2. Son tag'den (`git log <last-tag>..HEAD`) düzenli, kategorize edilmiş (Eklenenler / Düzeltilenler / Güvenlik) Türkçe-anlaşılır güncelleme notları hazırlanır.
  3. Beta sürecindeyken pre-release tag'i kullanılır (ör. `v0.1.0-beta.1`; içinde `-` olan tag'ler `.github/workflows/release.yml` tarafından otomatik `Pre-release` işaretlenir). Kararlı sürümde düz `vX.Y.Z` kullanılır.
  4. Annotated tag oluşturulup (`git tag -a vX.Y.Z-beta.N -m "..."`) push edilerek (`git push origin vX.Y.Z-beta.N`) GitHub Actions release hattı (`SHA256SUMS.txt` + `attest-build-provenance`) tetiklenir.
