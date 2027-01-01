# Downlark — Proje Kuralları (AGENTS.md)

Bu dosya, bu depoda çalışan tüm yapay zekâ ajanları ve geliştiriciler için geçerli kalıcı mimari, güvenlik, veri bütünlüğü, performans ve bakım kurallarını tanımlar.

## 1. Mimari ve Anti-Bloat Sınırları

- **Arayüz:** `egui` / `eframe` (`glow` OpenGL backend) + `egui-phosphor` + `tray-icon` / `muda` + sıfır bağımlılıklı çift dil (`app/src/i18n.rs`: Sistem / Türkçe / English) kullanılır (Sistem/Açık/Koyu tema ve isteğe bağlı Windows 11 Mica destekli). WebView2, Electron, Tauri, Node runtime veya JVM **eklenmez**.
- **Ağ & TLS:** `reqwest 0.12` + `native-tls` (Windows Schannel) ve boş `proxy_url` durumunda Windows sistem/ortam proxy uyumluluğu kullanılır. `gzip`/`brotli` otomatik açma özellikleri, `rustls`/`aws-lc-rs`, `openssl` veya ağır HTTP sunucu crate'leri **açılmaz/eklenmez**.
- **Kalıcılık:** Tek `rusqlite 0.32` (bundled) bağlantısı, `journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000` ve versiyonlu `PRAGMA user_version = 5` migrasyonları korunur. Chunk başına SQLite yazması veya dosya başına JSON parça deposu **yasaktır**.
- **IPC:** Tarayıcı ↔ uygulama iletişimi `mdm-native-host` ve Named Pipe (`\\.\pipe\mydownloadmanager`) üzerinden yürütülür. Boşta dinleyen yerel HTTP/TCP portu (localhost sunucusu) **açılmaz**.
- **Minimal Native Host & Proto:** `proto/` (`mdm-proto`) ve `native-host/` (`mdm-native-host`) yalnızca hafif bağımlılıklar taşır (`static_vcruntime` ile); bunlara `tokio`, `reqwest`, `rusqlite`, `egui` veya `eframe` **eklenmez**.
- **Harici Araçlar:** `ffmpeg`, `yt-dlp` veya `deno` ikilileri repoya veya release paketine **gömülmez**; yalnızca kullanıcı sisteminde veya yönetilen araç klasöründe isteğe bağlı (on-demand) çalıştırılır.

## 2. İndirme Motoru ve Veri Bütünlüğü Değişmezleri

- **`200`-vs-`206` Koruması:** Sınırlı `Range` isteğine `200 OK` dönülmesi (Segment `0` ve boyutu bilinmeyen `resume` dahil) kesinlikle reddedilir; `SeekFrom::Start(offset)` konumuna baştan gövde yazılarak dosya sessizce bozulamaz.
- **`Content-Range` ve Doğrulayıcılar:** Her `206` yanıtında başlangıç offset'i ve toplam boyut doğrulanır. UTF-8 dizgilerde sabit byte dilimleme (`s[..6]`) yerine güvenli `.get(..6)` kullanılır. `If-Range` önceliği: güçlü `ETag` → `Last-Modified` → kanonik küçük harf hex `whole_file_md5` (`#201`); doğrulayıcı yoksa `64 KiB` `verify_overlap_64k` yapılır.
- **Yazıcı ve Bellek Bütçesi:** Tüm disk yazmaları `mdm-writer` adanmış OS thread'i, çift `File` handle (`seek_write` / `sync_data` ayrı) ve global `64 MiB` `MemoryBudget` (`Semaphore`, kısmi küçültmede `permit.split(take)`) üzerinden yürür. `io_poisoned` durumunda yazılmamış/sync edilmemiş offset'ler asla veritabanına commit edilmez.
- **NTFS Sparse & FAT32/exFAT:** `FSCTL_SET_SPARSE` bayrağı pause/cancel sırasında **asla** temizlenmez; yalnızca tamamlanıp doğrulanan dosyada `clear_sparse_and_finish` çağrılır. FAT32/exFAT üzerinde `PartAllocation` (`512 KiB` adım / `8 MiB` flush) korunur.
- **Dosya Sahipliği & Çökme Koruması:** Parça dosyası silme işlemleri `parts::OWNERS` üzerinden denetlenir. `QueueManager::remove()` tamamlanmış dosyayı diskte korur; kalıcı silme yalnızca `delete_from_disk()` ile yapılır. `DeletePending` durumunda kurtarma (`.saved`) ve rename öncesi `pieces_make_up_file` + checksum kontrolü bozulmaz; checksum uyuşmazlığında mevcut sağlam dosya üzerine yazılmaz.
- **Dinamik Segmentasyon & Hız Sınırı:** `SegmentTable` içinde `start <= written <= pos <= safe_zone <= end` ve boşluksuz/örtüşmesiz `[0, total)` örtüsü korunur (`app/tests/invariants.rs`). `TailRacer`, hız sınırı açıkken **çalışmaz**. Hız sınırlayıcı görev başına değil, paylaşılan `GcraLimiter` (+ indirme başına opsiyonel limit) ve `u128` aritmetik ile çalışır.
- **Medya & Akış:** `media::` indirmelerinde HLS `METHOD=AES-128` çözümleme yalnızca **Windows CNG** (`decrypt_aes128_cbc_pkcs7`) ile yapılır (harici kripto crate eklenmez); DASH süre tabanlı `<SegmentTemplate>` ve `<SegmentBase>` desteklenir; hedef uzantı değişince mevcut `.mp4` dosyasını ezmemek için `unique_path` kullanılır; segmentler atomik `.part` → rename ile yazılır; `yt-dlp` yönlendirmesinden sonra `site::cookies_may_go` yeniden uygulanır; `media_hints` temizliği `notify_on_complete` ayarına bağlanmaz.
- **Async / Kilit Disiplini:** `parking_lot::MutexGuard` hiçbir `.await` noktası boyunca tutulmaz; SQLite ve bloklayıcı dosya I/O işlemleri `spawn_blocking` veya `mdm-writer` kanalında çalışır.

## 3. Güvenlik, Gizlilik ve Yasal Kurallar

- **Public Repo Hijyeni:** Repoya kişisel dosya yolları (`C:\Users\...`), kullanıcı adları, kişisel e-postalar, özel IP adresleri, API token'ları, özel anahtarlar (private key) veya makineye özel dosyalar (`.cargo/config.toml`, `.cursor/`, `.agent/`) **eklenmez**.
- **Lisans & Telif:** Proje **`GPL-3.0-or-later`** lisanslıdır. Üçüncü taraf kaynak kodları birebir kopyalanmaz; resmi `LICENSE` metni değiştirilmez.
- **DRM ve İstismar Yasağı:** `SAMPLE-AES` / `ContentProtection` gibi DRM korumalarını kıran veya atlatan kod **yazılmaz**; bu akışlar açıkça reddedilir.
- **IPC Güvenliği:** Named Pipe yalnızca geçerli kullanıcı SID'sine (`D:(A;;GA;;;<SID>)`) açılır ve uzak istemcileri reddeder (`PIPE_REJECT_REMOTE_CLIENTS`). Çerçeve boyutu bellek ayrılmadan önce `MAX_IPC_FRAME = 4 MiB` ile sınırlandırılır. `ping`/`hello` yanıtları hiçbir zaman dosya yolu veya `data_dir` döndürmez. `mdm-native-host` gelen çağrıları `caller_allowed` ile doğrular.
- **Kimlik Bilgisi ve Çerezler:** `Authorization` başlıkları ve HTTP 401/407 kimlik bilgileri yalnızca RAM'de tutulur (`SensitiveHeaders`), diske yazılmaz. SQLite'ta kalıcı çerezler ve `proxy_url` kimlik bilgileri **Windows DPAPI** (`dpapi:`) ile korunur; dışa aktarmada maskelenir (`redact_proxy_url_credentials`). Çapraz kaynak yönlendirmelerde `Cookie` ve `Authorization` temizlenir. Gizli sekmelerde normal çerez deposuna düşülmez; normal indirme tamamlandığında/iptal edildiğinde `cookies` sütunu temizlenir. `ACCOUNT_LOCK_SITES`, `SameSite=Strict` çapraz site koruması ve `GHSA-p4jr` JSON içe aktarma filtresi (özel komut ve araç yollarını soyma) korunur.
- **Dosya Adı ve Shell Güvenliği:** `sanitize_filename` (Windows ayrılmış adları `CON..LPT9`, BiDi karakterleri, `MAX_PATH`/200 sınırları, `file_name_stays_inside`) ve `:Zone.Identifier` (Mark of the Web) ADS yazımı atlanmaz. Harici komutlarda `cmd /c` veya `powershell` shell sarmalayıcısı yerine doğrudan `Command::new(exe).args(...)` kullanılır. `yt-dlp` çağrılarında URL'den önce `--` zorunludur.

## 4. `egui` / `eframe` ve UI Disiplini

- **Gizli/Küçültülmüş Pencere:** Pencere kapatıldığında `ViewportCommand::CancelClose` + Win32 `SW_HIDE` ile tepsiye gizlenir; gizliyken/küçültülmüşken `request_repaint()` çağrılmaz, SQLite okunmaz ve `0%` boşta CPU korunur. Tray tooltip yalnızca `active_summary()` üzerinden adanmış `mdm-tray` thread'inde en fazla 1 Hz ve metin değiştiğinde güncellenir; tepsi aksiyonları gizli 0 Hz modunda doğrudan `QueueManager` üzerinde çalışır ve simge Windows görev çubuğu temasına (`is_taskbar_light_theme`) uyum sağlar.
- **Hafif Çizim & Boşta Tasarrufu:** Boşta 60 FPS sürekli çizim döngüsü **açılmaz**; zamanlı `request_repaint_after` yalnızca aktif indirme, güç geri sayımı veya toast bildirimi varken planlanır. `ITaskbarList3` görev çubuğu ilerleme/hata/duraklatma durumu ve `window_state_json` kalıcılığı korunur; indirme listesi `ScrollArea::show_rows` ile sanallaştırılır. Windows 10'da Mica desteklenmiyorsa opak yüzeyler çizilir. Tarayıcı eklentisi popup'ında **`backdrop-filter:` veya `filter:`** kesinlikle kullanılmaz (RTX VSR/HDR koruması `#369`).
- **UI Thread:** `eframe::App::ui` içinde ağ, SQLite ağır yazmaları, dosya seçici (`rfd`) veya bloklayıcı dosya I/O yapılmaz; tüm işlemler async runtime'a veya arka plan thread'ine gönderilip `mpsc` kanalıyla sonuç döndürülür.

## 5. Eklenti ve Protokol Eşgüdümü

- Görünen ad **Downlark**'tır; iç kimlikler (exe/crate adları, veri ve kurulum klasörleri, registry anahtarları, host/pipe adı, eklenti kimlikleri) uyumluluk için eski adla kalır.
- `mdm_proto::CHROMIUM_EXTENSION_ID`, `extension/build.mjs` içindeki sabit RSA-2048 açık anahtarı ve `scripts/*.ps1` içindeki eklenti kimlikleri her zaman birebir eşleşmelidir. Private key asla depoya eklenmez.
- Firefox eklenti kimliği `my-download-manager@aey-dev.github.io` olarak sabitlenir (`mdm_proto::FIREFOX_EXTENSION_IDS` eski `my-download-manager@local` kimliğini de kabul eder); `data_collection_permissions.required = ["none"]` korunur.
- `extension/src/**` altında yapılan her değişiklikten sonra `node extension/build.mjs` (CRLF → LF normalizasyonlu, dinamik `Cargo.toml` sürüm okumalı) çalıştırılarak `extension/dist/firefox`, `extension/dist/mdm-extension-firefox.xpi`, `extension/dist/chromium` (`key` ile), `extension/dist/chromium-store` (`key` olmadan) ve kök Firefox aynası güncel tutulur; ardından `node --test extension/tests/extension.test.mjs` geçirilmelidir.
- **Sürüm Senkronizasyonu (Zorunlu — CI #9 Dersi):** `Cargo.toml` içindeki `[workspace.package].version` her değiştirildiğinde `extension/src/shared/constants.js` içindeki `EXTENSION_VERSION` değeri de **birebir aynı** sürüme güncellenmeli ve `node extension/build.mjs` yeniden çalıştırılmalıdır. Aksi halde `release.yml` dinamik okuduğu için geçse bile `.github/workflows/ci.yml` (`Verify workspace and extension version sync`) ve `extension/build.mjs` fail verir.
- **AMO Unlisted Otomatik İmzalama:** `WEB_EXT_API_KEY` ve `WEB_EXT_API_SECRET` **yalnızca GitHub Repository Secrets** içinde tutulur; asla repoya veya sohbete yazılmaz. AMO aynı sürüm numarasını (`version`) yalnızca **bir kez** imzalar; her yeni imzalı release için sürüm artırılmalıdır.

## 6. Derleme, Doğrulama, Release ve Disk Bakımı

- **Zorunlu Doğrulama Kapısı:** Anlamlı her değişiklikten sonra aşağıdaki kontroller yeşil olmalıdır:
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo clippy --workspace --all-targets --features media -- -D warnings`
  - `cargo test --workspace` (yerel ortamda `HTTP_PROXY`/`HTTPS_PROXY` loopback test sunucusunu yakalıyorsa `NO_PROXY=127.0.0.1,localhost,::1` ile çalıştırılır)
  - `cargo test --package my-download-manager --features media`
  - `node extension/build.mjs && node --test extension/tests/extension.test.mjs` (eklenti etkilendiyse)
  - PowerShell betiklerinde (`scripts/*.ps1`, `.github/workflows/*.yml`) çok satırlı regex için **`(?m)`** zorunludur; tüm `scripts/*.ps1` AST sözdizimi kontrolünden geçmelidir.
- **`target/` ve Disk Kuralları:** `target/`, `app/target/`, `native-host/target/`, `proto/target/` ve `fuzz/target/` klasörleri taranmaz/indekslenmez. Kullanıcı onayı olmadan `cargo clean` çalıştırılmaz; büyük derleme/test turlarından sonra hatırlatılır.
- **Release ve SmartScreen Hijyeni:** Release ikilileri UPX veya packer ile sıkıştırılmaz. Yayınlar `v*` tag'i ile `.github/workflows/release.yml` üzerinden GitHub Actions'ta derlenir (`SHA256SUMS.txt` + `attest-build-provenance` ile). Kullanıcı kurulumu `installer/downlark.iss` (Inno Setup, yönetici izni istemez) ile Actions'ta derlenir; varlık adları `Downlark-Setup-x64.exe`, `Downlark-Portable-x64.zip`, `Downlark-Update-x64.zip` (yalnızca uygulama içi güncelleyici), `Downlark-Extension-Firefox-signed.xpi`, `Downlark-Extension-Chromium.zip` ve `SHA256SUMS.txt`'tir; eski güncelleyiciler bu adları içeriklerine göre seçtiğinden adlar değiştirilmeden önce `app/src/updater.rs` kontrol edilir. Mağaza paketi release'e eklenmez, `store-package` workflow çıktısıdır. Yerel geliştirme/kurulum testleri için `scripts/install-app.ps1 -BinDir target\release` kullanılır; `.exe` dosyaları git geçmişine commit edilmez.

## 7. Commit, Push ve Release Protokolü

- **Commit/Push Öncesi Zorunlu Güvenlik Kontrolü:** Her `git commit` ve `git push` işleminden **önce** istisnasız:
  1. `git status` ve `git diff --cached` incelenir; gereksiz, geçici veya makineye özel dosya eklenmediği doğrulanır. Sürüm değiştiyse `Cargo.toml` `[workspace.package].version` == `extension/src/shared/constants.js` `EXTENSION_VERSION` ve `node extension/build.mjs` çıktılarının güncel (drift-free) olduğu kontrol edilir.
  2. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/security-check.ps1` çalıştırılır (staged dosyaları, yasaklı yolları, kişisel yol/e-posta/özel IP/token/private key desenlerini ve `user.email`'in `@users.noreply.github.com` olmasını denetler). Herhangi bir ihlal varsa commit/push **yapılmaz**.
  3. Commit mesajı kısa, anlaşılır ve Conventional Commits biçiminde tutulur (`<= 60` karakter başlık; ör. `fix: handle utf-8 boundary in Content-Range`).
- **Release Akışı ("release yapalım"):**
  1. Tüm değişikliklerin zorunlu doğrulama kapısından (Bölüm 6), sürüm senkronizasyonundan (`Cargo.toml` == `extension/src/shared/constants.js` `EXTENSION_VERSION` + `node extension/build.mjs`) ve `scripts/security-check.ps1 -All` denetiminden geçtiğinden ve `main` dalına push edildiğinden emin olunur.
  2. Son tag'den (`git log <last-tag>..HEAD`) düzenli, kategorize edilmiş (**İngilizce**: `Added` / `Fixed` / `Security`) güncelleme notları hazırlanır; "hangi dosya" tablosunu `release.yml` eklediği için notlara indirme listesi yazılmaz (repo dili İngilizce olduğu için release notları da İngilizce tutulur).
  3. Beta sürecinde sürüm adı içinde `-beta` kullanılır (ör. `v0.3.0-beta`), ancak GitHub Release **`Pre-release` olarak işaretlenmez** (`Latest` olarak ana sayfada görünmesi için `.github/workflows/release.yml` varsayılanı `is_pre="false"`). Kararlı sürümde düz `vX.Y.Z` kullanılır.
  4. Annotated tag oluşturulup (`git tag -a vX.Y.Z-beta.N -m "..."`) push edilerek (`git push origin vX.Y.Z-beta.N`) GitHub Actions release hattı (`SHA256SUMS.txt` + `attest-build-provenance` + AMO imzalı `.xpi`) tetiklenir.

## 8. Güncel Durum (`v0.5.0-beta`) ve İleriye Dönük Kurallar

- **Son durum (`v0.3.6-beta`):**
  - Masaüstü: Çift dil (`TR / EN`), tam Türkçe/Unicode dosya adı onarımı (`windows-1254`/`iso-8859-9`/mojibake/`PYTHONUTF8=1`), ayrı **Klasörler & Kategoriler** sekmesi, ortalanmış arama çubuğu, ana pencereyi kaldırmadan açılan IDM tarzı küçük **İndirme Yakalandı** ikincil native penceresi (`show_viewport_immediate`), `ITaskbarList3`, adaptif tepsi simgesi, `window_state_json`, sanallaştırılmış liste, gelişmiş Inspector, Zamanlayıcı v2, **Akıllı Eklenti Merkezi** (Firefox `.xpi` + Chromium yerinde güncelleme), sadeleştirilmiş **Araçlar & Veri** kartları + tek tıkla yönetilen `yt-dlp`/`ffmpeg`/`deno` kurulumu, **SemVer** + `SHA256SUMS.txt` doğrulamalı **uygulama içi otomatik güncelleyici** (`app/src/updater.rs`).
  - Motor & Güvenlik: SQLite v5, Windows DPAPI (çerez + `proxy_url`), loopback proxy muafiyeti (`127.0.0.1`/`localhost`/`::1`), HTTP 401/407 Basic/Digest Auth, `remove()` vs `delete_from_disk()`, bounded `200`-vs-`206` koruması, HLS `METHOD=AES-128` (Windows CNG), DASH süre tabanlı `<SegmentTemplate>` / `<SegmentBase>`, `yt-dlp` muxing + Deno + `--proxy`, kalite seçici modalı, güncelleyici/araç indirmelerinde resmi GitHub HTTPS köken kısıtlaması (`is_trusted_github_asset_url`) ve SHA-256 doğrulama, saf Rust ZIP çıkarıcı (Zip-Slip & boyut sınırlı).
  - Eklenti & CI: 4 sekmeli popup, `contextMenus`, medya rozeti, `storage.session`, `repairMojibake` + percent-decode onarımı, YouTube/Vimeo/Twitch/Dailymotion sayfa videosu algılama (`recordPageVideo`), kapalı Shadow DOM **video üstü hover indirme butonu** (`video-overlay.js`, sıfır `backdrop-filter`/`filter` RTX VSR/HDR uyumlu, site bazlı/global kapatılabilir), 42 Node testi yeşil.
  - `v0.3.6-beta`: `yt-dlp` video/ses akışları `ytdlp_stream.rs` ile kaldığı yerden sürer (`.part` + `.part.meta`, `Range`/`If-Range`, `200` asla eklenmez) ve toplam boyut birleşik gösterilir; güncelleyici çalışan `mdm-native-host.exe`'yi yeniden adlandırarak değiştirir, hata olursa geri alır, `apply-update.ps1` UTF-8 BOM ile yazılır; Firefox için yalnızca `-signed.xpi` seçilir; dar pencerede başlık araçları alt satıra iner.
  - `v0.4.2-beta`: `setup.exe`, sade release varlıkları, ek Chromium kimliklerinin native host'ta geçerli olması, mağaza paketinde video üstü düğmenin kaldırılması.
  - `v0.4.3-beta`: `eframe` `clipboard` özelliği açıldı (gerçek Windows panosu; kapatılmaz), Yeni İndirme penceresi yenilendi, modal açıkken arkadaki satırlar fareye tepki vermez.
  - `v0.5.0-beta`: simge rayı + sayfalar (İndirmeler, Zamanlayıcı, Eklenti, Güncellemeler, Ayarlar); ortak ölçüler `ui/theme.rs`, geçişler `ui/motion.rs` (animasyon paketi yok, azaltılmış hareket desteklenir, hareket bitince çizim durur); güncelleme akışı tek `UpdateState` üzerinden, otomatik denetim varsayılan kapalı ve onaysız indirme yok; ayarlar geçerli olunca hemen kaydedilir (`ui/settings_model.rs`); `ping` içinde isteğe bağlı `browser` alanı; eklentide ayrı `options` sayfası; arayüz testleri `ui/ui_tests.rs` (`egui_kittest`, yalnız dev-dependency; testler gerçek kayıt defterine ve kullanıcı verisine dokunmaz).
- **İlerisi için yapılacaklar:**
  - `release.yml` içindeki AMO `web-ext sign` adımına (ilk manuel inceleme sonrası timeout riski varsa) dayanıklılık/uyarı stratejisi eklemek.
  - Gerçek ortam beta saha testleri: Firefox (imzalı `.xpi`, Private / Containers), Chromium MV3, YouTube hover rozeti ve tek tık `ffmpeg` / `yt-dlp` / `deno` kurulumu.
  - Planlanan özellikler: `MirrorPool` arayüzü, `mdm://` protokol işleyicisi, isteğe bağlı Edge Add-ons (ücretsiz) / Chrome Web Store / AMO Listed yayını.
- **Kesinlikle yapılmayacaklar:**
  - WebView2, Electron, Tauri, OpenSSL, `rustls`/`aws-lc-rs`, boşta TCP/HTTP sunucusu veya `backdrop-filter:`/`filter:` (eklenti popup CSS) **eklenmez**.
  - DRM (`SAMPLE-AES*`, `ContentProtection`) kıran/atlatan kod **yazılmaz**.
  - `WEB_EXT_API_KEY`, `WEB_EXT_API_SECRET`, özel anahtarlar, `.exe`, `.xpi` (`extension/dist/*.xpi`) veya kişisel yollar repoya **commit edilmez**.
  - Aynı sürüm numarası (`Cargo.toml` `version`) ile AMO'ya ikinci kez imzalama gönderilmez; her imzalı release'de sürüm artırılır.
  - Kullanıcı onayı olmadan `cargo clean` çalıştırılmaz; `git commit`/`git push` öncesinde `scripts/security-check.ps1` **asla** atlanmaz.
