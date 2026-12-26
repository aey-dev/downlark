use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Margin, Rect, ScrollArea,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};
use egui_phosphor::regular as icons;

use super::theme::{
    bold_family, icon_family, icon_rich, semibold_family, AccentPreset, ThemeMode, ThemePalette,
};
use super::widgets::{
    card_frame, primary_button, secondary_button, segmented_tabs, toggle_switch,
};
use super::MdmApp;

pub fn show_settings(ui: &mut Ui, app: &mut MdmApp) {
    let p = app.palette;

    Frame::new()
        .fill(p.canvas)
        .inner_margin(Margin::symmetric(24, 14))
        .show(ui, |ui| {
            // Header
            ui.label(
                egui::RichText::new("Ayarlar")
                    .font(FontId::new(22.0, bold_family()))
                    .color(p.text_primary),
            );
            ui.label(
                egui::RichText::new("İndirme davranışı, görünüm, ağ ve tarayıcı tercihlerinizi yönetin.")
                    .size(12.5)
                    .color(p.text_secondary),
            );

            ui.add_space(12.0);

            let tabs = [
                "Genel",
                "Görünüm",
                "Ağ & Hız",
                "Tarayıcı",
                "Araçlar & Veri",
                "Hakkında",
            ];
            segmented_tabs(ui, &tabs, &mut app.settings_tab, &p);

            ui.add_space(14.0);

            let sticky_reserve = if app.settings_draft.dirty { 58.0 } else { 8.0 };
            let scroll_h = (ui.available_height() - sticky_reserve).max(80.0);

            ScrollArea::vertical()
                .id_salt("mdm_settings_scroll")
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(780.0);
                    ui.spacing_mut().item_spacing.y = 12.0;

                    match app.settings_tab {
                        0 => tab_general(ui, app, &p),
                        1 => tab_appearance(ui, app, &p),
                        2 => tab_network(ui, app, &p),
                        3 => tab_browser(ui, app, &p),
                        4 => tab_tools(ui, app, &p),
                        _ => tab_about(ui, app, &p),
                    }

                    ui.add_space(12.0);
                });

            if app.settings_draft.dirty {
                ui.add_space(6.0);
                Frame::new()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0, p.accent))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(icon_rich(icons::INFO, 15.0, p.accent));
                            ui.label(
                                egui::RichText::new("Kaydedilmemiş değişiklikleriniz var.")
                                    .font(FontId::new(12.5, semibold_family()))
                                    .color(p.text_primary),
                            );
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if primary_button(ui, Some(icons::CHECK), "Kaydet", &p).clicked() {
                                    app.save_settings_draft();
                                }
                                if secondary_button(ui, None, "Vazgeç", &p).clicked() {
                                    app.sync_settings_draft();
                                }
                            });
                        });
                    });
            }
        });
}

fn tab_general(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    card_frame(p).show(ui, |ui| {
        section_label(ui, "İNDİRME KONUMU & PARÇALAR", p);
        ui.add_space(6.0);

        ui.label(egui::RichText::new("Varsayılan indirme klasörü").size(12.0).color(p.text_secondary));
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 122.0).max(160.0);
            if ui
                .add(egui::TextEdit::singleline(&mut app.settings_draft.download_dir).desired_width(w))
                .changed()
            {
                app.settings_draft.dirty = true;
            }
            if secondary_button(ui, Some(icons::FOLDER), "Klasör seç", p).clicked() {
                app.pick_download_folder();
            }
        });

        ui.add_space(10.0);
        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "Varsayılan parça sayısı: {}",
                        app.settings_draft.connections
                    ))
                    .size(12.0)
                    .color(p.text_secondary),
                );
                if ui
                    .add(egui::Slider::new(&mut app.settings_draft.connections, 1..=16).show_value(false))
                    .changed()
                {
                    app.settings_draft.dirty = true;
                }
            });
            cols[1].vertical(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "Eşzamanlı indirme: {}",
                        app.settings_draft.max_concurrent
                    ))
                    .size(12.0)
                    .color(p.text_secondary),
                );
                if ui
                    .add(
                        egui::Slider::new(&mut app.settings_draft.max_concurrent, 1..=8)
                            .show_value(false),
                    )
                    .changed()
                {
                    app.settings_draft.dirty = true;
                }
            });
        });

        ui.add_space(10.0);
        ui.label(
            egui::RichText::new("Yinelenen dosya davranışı")
                .size(12.0)
                .color(p.text_secondary),
        );
        let dups = ["Yeniden adlandır", "Üzerine yaz", "Atla"];
        let mut idx = app.settings_draft.duplicate_index.min(2);
        egui::ComboBox::from_id_salt("set_dup_cb")
            .width(200.0)
            .selected_text(dups[idx])
            .show_ui(ui, |ui| {
                for (i, d) in dups.iter().enumerate() {
                    if ui.selectable_value(&mut idx, i, *d).clicked() {
                        app.settings_draft.duplicate_index = idx;
                        app.save_instant_settings(|s| {
                            s.duplicate_strategy = match idx {
                                1 => "overwrite",
                                2 => "skip",
                                _ => "rename",
                            }
                            .into();
                        });
                    }
                }
            });
    });

    card_frame(p).show(ui, |ui| {
        section_label(ui, "SİSTEM & DAVRANIŞ", p);
        ui.add_space(4.0);

        if toggle_row(
            ui,
            "Windows ile başlat",
            "Bilgisayar açılışında sistem tepsisinde başlatır (Görev Yöneticisi ayarına saygılı).",
            &mut app.settings_draft.start_with_windows,
            p,
        ) {
            let val = app.settings_draft.start_with_windows;
            crate::platform::apply_autostart(val);
            app.save_instant_settings(|s| s.start_with_windows = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            "Panodaki bağlantıları sessiz öner",
            "İndirilebilir dosya uzantısı içeren bağlantıları kopyaladığınızda şerit gösterir.",
            &mut app.settings_draft.clipboard_watch,
            p,
        ) {
            let val = app.settings_draft.clipboard_watch;
            app.clipboard_enabled
                .store(val, std::sync::atomic::Ordering::SeqCst);
            app.save_instant_settings(|s| s.clipboard_watch = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            "İndirme bitince bildirim göster",
            "Tamamlanan dosyalar için Windows bildirimi gönderir.",
            &mut app.settings_draft.notify_on_complete,
            p,
        ) {
            let val = app.settings_draft.notify_on_complete;
            app.save_instant_settings(|s| s.notify_on_complete = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            "Aktif indirme varken bilgisayarı uyanık tut",
            "Büyük indirmeler bitmeden sistemin uyku moduna girmesini önler.",
            &mut app.settings_draft.keep_awake,
            p,
        ) {
            let val = app.settings_draft.keep_awake;
            app.save_instant_settings(|s| s.keep_awake = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            "Sunucu dosya tarihini uygula",
            "İndirilen dosyanın değiştirilme tarihini sunucunun Last-Modified değerine ayarlar.",
            &mut app.settings_draft.apply_server_timestamp,
            p,
        ) {
            let val = app.settings_draft.apply_server_timestamp;
            app.save_instant_settings(|s| s.apply_server_timestamp = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            "Tamamlanınca Windows Defender ile tara",
            "Dosya indirildikten sonra arka planda hızlı güvenlik taraması çalıştırır.",
            &mut app.settings_draft.defender_scan_on_complete,
            p,
        ) {
            let val = app.settings_draft.defender_scan_on_complete;
            app.save_instant_settings(|s| s.defender_scan_on_complete = val);
        }
    });
}

fn tab_appearance(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    card_frame(p).show(ui, |ui| {
        section_label(ui, "TEMA", p);
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for mode in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
                if theme_card(ui, mode, app.theme_mode == mode, p) {
                    app.set_theme_mode(mode);
                }
            }
        });
    });

    card_frame(p).show(ui, |ui| {
        section_label(ui, "VURGU RENGİ", p);
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for preset in AccentPreset::ALL {
                let selected = app.accent_preset == preset;
                let swatch = preset.swatch(p.dark);
                let size = Vec2::new(112.0, 40.0);
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                let bg = if selected || resp.hovered() {
                    p.surface_hover
                } else {
                    p.surface_subtle
                };
                let stroke = if selected {
                    Stroke::new(1.5, p.border_strong)
                } else {
                    Stroke::new(1.0, p.border)
                };
                ui.painter()
                    .rect(rect, CornerRadius::same(10), bg, stroke, StrokeKind::Inside);
                let dot_center = egui::pos2(rect.left() + 20.0, rect.center().y);
                ui.painter().circle_filled(dot_center, 9.0, swatch);
                if selected {
                    ui.painter().text(
                        dot_center,
                        Align2::CENTER_CENTER,
                        icons::CHECK,
                        FontId::new(10.0, icon_family()),
                        preset.on_solid(),
                    );
                }
                ui.painter().text(
                    egui::pos2(rect.left() + 36.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    preset.label(),
                    FontId::new(12.5, semibold_family()),
                    p.text_primary,
                );
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    app.set_accent_preset(preset);
                }
            }
        });
    });

    card_frame(p).show(ui, |ui| {
        section_label(ui, "PENCERE MATERYALİ", p);
        ui.add_space(4.0);
        let subtitle = if app.mica_requested && app.mica_active {
            "Windows 11 Mica şu anda etkin. Pencere arka planı masaüstü tonunuzla yumuşakça harmanlanır."
        } else if app.mica_requested && !app.mica_active {
            "Bu sistemde Mica desteklenmediği için opak yumuşak yüzey otomatik olarak kullanılıyor."
        } else {
            "Etkinleştirildiğinde Windows 11 sistemlerde yumuşak yarı saydam Mica efekti uygulanır."
        };
        if toggle_row(
            ui,
            "Windows 11 Mica efekti",
            subtitle,
            &mut app.mica_requested,
            p,
        ) {
            app.set_mica_enabled(app.mica_requested);
        }
    });
}

fn tab_network(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    card_frame(p).show(ui, |ui| {
        section_label(ui, "HIZ SINIRI & PERFORMANS", p);
        ui.add_space(6.0);

        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                ui.label(
                    egui::RichText::new("Global hız sınırı (KB/s, 0 = limitsiz)")
                        .size(12.0)
                        .color(p.text_secondary),
                );
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut app.settings_draft.speed_limit_kbps)
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    app.settings_draft.dirty = true;
                }
            });
            cols[1].vertical(|ui| {
                ui.label(
                    egui::RichText::new("Hız sınırı modu")
                        .size(12.0)
                        .color(p.text_secondary),
                );
                let modes = ["Kapalı", "Her zaman", "Bilgisayar meşgulken"];
                let mut idx = app.settings_draft.speed_mode_index.min(2);
                egui::ComboBox::from_id_salt("set_spd_mode_cb")
                    .width(220.0)
                    .selected_text(modes[idx])
                    .show_ui(ui, |ui| {
                        for (i, m) in modes.iter().enumerate() {
                            if ui.selectable_value(&mut idx, i, *m).clicked() {
                                app.settings_draft.speed_mode_index = idx;
                                app.settings_draft.dirty = true;
                            }
                        }
                    });
            });
        });

        ui.add_space(10.0);
        ui.label(
            egui::RichText::new("Proxy URL (ör. http://127.0.0.1:8080 veya socks5h://127.0.0.1:1080)")
                .size(12.0)
                .color(p.text_secondary),
        );
        if ui
            .add(
                egui::TextEdit::singleline(&mut app.settings_draft.proxy_url)
                    .desired_width(f32::INFINITY)
                    .hint_text("Doğrudan bağlantı"),
            )
            .changed()
        {
            app.settings_draft.dirty = true;
        }

        ui.add_space(10.0);
        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                ui.label(
                    egui::RichText::new("Okuma zaman aşımı (saniye)")
                        .size(12.0)
                        .color(p.text_secondary),
                );
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut app.settings_draft.read_timeout_secs)
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    app.settings_draft.dirty = true;
                }
            });
            cols[1].vertical(|ui| {
                ui.label(
                    egui::RichText::new("Bellek bütçesi (MB, 4–256)")
                        .size(12.0)
                        .color(p.text_secondary),
                );
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut app.settings_draft.memory_budget_mb)
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    app.settings_draft.dirty = true;
                }
            });
        });

        ui.add_space(10.0);
        row_divider(ui, p);
        if toggle_row(
            ui,
            "Yalnızca HTTP/1.1 kullan",
            "Çok bağlantılı parçalı indirmelerde daha kararlı akış sağlar.",
            &mut app.settings_draft.http1_only,
            p,
        ) {
            let val = app.settings_draft.http1_only;
            app.save_instant_settings(|s| s.http1_only = val);
        }
    });
}

fn tab_browser(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    card_frame(p).show(ui, |ui| {
        section_label(ui, "TARAYICI YAKALAMA", p);
        ui.add_space(4.0);

        if toggle_row(
            ui,
            "Tarayıcı yakalama aktif",
            "Firefox ve Chromium eklentilerinden gelen indirmeleri otomatik devralır.",
            &mut app.settings_draft.capture_enabled,
            p,
        ) {
            let val = app.settings_draft.capture_enabled;
            app.save_instant_settings(|s| s.capture_enabled = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            "Sadece Alt basılıyken yakala (hold-to-capture)",
            "Kapalıyken Alt basılı tutmak indirmeyi tarayıcıda bırakır.",
            &mut app.settings_draft.hold_to_capture,
            p,
        ) {
            let val = app.settings_draft.hold_to_capture;
            app.save_instant_settings(|s| s.hold_to_capture = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            "Gizli (incognito) sekmelerden yakala",
            "Varsayılan kapalı; izole çerez kurallarını korur.",
            &mut app.settings_draft.allow_incognito_capture,
            p,
        ) {
            let val = app.settings_draft.allow_incognito_capture;
            app.save_instant_settings(|s| s.allow_incognito_capture = val);
        }

        ui.add_space(10.0);
        row_divider(ui, p);
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                ui.label(
                    egui::RichText::new("Minimum yakalama boyutu (KB)")
                        .size(12.0)
                        .color(p.text_secondary),
                );
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut app.settings_draft.min_capture_kb)
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    app.settings_draft.dirty = true;
                }
            });
            cols[1].vertical(|ui| {
                ui.label(
                    egui::RichText::new("Hariç tutulan siteler (virgülle)")
                        .size(12.0)
                        .color(p.text_secondary),
                );
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut app.settings_draft.excluded_sites)
                            .desired_width(f32::INFINITY)
                            .hint_text("ornek.com, banka.com"),
                    )
                    .changed()
                {
                    app.settings_draft.dirty = true;
                }
            });
        });
    });
}

fn tab_tools(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    card_frame(p).show(ui, |ui| {
        section_label(ui, "HARİCİ ARAÇLAR (İSTEĞE BAĞLI)", p);
        ui.add_space(6.0);

        ui.label(
            egui::RichText::new("Özel FFmpeg yolu")
                .size(12.0)
                .color(p.text_secondary),
        );
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 92.0).max(150.0);
            if ui
                .add(
                    egui::TextEdit::singleline(&mut app.settings_draft.custom_ffmpeg_path)
                        .desired_width(w)
                        .hint_text("Otomatik algıla"),
                )
                .changed()
            {
                app.settings_draft.dirty = true;
            }
            if secondary_button(ui, None, "Seç", p).clicked() {
                app.pick_tool_exe(true);
            }
        });

        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("Özel yt-dlp yolu")
                .size(12.0)
                .color(p.text_secondary),
        );
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 92.0).max(150.0);
            if ui
                .add(
                    egui::TextEdit::singleline(&mut app.settings_draft.custom_ytdlp_path)
                        .desired_width(w)
                        .hint_text("Otomatik algıla"),
                )
                .changed()
            {
                app.settings_draft.dirty = true;
            }
            if secondary_button(ui, None, "Seç", p).clicked() {
                app.pick_tool_exe(false);
            }
        });

        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("Tamamlanınca çalıştırılacak komut (%file%, %dir%, %name% — kabuksuz)")
                .size(12.0)
                .color(p.text_secondary),
        );
        if ui
            .add(
                egui::TextEdit::singleline(&mut app.settings_draft.post_complete_command)
                    .desired_width(f32::INFINITY)
                    .hint_text("İsteğe bağlı"),
            )
            .changed()
        {
            app.settings_draft.dirty = true;
        }
    });

    card_frame(p).show(ui, |ui| {
        section_label(ui, "VERİ & BAKIM", p);
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new("İndirme listenizi güvenli JSON olarak yedekleyin veya diskte bulunmayan kayıtları temizleyin.")
                .size(12.0)
                .color(p.text_secondary),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if secondary_button(ui, Some(icons::ARROW_UP), "Listeyi dışa aktar", p).clicked() {
                app.export_list();
            }
            if secondary_button(ui, Some(icons::ARROW_DOWN), "Listeyi içe aktar", p).clicked() {
                app.import_list();
            }
            if secondary_button(ui, Some(icons::BROOM), "Eksik kayıtları temizle", p).clicked() {
                app.remove_missing_files();
            }
        });
    });
}

fn tab_about(ui: &mut Ui, app: &MdmApp, p: &ThemePalette) {
    card_frame(p).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if let Some(tex) = &app.logo_texture {
                ui.add(
                    egui::Image::new((tex.id(), Vec2::splat(44.0)))
                        .corner_radius(CornerRadius::same(11)),
                );
            } else {
                let (mark_rect, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                ui.painter()
                    .rect_filled(mark_rect, CornerRadius::same(11), p.accent_solid);
                ui.painter().text(
                    mark_rect.center(),
                    Align2::CENTER_CENTER,
                    icons::DOWNLOAD_SIMPLE,
                    FontId::new(22.0, icon_family()),
                    p.on_accent,
                );
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    egui::RichText::new("My Download Manager")
                        .font(FontId::new(17.0, bold_family()))
                        .color(p.text_primary),
                );
                ui.label(
                    egui::RichText::new(format!("Sürüm {}  ·  GPL-3.0-or-later", env!("CARGO_PKG_VERSION")))
                        .size(12.0)
                        .color(p.text_secondary),
                );
            });
        });
        ui.add_space(10.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Düşük kaynak tüketimli, parçalı HTTP indirme, çökme dayanıklı disk yazma ve Firefox/Chromium MV3 tarayıcı yakalama desteği.",
                )
                .size(12.5)
                .color(p.text_secondary),
            )
            .wrap(),
        );
        ui.add_space(10.0);
        Frame::new()
            .fill(p.surface_subtle)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new("Saf Rust  ·  egui + glow  ·  Named Pipe IPC  ·  SQLite WAL  ·  Schannel TLS")
                        .font(FontId::monospace(11.0))
                        .color(p.text_secondary),
                );
            });
    });
}

fn section_label(ui: &mut Ui, text: &str, p: &ThemePalette) {
    ui.label(
        egui::RichText::new(text)
            .font(FontId::new(10.5, semibold_family()))
            .color(p.text_muted),
    );
}

fn row_divider(ui: &mut Ui, p: &ThemePalette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [egui::pos2(r.left(), r.center().y), egui::pos2(r.right(), r.center().y)],
        Stroke::new(1.0, p.border),
    );
}

fn toggle_row(ui: &mut Ui, title: &str, desc: &str, value: &mut bool, p: &ThemePalette) -> bool {
    let mut changed = false;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width((ui.available_width() - 56.0).max(160.0));
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(
                egui::RichText::new(title)
                    .font(FontId::new(13.0, semibold_family()))
                    .color(p.text_primary),
            );
            ui.add(
                egui::Label::new(egui::RichText::new(desc).size(11.5).color(p.text_secondary))
                    .wrap(),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if toggle_switch(ui, value, p).changed() {
                changed = true;
            }
        });
    });
    ui.add_space(4.0);
    changed
}

fn theme_card(ui: &mut Ui, mode: ThemeMode, active: bool, p: &ThemePalette) -> bool {
    let size = Vec2::new(160.0, 92.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());

    let bg = if active || resp.hovered() {
        p.surface_hover
    } else {
        p.surface_subtle
    };
    let stroke = if active {
        Stroke::new(1.5, p.accent)
    } else {
        Stroke::new(1.0, p.border)
    };
    ui.painter()
        .rect(rect, CornerRadius::same(11), bg, stroke, StrokeKind::Inside);

    // Mini window preview
    let prev = Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top() + 12.0), Vec2::new(size.x - 24.0, 46.0));
    match mode {
        ThemeMode::Light => {
            ui.painter().rect_filled(prev, CornerRadius::same(6), Color32::from_rgb(0xF7, 0xF8, 0xFA));
            ui.painter().rect_filled(
                Rect::from_min_size(prev.min, Vec2::new(32.0, prev.height())),
                CornerRadius::same(5),
                Color32::from_rgb(0xE8, 0xEC, 0xF2),
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(prev.left() + 40.0, prev.top() + 10.0), Vec2::new(72.0, 10.0)),
                CornerRadius::same(3),
                Color32::WHITE,
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(prev.left() + 40.0, prev.top() + 25.0), Vec2::new(54.0, 10.0)),
                CornerRadius::same(3),
                Color32::WHITE,
            );
        }
        ThemeMode::Dark => {
            ui.painter().rect_filled(prev, CornerRadius::same(6), Color32::from_rgb(0x14, 0x15, 0x19));
            ui.painter().rect_filled(
                Rect::from_min_size(prev.min, Vec2::new(32.0, prev.height())),
                CornerRadius::same(5),
                Color32::from_rgb(0x0D, 0x0E, 0x12),
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(prev.left() + 40.0, prev.top() + 10.0), Vec2::new(72.0, 10.0)),
                CornerRadius::same(3),
                Color32::from_rgb(0x22, 0x25, 0x2D),
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(prev.left() + 40.0, prev.top() + 25.0), Vec2::new(54.0, 10.0)),
                CornerRadius::same(3),
                Color32::from_rgb(0x22, 0x25, 0x2D),
            );
        }
        ThemeMode::System => {
            let half = prev.width() * 0.5;
            ui.painter().rect_filled(
                Rect::from_min_size(prev.min, Vec2::new(half, prev.height())),
                CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 },
                Color32::from_rgb(0xF7, 0xF8, 0xFA),
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(prev.left() + half, prev.top()), Vec2::new(half, prev.height())),
                CornerRadius { nw: 0, sw: 0, ne: 6, se: 6 },
                Color32::from_rgb(0x14, 0x15, 0x19),
            );
        }
    }
    ui.painter()
        .rect_stroke(prev, CornerRadius::same(6), Stroke::new(1.0, p.border_strong), StrokeKind::Inside);

    ui.painter().text(
        egui::pos2(rect.left() + 14.0, rect.bottom() - 16.0),
        Align2::LEFT_CENTER,
        mode.label(),
        FontId::new(12.5, semibold_family()),
        p.text_primary,
    );
    if active {
        ui.painter().text(
            egui::pos2(rect.right() - 16.0, rect.bottom() - 16.0),
            Align2::CENTER_CENTER,
            icons::CHECK_CIRCLE,
            FontId::new(15.0, icon_family()),
            p.accent,
        );
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.clicked()
}
