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
                egui::RichText::new(crate::i18n::t(app.lang, "Ayarlar", "Settings"))
                    .font(FontId::new(22.0, bold_family()))
                    .color(p.text_primary),
            );
            ui.label(
                egui::RichText::new(crate::i18n::t(
                    app.lang,
                    "İndirme davranışı, görünüm, ağ ve tarayıcı tercihlerinizi yönetin.",
                    "Manage your download behavior, appearance, network, and browser preferences.",
                ))
                .size(12.5)
                .color(p.text_secondary),
            );

            ui.add_space(12.0);

            let tabs = [
                crate::i18n::t(app.lang, "Genel", "General"),
                crate::i18n::t(app.lang, "Klasörler & Kategoriler", "Folders & Categories"),
                crate::i18n::t(app.lang, "Görünüm", "Appearance"),
                crate::i18n::t(app.lang, "Ağ & Hız", "Network & Speed"),
                crate::i18n::t(app.lang, "Tarayıcı", "Browser"),
                crate::i18n::t(app.lang, "Araçlar & Veri", "Tools & Data"),
                crate::i18n::t(app.lang, "Hakkında", "About"),
            ];
            let prev_tab = app.settings_tab;
            segmented_tabs(ui, &tabs, &mut app.settings_tab, &p);
            if app.settings_tab != prev_tab && app.settings_draft.dirty {
                app.push_toast(
                    super::widgets::ToastKind::Info,
                    crate::i18n::t(
                        app.lang,
                        "Kaydedilmemiş ayarlarınız var — değişiklikleri kaydetmeyi unutmayın.",
                        "You have unsaved settings — remember to save your changes.",
                    ),
                );
            }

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
                        1 => tab_folders_categories(ui, app, &p),
                        2 => tab_appearance(ui, app, &p),
                        3 => tab_network(ui, app, &p),
                        4 => tab_browser(ui, app, &p),
                        5 => tab_tools(ui, app, &p),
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
                                egui::RichText::new(crate::i18n::t(
                                    app.lang,
                                    "Kaydedilmemiş değişiklikleriniz var.",
                                    "You have unsaved changes.",
                                ))
                                .font(FontId::new(12.5, semibold_family()))
                                .color(p.text_primary),
                            );
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if primary_button(
                                    ui,
                                    Some(icons::CHECK),
                                    crate::i18n::t(app.lang, "Kaydet", "Save"),
                                    &p,
                                )
                                .clicked()
                                {
                                    app.save_settings_draft();
                                }
                                if secondary_button(
                                    ui,
                                    None,
                                    crate::i18n::t(app.lang, "Vazgeç", "Discard"),
                                    &p,
                                )
                                .clicked()
                                {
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
        section_label(
            ui,
            crate::i18n::t(
                app.lang,
                "İNDİRME KONUMU & PARÇALAR",
                "DOWNLOAD LOCATION & SEGMENTS",
            ),
            p,
        );
        ui.add_space(6.0);

        ui.label(
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Varsayılan indirme klasörü",
                "Default download folder",
            ))
            .size(12.0)
            .color(p.text_secondary),
        );
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 122.0).max(160.0);
            if ui
                .add(egui::TextEdit::singleline(&mut app.settings_draft.download_dir).desired_width(w))
                .changed()
            {
                app.settings_draft.dirty = true;
            }
            if secondary_button(
                ui,
                Some(icons::FOLDER),
                crate::i18n::t(app.lang, "Klasör seç", "Choose folder"),
                p,
            )
            .clicked()
            {
                app.pick_download_folder();
            }
        });

        ui.add_space(10.0);
        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                let conn_lbl = if app.lang.is_en() {
                    format!("Default connections: {}", app.settings_draft.connections)
                } else {
                    format!("Varsayılan parça sayısı: {}", app.settings_draft.connections)
                };
                ui.label(
                    egui::RichText::new(conn_lbl)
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
                let conc_lbl = if app.lang.is_en() {
                    format!("Concurrent downloads: {}", app.settings_draft.max_concurrent)
                } else {
                    format!("Eşzamanlı indirme: {}", app.settings_draft.max_concurrent)
                };
                ui.label(
                    egui::RichText::new(conc_lbl)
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
        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                ui.label(
                    egui::RichText::new(crate::i18n::t(app.lang, "Yinelenen dosya davranışı", "Duplicate file handling"))
                        .size(12.0)
                        .color(p.text_secondary),
                );
                let dups = [
                    crate::i18n::t(app.lang, "Yeniden adlandır", "Rename"),
                    crate::i18n::t(app.lang, "Üzerine yaz", "Overwrite"),
                    crate::i18n::t(app.lang, "Atla", "Skip"),
                ];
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
            cols[1].vertical(|ui| {
                ui.label(
                    egui::RichText::new(crate::i18n::t(app.lang, "Arayüz dili", "Interface language"))
                        .size(12.0)
                        .color(p.text_secondary),
                );
                let langs = [
                    crate::i18n::t(app.lang, "Sistem", "System"),
                    "Türkçe",
                    "English",
                ];
                let mut lidx = app.settings_draft.language_index.min(2);
                egui::ComboBox::from_id_salt("set_lang_cb")
                    .width(180.0)
                    .selected_text(langs[lidx])
                    .show_ui(ui, |ui| {
                        for (i, l) in langs.iter().enumerate() {
                            if ui.selectable_value(&mut lidx, i, *l).clicked() {
                                app.settings_draft.language_index = lidx;
                                let pref = match lidx {
                                    1 => "tr",
                                    2 => "en",
                                    _ => "system",
                                };
                                app.lang = crate::i18n::resolve_lang(pref);
                                app.save_instant_settings(|s| s.language = pref.into());
                            }
                        }
                    });
            });
        });
    });

    card_frame(p).show(ui, |ui| {
        section_label(
            ui,
            crate::i18n::t(app.lang, "SİSTEM & DAVRANIŞ", "SYSTEM & BEHAVIOR"),
            p,
        );
        ui.add_space(4.0);

        if toggle_row(
            ui,
            crate::i18n::t(app.lang, "Windows ile başlat", "Start with Windows"),
            crate::i18n::t(
                app.lang,
                "Bilgisayar açılışında sistem tepsisinde başlatır (Görev Yöneticisi ayarına saygılı).",
                "Starts minimized to the system tray at sign-in (respects Task Manager).",
            ),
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
            crate::i18n::t(
                app.lang,
                "Panodaki bağlantıları sessiz öner",
                "Quietly suggest clipboard links",
            ),
            crate::i18n::t(
                app.lang,
                "İndirilebilir dosya uzantısı içeren bağlantıları kopyaladığınızda şerit gösterir.",
                "Shows a banner when you copy a URL with a downloadable file extension.",
            ),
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
            crate::i18n::t(
                app.lang,
                "İndirme bitince bildirim göster",
                "Show notification when finished",
            ),
            crate::i18n::t(
                app.lang,
                "Tamamlanan dosyalar için Windows bildirimi gönderir.",
                "Sends a Windows notification for completed downloads.",
            ),
            &mut app.settings_draft.notify_on_complete,
            p,
        ) {
            let val = app.settings_draft.notify_on_complete;
            app.save_instant_settings(|s| s.notify_on_complete = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            crate::i18n::t(
                app.lang,
                "Aktif indirme varken bilgisayarı uyanık tut",
                "Keep PC awake while downloading",
            ),
            crate::i18n::t(
                app.lang,
                "Büyük indirmeler bitmeden sistemin uyku moduna girmesini önler.",
                "Prevents the system from sleeping until active downloads finish.",
            ),
            &mut app.settings_draft.keep_awake,
            p,
        ) {
            let val = app.settings_draft.keep_awake;
            app.save_instant_settings(|s| s.keep_awake = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            crate::i18n::t(
                app.lang,
                "Sunucu dosya tarihini uygula",
                "Apply server file timestamp",
            ),
            crate::i18n::t(
                app.lang,
                "İndirilen dosyanın değiştirilme tarihini sunucunun Last-Modified değerine ayarlar.",
                "Sets the downloaded file's modified date to the server's Last-Modified header.",
            ),
            &mut app.settings_draft.apply_server_timestamp,
            p,
        ) {
            let val = app.settings_draft.apply_server_timestamp;
            app.save_instant_settings(|s| s.apply_server_timestamp = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            crate::i18n::t(
                app.lang,
                "Tamamlanınca Windows Defender ile tara",
                "Scan with Windows Defender when finished",
            ),
            crate::i18n::t(
                app.lang,
                "Dosya indirildikten sonra arka planda hızlı güvenlik taraması çalıştırır.",
                "Runs a quick background security scan after a file finishes downloading.",
            ),
            &mut app.settings_draft.defender_scan_on_complete,
            p,
        ) {
            let val = app.settings_draft.defender_scan_on_complete;
            app.save_instant_settings(|s| s.defender_scan_on_complete = val);
        }
    });
}

fn tab_folders_categories(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    card_frame(p).show(ui, |ui| {
        section_label(
            ui,
            crate::i18n::t(app.lang, "VARSAYILAN İNDİRME KLASÖRÜ", "DEFAULT DOWNLOAD FOLDER"),
            p,
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Hiçbir kategoriyle eşleşmeyen dosyalar bu klasöre indirilir.",
                "Files that do not match any category rule are saved here.",
            ))
            .size(11.5)
            .color(p.text_secondary),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 122.0).max(160.0);
            if ui
                .add(egui::TextEdit::singleline(&mut app.settings_draft.download_dir).desired_width(w))
                .changed()
            {
                app.settings_draft.dirty = true;
            }
            if secondary_button(
                ui,
                Some(icons::FOLDER),
                crate::i18n::t(app.lang, "Klasör seç", "Choose folder"),
                p,
            )
            .clicked()
            {
                app.pick_download_folder();
            }
        });
    });

    card_frame(p).show(ui, |ui| {
        ui.horizontal(|ui| {
            section_label(
                ui,
                crate::i18n::t(
                    app.lang,
                    "DOSYA TÜRÜNE GÖRE İNDİRME KLASÖRLERİ",
                    "DOWNLOAD FOLDERS BY FILE TYPE",
                ),
                p,
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if primary_button(
                    ui,
                    Some(icons::PLUS),
                    crate::i18n::t(app.lang, "Yeni Kategori", "New Category"),
                    p,
                )
                .clicked()
                {
                    app.category_modal.editing_id = None;
                    app.category_modal.name.clear();
                    app.category_modal.folder = app.settings_draft.download_dir.clone();
                    app.category_modal.extensions.clear();
                    app.category_modal.url_patterns.clear();
                    app.category_modal.open = true;
                }
            });
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Video, Müzik, Belgeler, Arşivler veya Programlar gibi her tür için ayrı klasör ve uzantı belirleyebilirsiniz.",
                "Assign a custom folder and extension rules for each file type (Video, Music, Documents, Archives, Programs, etc.).",
            ))
            .size(11.5)
            .color(p.text_secondary),
        );
        ui.add_space(8.0);

        let cats = app.categories.clone();
        if cats.is_empty() {
            ui.label(
                egui::RichText::new(crate::i18n::t(
                    app.lang,
                    "Henüz kategori tanımlanmamış.",
                    "No categories configured yet.",
                ))
                .size(12.0)
                .color(p.text_muted),
            );
            return;
        }

        let mut save_cat: Option<crate::engine::persist::CategoryRecord> = None;
        let mut del_cat_id: Option<String> = None;
        let mut pick_cat_id: Option<String> = None;

        for c in cats {
            let draft = app
                .category_drafts
                .entry(c.id.clone())
                .or_insert_with(|| super::CategoryDraft {
                    name: c.name.clone(),
                    folder: c.folder.clone(),
                    extensions: c.extensions.clone(),
                    url_patterns: c.url_patterns.clone(),
                });
            let display_name = crate::i18n::category_display_name(app.lang, &c.id, &c.name);
            let changed = draft.folder != c.folder
                || draft.extensions != c.extensions
                || draft.url_patterns != c.url_patterns
                || draft.name != c.name;

            Frame::new()
                .fill(p.surface_subtle)
                .stroke(Stroke::new(1.0, if changed { p.accent } else { p.border }))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.horizontal(|ui| {
                        ui.label(icon_rich(icons::TAG, 14.0, p.accent));
                        ui.label(
                            egui::RichText::new(&display_name)
                                .font(FontId::new(13.0, semibold_family()))
                                .color(p.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if secondary_button(
                                ui,
                                Some(icons::TRASH),
                                crate::i18n::t(app.lang, "Sil", "Delete"),
                                p,
                            )
                            .clicked()
                            {
                                del_cat_id = Some(c.id.clone());
                            }
                            if changed
                                && primary_button(
                                    ui,
                                    Some(icons::CHECK),
                                    crate::i18n::t(app.lang, "Kaydet", "Save"),
                                    p,
                                )
                                .clicked()
                            {
                                save_cat = Some(crate::engine::persist::CategoryRecord {
                                    id: c.id.clone(),
                                    name: draft.name.trim().to_string(),
                                    folder: draft.folder.trim().to_string(),
                                    extensions: draft.extensions.trim().to_string(),
                                    url_patterns: draft.url_patterns.trim().to_string(),
                                    priority: c.priority,
                                });
                            }
                        });
                    });

                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(crate::i18n::t(app.lang, "Klasör:", "Folder:"))
                                .size(11.5)
                                .color(p.text_secondary),
                        );
                        let w = (ui.available_width() - 96.0).max(140.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.folder)
                                .desired_width(w)
                                .hint_text(crate::i18n::t(app.lang, "Varsayılan klasörü kullan", "Use default folder")),
                        );
                        if secondary_button(
                            ui,
                            Some(icons::FOLDER),
                            crate::i18n::t(app.lang, "Seç", "Browse"),
                            p,
                        )
                        .clicked()
                        {
                            pick_cat_id = Some(c.id.clone());
                        }
                    });
                    if !draft.folder.trim().is_empty() && !std::path::Path::new(draft.folder.trim()).is_absolute() {
                        let resolved = crate::engine::queue::resolve_folder_against(
                            &app.settings_draft.download_dir,
                            &draft.folder,
                        );
                        ui.label(
                            egui::RichText::new(format!("→ {resolved}"))
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    }

                    ui.columns(2, |cols| {
                        cols[0].horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(crate::i18n::t(app.lang, "Uzantılar:", "Extensions:"))
                                    .size(11.5)
                                    .color(p.text_secondary),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.extensions)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("mp4, mkv, webm"),
                            );
                        });
                        cols[1].horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(crate::i18n::t(app.lang, "URL deseni:", "URL pattern:"))
                                    .size(11.5)
                                    .color(p.text_secondary),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.url_patterns)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("youtube.com"),
                            );
                        });
                    });
                });
            ui.add_space(4.0);
        }

        if let Some(cid) = pick_cat_id {
            app.pick_category_folder(cid);
        }
        if let Some(cid) = del_cat_id {
            app.category_drafts.remove(&cid);
            app.delete_category(&cid);
        }
        if let Some(rec) = save_cat {
            match app.manager.save_category(&rec) {
                Ok(()) => {
                    app.category_drafts.remove(&rec.id);
                    app.reload_management_lists();
                    app.push_toast(
                        super::widgets::ToastKind::Success,
                        crate::i18n::t(app.lang, "Kategori klasörü kaydedildi.", "Category folder saved."),
                    );
                }
                Err(err) => app.push_toast(super::widgets::ToastKind::Error, err.to_string()),
            }
        }
    });
}

fn tab_appearance(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    card_frame(p).show(ui, |ui| {
        section_label(ui, crate::i18n::t(app.lang, "TEMA", "THEME"), p);
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for mode in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
                if theme_card(ui, mode, app.theme_mode == mode, app.lang, p) {
                    app.set_theme_mode(mode);
                }
            }
        });
    });

    card_frame(p).show(ui, |ui| {
        section_label(ui, crate::i18n::t(app.lang, "VURGU RENGİ", "ACCENT COLOR"), p);
        ui.add_space(8.0);

        ui.horizontal_wrapped(|ui| {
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
                    preset.label_lang(app.lang),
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
        section_label(ui, crate::i18n::t(app.lang, "PENCERE MATERYALİ", "WINDOW MATERIAL"), p);
        ui.add_space(4.0);
        let subtitle = if app.mica_requested && app.mica_active {
            crate::i18n::t(app.lang, "Windows 11 Mica şu anda etkin. Pencere arka planı masaüstü tonunuzla yumuşakça harmanlanır.", "Windows 11 Mica is active. The window blends softly with your desktop tone.")
        } else if app.mica_requested && !app.mica_active {
            crate::i18n::t(app.lang, "Bu sistemde Mica desteklenmediği için opak yumuşak yüzey otomatik olarak kullanılıyor.", "Mica is not supported on this system, so an opaque soft surface is used automatically.")
        } else {
            crate::i18n::t(app.lang, "Etkinleştirildiğinde Windows 11 sistemlerde yumuşak yarı saydam Mica efekti uygulanır.", "When enabled, applies a soft translucent Mica backdrop on Windows 11.")
        };
        if toggle_row(
            ui,
            crate::i18n::t(app.lang, "Windows 11 Mica efekti", "Windows 11 Mica effect"),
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
        section_label(ui, crate::i18n::t(app.lang, "HIZ SINIRI & PERFORMANS", "SPEED LIMIT & PERFORMANCE"), p);
        ui.add_space(6.0);

        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                ui.label(
                    egui::RichText::new(crate::i18n::t(app.lang, "Global hız sınırı (KB/s, 0 = limitsiz)", "Global speed limit (KB/s, 0 = unlimited)"))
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
                    egui::RichText::new(crate::i18n::t(app.lang, "Hız sınırı modu", "Speed limit mode"))
                        .size(12.0)
                        .color(p.text_secondary),
                );
                let modes = [
                    crate::i18n::t(app.lang, "Kapalı", "Off"),
                    crate::i18n::t(app.lang, "Her zaman", "Always"),
                    crate::i18n::t(app.lang, "Bilgisayar meşgulken", "When busy"),
                ];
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
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Proxy URL (ör. http://127.0.0.1:8080 veya socks5h://127.0.0.1:1080)",
                "Proxy URL (e.g. http://127.0.0.1:8080 or socks5h://127.0.0.1:1080)",
            ))
            .size(12.0)
            .color(p.text_secondary),
        );
        if ui
            .add(
                egui::TextEdit::singleline(&mut app.settings_draft.proxy_url)
                    .desired_width(f32::INFINITY)
                    .hint_text(crate::i18n::t(app.lang, "Doğrudan bağlantı", "Direct connection")),
            )
            .changed()
        {
            app.settings_draft.dirty = true;
        }

        ui.add_space(10.0);
        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                ui.label(
                    egui::RichText::new(crate::i18n::t(
                        app.lang,
                        "Okuma zaman aşımı (saniye)",
                        "Read timeout (seconds)",
                    ))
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
                    egui::RichText::new(crate::i18n::t(
                        app.lang,
                        "Bellek bütçesi (MB, 4–256)",
                        "Memory budget (MB, 4–256)",
                    ))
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
        ui.label(
            egui::RichText::new(crate::i18n::t(app.lang, "Özel User-Agent (isteğe bağlı)", "Custom User-Agent (optional)"))
                .size(12.0)
                .color(p.text_secondary),
        );
        if ui
            .add(
                egui::TextEdit::singleline(&mut app.settings_draft.user_agent)
                    .desired_width(f32::INFINITY)
                    .hint_text(crate::i18n::t(app.lang, "Varsayılan tarayıcı başlığı", "Default browser User-Agent")),
            )
            .changed()
        {
            app.settings_draft.dirty = true;
        }

        ui.add_space(10.0);
        row_divider(ui, p);
        if toggle_row(
            ui,
            crate::i18n::t(app.lang, "Yalnızca HTTP/1.1 kullan", "Use HTTP/1.1 only"),
            crate::i18n::t(
                app.lang,
                "Çok bağlantılı parçalı indirmelerde daha kararlı akış sağlar.",
                "Provides more reliable streaming for multi-connection segmented downloads.",
            ),
            &mut app.settings_draft.http1_only,
            p,
        ) {
            let val = app.settings_draft.http1_only;
            app.save_instant_settings(|s| s.http1_only = val);
        }
    });
}

fn tab_browser(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let is_portable = mdm_proto::portable::is_portable();
    if is_portable {
        Frame::new()
            .fill(p.accent_soft)
            .stroke(Stroke::new(1.0, p.accent))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(crate::i18n::t(
                        app.lang,
                        "Taşınabilir (Portable) Mod: USB'de iz bırakmamak için tarayıcı kaydı otomatik yapılmaz. Bağlamak için aşağıdan tek tıkla kaydedebilir, çıkarırken temizleyebilirsiniz.",
                        "Portable Mode: Native host registration is not automatic to keep zero traces. Register with one click below and clean up before unplugging.",
                    ))
                    .size(12.0)
                    .color(p.text_primary),
                );
            });
    }

    // In-app Browser Extension Hub
    card_frame(p).show(ui, |ui| {
        section_label(
            ui,
            crate::i18n::t(app.lang, "EKLENTİ MERKEZİ & NATIVE HOST", "EXTENSION HUB & NATIVE HOST"),
            p,
        );
        ui.add_space(4.0);

        let ext_info = crate::ipc::extension_connection_info();
        let app_ver = env!("CARGO_PKG_VERSION");
        let latest_tag = app.latest_release.as_ref().map(|r| r.tag.clone());
        let (conn_text, conn_col) = match (ext_info.extension_version.as_deref(), ext_info.last_seen_unix) {
            (Some(v), Some(_)) => {
                let ext_sv = crate::updater::SemVer::parse(v);
                let target_sv = latest_tag
                    .as_deref()
                    .and_then(crate::updater::SemVer::parse)
                    .or_else(|| crate::updater::SemVer::parse(app_ver));
                let outdated = matches!((ext_sv, target_sv), (Some(e), Some(t)) if t.is_newer_than(&e));
                if outdated {
                    let target_lbl = latest_tag.as_deref().unwrap_or(app_ver);
                    (
                        if app.lang.is_en() {
                            format!("Connected · v{v} → update available ({target_lbl})")
                        } else {
                            format!("Bağlı · v{v} → güncelleme mevcut ({target_lbl})")
                        },
                        p.warning,
                    )
                } else {
                    (
                        if app.lang.is_en() {
                            format!("Connected & up to date · v{v} · {} ping(s)", ext_info.ping_count)
                        } else {
                            format!("Bağlı ve güncel · v{v} · {} ping", ext_info.ping_count)
                        },
                        p.success,
                    )
                }
            }
            _ => (
                crate::i18n::t(
                    app.lang,
                    "Bağlı değil — aşağıdaki tek tık butonlarıyla eklentiyi kurabilirsiniz.",
                    "Not connected yet — install an extension with one click below.",
                )
                .into(),
                p.text_secondary,
            ),
        };
        ui.label(egui::RichText::new(conn_text).size(12.0).color(conn_col));
        ui.add_space(8.0);

        ui.horizontal_wrapped(|ui| {
            if primary_button(
                ui,
                Some(icons::FIRE),
                if app.extension_action_busy {
                    crate::i18n::t(app.lang, "İşleniyor…", "Working…")
                } else {
                    crate::i18n::t(app.lang, "Firefox Eklentisini Kur / Güncelle", "Install / Update Firefox Extension")
                },
                p,
            )
            .clicked()
                && !app.extension_action_busy
            {
                app.install_firefox_ext_async();
            }
            if secondary_button(
                ui,
                Some(icons::GLOBE),
                crate::i18n::t(app.lang, "Chromium Paketini Kur / Güncelle", "Install / Update Chromium Pack"),
                p,
            )
            .clicked()
                && !app.extension_action_busy
            {
                app.install_chromium_ext_async();
            }
            if secondary_button(
                ui,
                Some(icons::PLUGS_CONNECTED),
                crate::i18n::t(app.lang, "Native Host Onar", "Repair Native Host"),
                p,
            )
            .clicked()
            {
                app.register_native_host_now();
            }
            if secondary_button(
                ui,
                Some(icons::TRASH),
                crate::i18n::t(app.lang, "Kayıtları Temizle", "Unregister / Clean"),
                p,
            )
            .clicked()
            {
                app.unregister_native_host_now();
            }
            if secondary_button(
                ui,
                Some(icons::ARROWS_CLOCKWISE),
                crate::i18n::t(app.lang, "Yenile", "Refresh"),
                p,
            )
            .clicked()
            {
                app.refresh_diagnostics_async();
            }
        });

        ui.add_space(8.0);
        for b in &app.browsers_status {
            let status_txt = if !b.installed {
                crate::i18n::t(app.lang, "Kurulu değil", "Not installed")
            } else if b.registered && b.host_exists {
                crate::i18n::t(app.lang, "Hazır", "Ready")
            } else if b.registered {
                crate::i18n::t(app.lang, "Host yolu eksik", "Host missing")
            } else {
                crate::i18n::t(app.lang, "Kayıtlı değil", "Unregistered")
            };
            let color = if b.registered && b.host_exists {
                p.success
            } else if b.installed {
                p.warning
            } else {
                p.text_muted
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(b.name).size(12.0).color(p.text_primary));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.label(egui::RichText::new(status_txt).size(11.5).color(color));
                });
            });
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if secondary_button(
                ui,
                Some(icons::FOLDER_OPEN),
                crate::i18n::t(app.lang, "Manifest klasörünü aç", "Open manifest folder"),
                p,
            )
            .clicked()
            {
                crate::platform::open_path(&crate::manifest_dir().to_string_lossy());
            }
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    let ext_dir = dir.join("extension");
                    if ext_dir.exists()
                        && secondary_button(
                            ui,
                            Some(icons::PUZZLE_PIECE),
                            crate::i18n::t(app.lang, "Eklenti klasörünü aç", "Open extension folder"),
                            p,
                        )
                        .clicked()
                    {
                        crate::platform::open_path(&ext_dir.to_string_lossy());
                    }
                }
            }
        });
    });

    card_frame(p).show(ui, |ui| {
        section_label(
            ui,
            crate::i18n::t(app.lang, "TARAYICI YAKALAMA", "BROWSER CAPTURE"),
            p,
        );
        ui.add_space(4.0);

        if toggle_row(
            ui,
            crate::i18n::t(app.lang, "Tarayıcı yakalama aktif", "Browser capture enabled"),
            crate::i18n::t(
                app.lang,
                "Firefox ve Chromium eklentilerinden gelen indirmeleri otomatik devralır.",
                "Automatically captures downloads from Firefox and Chromium extensions.",
            ),
            &mut app.settings_draft.capture_enabled,
            p,
        ) {
            let val = app.settings_draft.capture_enabled;
            app.save_instant_settings(|s| s.capture_enabled = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            crate::i18n::t(
                app.lang,
                "İndirme yakalandığında küçük pencere göster",
                "Show compact capture dialog on browser capture",
            ),
            crate::i18n::t(
                app.lang,
                "Açıkken ana pencere gizli kalır ve IDM benzeri küçük onay penceresi açılır.",
                "When enabled, the main window stays hidden and a compact IDM-style dialog opens.",
            ),
            &mut app.settings_draft.confirm_browser_capture,
            p,
        ) {
            let val = app.settings_draft.confirm_browser_capture;
            app.save_instant_settings(|s| s.confirm_browser_capture = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            crate::i18n::t(app.lang, "Sadece Alt basılıyken yakala (hold-to-capture)", "Capture only while holding Alt"),
            crate::i18n::t(
                app.lang,
                "Kapalıyken Alt basılı tutmak indirmeyi tarayıcıda bırakır.",
                "When disabled, holding Alt keeps the download in the browser.",
            ),
            &mut app.settings_draft.hold_to_capture,
            p,
        ) {
            let val = app.settings_draft.hold_to_capture;
            app.save_instant_settings(|s| s.hold_to_capture = val);
        }
        row_divider(ui, p);
        if toggle_row(
            ui,
            crate::i18n::t(app.lang, "Gizli (incognito) sekmelerden yakala", "Capture from incognito/private tabs"),
            crate::i18n::t(
                app.lang,
                "Varsayılan kapalı; çerezler yalnızca RAM'de tutulur.",
                "Disabled by default; incognito cookies stay in RAM only.",
            ),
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
                    egui::RichText::new(crate::i18n::t(app.lang, "Minimum yakalama boyutu (KB)", "Minimum capture size (KB)"))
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
                    egui::RichText::new(crate::i18n::t(app.lang, "Hariç tutulan siteler (virgülle)", "Excluded sites (comma-separated)"))
                        .size(12.0)
                        .color(p.text_secondary),
                );
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut app.settings_draft.excluded_sites)
                            .desired_width(f32::INFINITY)
                            .hint_text("example.com, bank.com"),
                    )
                    .changed()
                {
                    app.settings_draft.dirty = true;
                }
            });
        });
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Ek izinli Chromium eklenti kimlikleri (mağaza / özel ID, virgülle)",
                "Extra allowed Chromium extension IDs (store / custom, comma-separated)",
            ))
            .size(12.0)
            .color(p.text_secondary),
        );
        if ui
            .add(
                egui::TextEdit::singleline(&mut app.settings_draft.extra_chromium_ids)
                    .desired_width(f32::INFINITY)
                    .hint_text("32 chars (a-p)"),
            )
            .changed()
        {
            app.settings_draft.dirty = true;
        }
    });
}

fn tab_tools(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    use crate::engine::external::ToolKind;

    card_frame(p).show(ui, |ui| {
        ui.horizontal(|ui| {
            section_label(
                ui,
                crate::i18n::t(app.lang, "MEDYA ARAÇLARI (İSTEĞE BAĞLI)", "MEDIA TOOLS (OPTIONAL)"),
                p,
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if secondary_button(
                    ui,
                    Some(icons::ARROWS_CLOCKWISE),
                    crate::i18n::t(app.lang, "Tara", "Scan"),
                    p,
                )
                .clicked()
                {
                    app.refresh_diagnostics_async();
                }
                let any_missing = ["yt-dlp", "ffmpeg", "deno"].iter().any(|name| {
                    !app.tools_status.iter().any(|(n, info)| n == name && info.is_some())
                });
                if any_missing
                    && primary_button(
                        ui,
                        Some(icons::DOWNLOAD_SIMPLE),
                        crate::i18n::t(app.lang, "Tümünü Kur", "Install All"),
                        p,
                    )
                    .clicked()
                {
                    app.install_all_missing_tools_async();
                }
            });
        });
        ui.add_space(6.0);

        Frame::new()
            .fill(p.accent_soft)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(crate::i18n::t(
                        app.lang,
                        "Normal dosya indirmeleri (ZIP, PDF, EXE vb.) için bu araçlara gerek yoktur. YouTube ve yüksek kaliteli HLS/DASH videolarını çözüp birleştirmek için isteğe bağlı olarak tek tıkla kurabilirsiniz.",
                        "These tools are NOT required for regular file downloads (ZIP, PDF, EXE, etc.). Install them optionally with one click to resolve and merge YouTube and high-quality HLS/DASH streams.",
                    ))
                    .size(11.5)
                    .color(p.text_primary),
                );
            });
        ui.add_space(8.0);

        let tool_defs = [
            (
                "yt-dlp",
                ToolKind::YtDlp,
                crate::i18n::t(
                    app.lang,
                    "YouTube, Vimeo, Twitch ve diğer video sitelerinden kalite seçenekli indirme sağlar.",
                    "Resolves streams and quality options from YouTube, Vimeo, Twitch, and other video sites.",
                ),
            ),
            (
                "ffmpeg",
                ToolKind::Ffmpeg,
                crate::i18n::t(
                    app.lang,
                    "Ayrı inen video ve ses akışlarını kayıpsız olarak tek .mp4/.mkv dosyasında birleştirir.",
                    "Losslessly merges separate video and audio tracks into a single .mp4/.mkv file.",
                ),
            ),
            (
                "deno",
                ToolKind::Deno,
                crate::i18n::t(
                    app.lang,
                    "YouTube'un JavaScript imza doğrulamaları için yt-dlp'nin kullandığı hafif yardımcı.",
                    "Lightweight JavaScript runtime used by yt-dlp for YouTube player signature challenges.",
                ),
            ),
        ];

        for (name, kind, desc) in tool_defs {
            let info_opt = app
                .tools_status
                .iter()
                .find(|(n, _)| n == name)
                .and_then(|(_, i)| i.clone());
            let progress_opt = app.tool_install_progress.get(name).cloned();

            Frame::new()
                .fill(p.surface_subtle)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_max_width((ui.available_width() - 130.0).max(160.0));
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(name)
                                        .font(FontId::new(13.0, semibold_family()))
                                        .color(p.text_primary),
                                );
                                let (badge_txt, badge_col) = match &info_opt {
                                    Some(info) => (
                                        format!("{} ({})", crate::i18n::t(app.lang, "Kurulu", "Installed"), info.version.as_deref().unwrap_or("ok")),
                                        p.success,
                                    ),
                                    None => (
                                        crate::i18n::t(app.lang, "İsteğe bağlı · Kurulu değil", "Optional · Not installed").to_string(),
                                        p.text_muted,
                                    ),
                                };
                                ui.label(egui::RichText::new(badge_txt).size(11.0).color(badge_col));
                            });
                            ui.add(egui::Label::new(egui::RichText::new(desc).size(11.5).color(p.text_secondary)).wrap());
                        });
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if let Some((pct, ref lbl)) = progress_opt {
                                ui.label(egui::RichText::new(format!("{}% · {lbl}", (pct * 100.0).round() as i32)).size(11.0).color(p.accent));
                            } else {
                                let btn_txt = if info_opt.is_some() {
                                    crate::i18n::t(app.lang, "Güncelle", "Update")
                                } else {
                                    crate::i18n::t(app.lang, "Kur", "Install")
                                };
                                if secondary_button(ui, Some(icons::DOWNLOAD_SIMPLE), btn_txt, p).clicked() {
                                    app.install_tool_async(kind);
                                }
                            }
                        });
                    });
                    if let Some((pct, _)) = progress_opt {
                        ui.add_space(4.0);
                        ui.add(egui::ProgressBar::new(pct).desired_height(5.0));
                    }
                });
            ui.add_space(4.0);
        }

        ui.add_space(4.0);
        egui::CollapsingHeader::new(
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Gelişmiş: Özel Araç Yolları",
                "Advanced: Custom Tool Paths",
            ))
            .size(12.0)
            .color(p.text_secondary),
        )
        .show(ui, |ui| {
            ui.label(egui::RichText::new(crate::i18n::t(app.lang, "Özel FFmpeg yolu", "Custom FFmpeg path")).size(12.0).color(p.text_secondary));
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 92.0).max(150.0);
                if ui
                    .add(egui::TextEdit::singleline(&mut app.settings_draft.custom_ffmpeg_path).desired_width(w).hint_text(crate::i18n::t(app.lang, "Otomatik algıla", "Auto-detect")))
                    .changed()
                {
                    app.settings_draft.dirty = true;
                }
                if secondary_button(ui, None, crate::i18n::t(app.lang, "Seç", "Browse"), p).clicked() {
                    app.pick_tool_exe(true);
                }
            });

            ui.add_space(6.0);
            ui.label(egui::RichText::new(crate::i18n::t(app.lang, "Özel yt-dlp yolu", "Custom yt-dlp path")).size(12.0).color(p.text_secondary));
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 92.0).max(150.0);
                if ui
                    .add(egui::TextEdit::singleline(&mut app.settings_draft.custom_ytdlp_path).desired_width(w).hint_text(crate::i18n::t(app.lang, "Otomatik algıla", "Auto-detect")))
                    .changed()
                {
                    app.settings_draft.dirty = true;
                }
                if secondary_button(ui, None, crate::i18n::t(app.lang, "Seç", "Browse"), p).clicked() {
                    app.pick_tool_exe(false);
                }
            });

            ui.add_space(6.0);
            ui.label(egui::RichText::new(crate::i18n::t(app.lang, "Özel Deno yolu", "Custom Deno path")).size(12.0).color(p.text_secondary));
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 92.0).max(150.0);
                if ui
                    .add(egui::TextEdit::singleline(&mut app.settings_draft.custom_deno_path).desired_width(w).hint_text(crate::i18n::t(app.lang, "Otomatik algıla", "Auto-detect")))
                    .changed()
                {
                    app.settings_draft.dirty = true;
                }
                if secondary_button(ui, None, crate::i18n::t(app.lang, "Seç", "Browse"), p).clicked() {
                    app.pick_deno_exe();
                }
            });
        });

        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Tamamlanınca çalıştırılacak komut (%file%, %dir%, %name% — kabuksuz)",
                "Post-complete command (%file%, %dir%, %name% — shell-free)",
            ))
            .size(12.0)
            .color(p.text_secondary),
        );
        if ui
            .add(egui::TextEdit::singleline(&mut app.settings_draft.post_complete_command).desired_width(f32::INFINITY).hint_text(crate::i18n::t(app.lang, "İsteğe bağlı", "Optional")))
            .changed()
        {
            app.settings_draft.dirty = true;
        }
    });

    // Host limits card
    card_frame(p).show(ui, |ui| {
        ui.horizontal(|ui| {
            section_label(ui, crate::i18n::t(app.lang, "SUNUCU BAĞLANTI LİMİTLERİ", "LEARNED HOST LIMITS"), p);
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if secondary_button(ui, Some(icons::TRASH), crate::i18n::t(app.lang, "Tümünü sıfırla", "Reset all"), p).clicked() {
                    let _ = app.manager.reset_all_host_limits();
                    app.host_limits_list.clear();
                }
            });
        });
        if app.host_limits_list.is_empty() {
            ui.label(egui::RichText::new(crate::i18n::t(app.lang, "Kayıtlı limit yok.", "No throttled hosts recorded.")).size(12.0).color(p.text_muted));
        } else {
            let list = app.host_limits_list.clone();
            for hl in list {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(format!("{} · max {}", hl.host, hl.max_connections)).size(12.0).color(p.text_primary));
                    if secondary_button(ui, None, crate::i18n::t(app.lang, "Sıfırla", "Reset"), p).clicked() {
                        let _ = app.manager.reset_host_limit(&hl.host);
                        app.refresh_diagnostics_async();
                    }
                });
            }
        }
    });

    // Data & Maintenance card
    card_frame(p).show(ui, |ui| {
        section_label(ui, crate::i18n::t(app.lang, "VERİ & BAKIM", "DATA & MAINTENANCE"), p);
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if secondary_button(ui, Some(icons::ARROW_UP), crate::i18n::t(app.lang, "Listeyi dışa aktar", "Export list"), p).clicked() {
                app.export_list();
            }
            if secondary_button(ui, Some(icons::ARROW_DOWN), crate::i18n::t(app.lang, "Listeyi içe aktar", "Import list"), p).clicked() {
                app.import_list();
            }
            if secondary_button(ui, Some(icons::BROOM), crate::i18n::t(app.lang, "Eksik kayıtları temizle", "Remove missing"), p).clicked() {
                app.remove_missing_files();
            }
            if secondary_button(ui, Some(icons::DATABASE), crate::i18n::t(app.lang, "Veritabanını optimize et", "Optimize DB"), p).clicked() {
                match app.manager.maintain_db() {
                    Ok(res) => app.push_toast(super::widgets::ToastKind::Success, format!("DB: {res}")),
                    Err(err) => app.push_toast(super::widgets::ToastKind::Error, err.to_string()),
                }
            }
        });
    });

    // In-app diagnostics log viewer
    card_frame(p).show(ui, |ui| {
        let logs = crate::platform::recent_logs();
        ui.horizontal(|ui| {
            section_label(ui, crate::i18n::t(app.lang, "TEŞHİS GÜNLÜĞÜ", "DIAGNOSTICS LOG"), p);
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if secondary_button(ui, Some(icons::TRASH), crate::i18n::t(app.lang, "Temizle", "Clear"), p).clicked() {
                    crate::platform::clear_logs();
                }
                if secondary_button(ui, Some(icons::COPY), crate::i18n::t(app.lang, "Kopyala", "Copy"), p).clicked() {
                    let dump: String = logs
                        .iter()
                        .map(|e| format!("[{}] {} ({}) {}", e.timestamp, e.level, e.module, e.message))
                        .collect::<Vec<_>>()
                        .join("\n");
                    crate::platform::write_clipboard(&dump);
                }
            });
        });
        ui.add_space(4.0);
        ScrollArea::vertical()
            .id_salt("mdm_log_scroll")
            .max_height(130.0)
            .show(ui, |ui| {
                if logs.is_empty() {
                    ui.label(egui::RichText::new("—").size(11.0).color(p.text_muted));
                } else {
                    for e in logs.iter().rev().take(80) {
                        ui.label(
                            egui::RichText::new(format!("[{}] {} ({}) {}", e.timestamp, e.level, e.module, e.message))
                                .font(FontId::monospace(10.5))
                                .color(if e.level == "ERROR" { p.danger } else if e.level == "WARN" { p.warning } else { p.text_secondary }),
                        );
                    }
                }
            });
    });
}

fn tab_about(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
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
                let mode_badge = if mdm_proto::portable::is_portable() {
                    crate::i18n::t(app.lang, "Portable Mod", "Portable Mode")
                } else {
                    crate::i18n::t(app.lang, "Kurulu Mod", "Installed Mode")
                };
                ui.label(
                    egui::RichText::new(format!(
                        "v{}  ·  {mode_badge}  ·  GPL-3.0-or-later",
                        env!("CARGO_PKG_VERSION")
                    ))
                    .size(12.0)
                    .color(p.text_secondary),
                );
            });
        });
        ui.add_space(10.0);
        let update_tag = app
            .latest_release
            .as_ref()
            .filter(|r| r.is_newer_than_current())
            .map(|r| r.tag.clone());
        let has_update_avail = update_tag.is_some();
        ui.horizontal_wrapped(|ui| {
            if let Some(ref rel_tag) = update_tag {
                if app.app_update_progress.is_none()
                    && primary_button(
                        ui,
                        Some(icons::DOWNLOAD_SIMPLE),
                        &if app.lang.is_en() {
                            format!("Download & Install {rel_tag}")
                        } else {
                            format!("{rel_tag} İndir ve Yükle")
                        },
                        p,
                    )
                    .clicked()
                {
                    app.start_app_update_async();
                }
            }
            if secondary_button(
                ui,
                Some(icons::ARROWS_CLOCKWISE),
                crate::i18n::t(app.lang, "Güncellemeleri kontrol et", "Check for updates"),
                p,
            )
            .clicked()
            {
                app.check_for_updates_async();
            }
            if secondary_button(
                ui,
                Some(icons::FOLDER_OPEN),
                crate::i18n::t(app.lang, "Veri klasörünü aç", "Open data folder"),
                p,
            )
            .clicked()
            {
                crate::platform::open_path(&crate::data_dir().to_string_lossy());
            }
            if secondary_button(
                ui,
                Some(icons::GLOBE),
                "GitHub Releases",
                p,
            )
            .clicked()
            {
                let url = app
                    .latest_release
                    .as_ref()
                    .map(|r| r.html_url.as_str())
                    .unwrap_or("https://github.com/aey-dev/mdm/releases");
                crate::platform::open_http_url(url);
            }
        });
        if let Some((pct, ref lbl)) = app.app_update_progress {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(format!("{}% · {lbl}", (pct * 100.0).round() as i32)).size(11.5).color(p.accent));
            ui.add(egui::ProgressBar::new(pct).desired_height(6.0));
        }
        if let Some(ref st) = app.update_status {
            ui.add_space(6.0);
            let col = if has_update_avail { p.accent } else { p.success };
            ui.label(egui::RichText::new(st).size(12.0).color(col));
        }
        if let Some(ref rel) = app.latest_release {
            if !rel.notes.is_empty() {
                ui.add_space(6.0);
                Frame::new()
                    .fill(p.surface_subtle)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ScrollArea::vertical()
                            .id_salt("mdm_release_notes_scroll")
                            .max_height(110.0)
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(format!("{}\n{}", rel.tag, rel.notes))
                                        .size(11.5)
                                        .color(p.text_secondary),
                                );
                            });
                    });
            }
        }
        ui.add_space(8.0);
        if toggle_row(
            ui,
            crate::i18n::t(app.lang, "Açılışta güncelleme kontrolü (isteğe bağlı)", "Check for updates on startup (optional)"),
            crate::i18n::t(app.lang, "GitHub Releases üzerinden yeni sürüm bilgisini kontrol eder; siz onaylamadan dosya indirmez.", "Checks latest GitHub release metadata; never downloads files without your click."),
            &mut app.settings_draft.check_updates_on_start,
            p,
        ) {
            let val = app.settings_draft.check_updates_on_start;
            app.save_instant_settings(|s| s.check_updates_on_start = val);
        }
        ui.add_space(8.0);
        Frame::new()
            .fill(p.surface_subtle)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new("Pure Rust · egui + glow · Named Pipe IPC · SQLite WAL · Schannel TLS\nFonts: Inter v4.1 (SIL OFL-1.1) · Icons: Phosphor Icons (MIT)")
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

fn theme_card(
    ui: &mut Ui,
    mode: ThemeMode,
    active: bool,
    lang: crate::i18n::Lang,
    p: &ThemePalette,
) -> bool {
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
        mode.label_lang(lang),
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
