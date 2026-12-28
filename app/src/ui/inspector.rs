use egui::{Align, FontId, Frame, Margin, ScrollArea, Stroke, Ui, Vec2};
use egui_phosphor::regular as icons;

use crate::engine::DownloadView;

use super::format::{
    format_bytes, format_eta_lang, format_speed, format_status_short_lang, percent_text_lang,
    progress_ratio,
};
use super::theme::{bold_family, icon_rich, semibold_family};
use super::widgets::{
    card_frame, danger_button, file_type_badge, icon_button, progress_bar, secondary_button,
    smooth_ratio,
    segment_bar, speed_sparkline, status_pill,
};
use super::{MdmApp, RowAction};

pub fn show_inspector(ui: &mut Ui, app: &mut MdmApp, item: &DownloadView) {
    let p = app.palette;
    let inspector_frame = Frame::new()
        .fill(p.canvas)
        .inner_margin(Margin::symmetric(14, 10));

    egui::Panel::right("mdm_inspector")
        .exact_size(324.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(inspector_frame)
        .show(ui, |ui| {
            let panel_rect = ui.max_rect().expand2(Vec2::new(14.0, 10.0));
            ui.painter().line_segment(
                [
                    egui::pos2(panel_rect.left(), panel_rect.top()),
                    egui::pos2(panel_rect.left(), panel_rect.bottom()),
                ],
                Stroke::new(1.0, p.border),
            );

            // Header with icon, filename, close button
            ui.horizontal(|ui| {
                file_type_badge(ui, &item.filename, 38.0, &p);
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - 32.0);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&item.filename)
                                .font(FontId::new(13.5, semibold_family()))
                                .color(p.text_primary),
                        )
                        .wrap(),
                    );
                    status_pill(
                        ui,
                        &item.status,
                        format_status_short_lang(&item.status, app.lang),
                        &p,
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| {
                    if icon_button(
                        ui,
                        icons::X,
                        crate::i18n::t(app.lang, "Paneli kapat (Esc)", "Close panel (Esc)"),
                        false,
                        26.0,
                        &p,
                    )
                    .clicked()
                    {
                        app.inspector_open = false;
                    }
                });
            });

            ui.add_space(10.0);

            // Primary action strip
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                match item.status.as_str() {
                    "downloading" | "queued" => {
                        if secondary_button(
                            ui,
                            Some(icons::PAUSE),
                            crate::i18n::t(app.lang, "Duraklat", "Pause"),
                            &p,
                        )
                        .clicked()
                        {
                            app.perform_row_action(&item.id, RowAction::Pause);
                        }
                    }
                    "paused" | "error" => {
                        if super::widgets::primary_button(
                            ui,
                            Some(icons::PLAY),
                            crate::i18n::t(app.lang, "Sürdür", "Resume"),
                            &p,
                        )
                        .clicked()
                        {
                            app.perform_row_action(&item.id, RowAction::Resume);
                        }
                    }
                    "completed" => {
                        if super::widgets::primary_button(
                            ui,
                            Some(icons::ARROW_SQUARE_OUT),
                            crate::i18n::t(app.lang, "Dosyayı aç", "Open file"),
                            &p,
                        )
                        .clicked()
                        {
                            app.perform_row_action(&item.id, RowAction::Open);
                        }
                    }
                    _ => {}
                }
                if icon_button(
                    ui,
                    icons::FOLDER_OPEN,
                    crate::i18n::t(app.lang, "Klasörde göster", "Show in folder"),
                    false,
                    32.0,
                    &p,
                )
                .clicked()
                {
                    app.perform_row_action(&item.id, RowAction::Reveal);
                }
                if icon_button(
                    ui,
                    icons::COPY,
                    crate::i18n::t(app.lang, "URL kopyala", "Copy URL"),
                    false,
                    32.0,
                    &p,
                )
                .clicked()
                {
                    app.perform_row_action(&item.id, RowAction::CopyUrl);
                }
                if icon_button(
                    ui,
                    icons::ARROWS_CLOCKWISE,
                    crate::i18n::t(app.lang, "Linki yenile…", "Refresh link…"),
                    false,
                    32.0,
                    &p,
                )
                .clicked()
                {
                    app.perform_row_action(&item.id, RowAction::Refresh);
                }
                if icon_button(
                    ui,
                    icons::TRASH,
                    crate::i18n::t(app.lang, "Listeden sil", "Remove from list"),
                    true,
                    32.0,
                    &p,
                )
                .clicked()
                {
                    app.perform_row_action(&item.id, RowAction::Remove);
                }
            });

            ui.add_space(10.0);

            ScrollArea::vertical()
                .id_salt("mdm_inspector_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;

                    // Progress & Live Telemetry Card
                    let status_color = match item.status.as_str() {
                        "completed" => p.success,
                        "paused" => p.warning,
                        "error" => p.danger,
                        _ => p.accent_solid,
                    };
                    let ratio = progress_ratio(item);
                    card_frame(&p).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(percent_text_lang(item, app.lang))
                                    .font(FontId::new(22.0, bold_family()))
                                    .color(p.text_primary),
                            );
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} / {}",
                                        format_bytes(Some(item.downloaded)),
                                        format_bytes(item.total_size)
                                    ))
                                    .font(FontId::new(12.0, super::theme::medium_family()))
                                    .color(p.text_secondary),
                                );
                            });
                        });
                        ui.add_space(4.0);
                        let bar_w = ui.available_width();
                        let shown = smooth_ratio(
                            ui.ctx(),
                            egui::Id::unique(("inspector_bar", item.id.as_str())),
                            ratio,
                            bar_w,
                        );
                        progress_bar(ui, bar_w, 4.5, shown, status_color, &p);

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            stat_mini(
                                ui,
                                crate::i18n::t(app.lang, "Hız", "Speed"),
                                &format_speed(item.speed_bps),
                                &p,
                            );
                            ui.add_space(14.0);
                            stat_mini(
                                ui,
                                crate::i18n::t(app.lang, "Kalan süre", "Remaining"),
                                &format_eta_lang(item.eta_secs, app.lang),
                                &p,
                            );
                            ui.add_space(14.0);
                            stat_mini(
                                ui,
                                crate::i18n::t(app.lang, "Bağlantı", "Connections"),
                                &item.connections.to_string(),
                                &p,
                            );
                        });

                        // Speed sparkline when downloading or we have samples
                        if let Some(samples) = app.per_item_speed_samples.get(&item.id) {
                            if samples.iter().any(|&v| v > 0) || item.status == "downloading" {
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new(crate::i18n::t(app.lang, "CANLI HIZ", "LIVE SPEED"))
                                        .font(FontId::new(10.0, semibold_family()))
                                        .color(p.text_muted),
                                );
                                ui.add_space(2.0);
                                speed_sparkline(
                                    ui,
                                    samples,
                                    ui.available_width(),
                                    54.0,
                                    status_color,
                                    &p,
                                );
                            }
                        }

                        // Live multi-segment chunk progress bar
                        let segments = &app.selected_segments;
                        if let Some(total) = item.total_size {
                            if total > 0 && !segments.is_empty() {
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    let seg_title = if app.lang.is_en() {
                                        format!("SEGMENTS ({})", segments.len())
                                    } else {
                                        format!("PARÇALAR ({})", segments.len())
                                    };
                                    ui.label(
                                        egui::RichText::new(seg_title)
                                            .font(FontId::new(10.0, semibold_family()))
                                            .color(p.text_muted),
                                    );
                                });
                                ui.add_space(2.0);
                                segment_bar(
                                    ui,
                                    total,
                                    segments,
                                    ui.available_width(),
                                    14.0,
                                    status_color,
                                    &p,
                                );
                            }
                        }
                    });

                    // Error guidance card (localized + honors item.error_action + raw error toggle)
                    if item.status == "error" {
                        let guidance = crate::engine::errors::describe_error_text_lang(
                            item.error.as_deref().unwrap_or(""),
                            app.lang,
                        );
                        let err_frame = Frame::new()
                            .fill(p.danger_bg)
                            .stroke(Stroke::new(
                                1.0,
                                egui::Color32::from_rgba_unmultiplied(
                                    p.danger.r(),
                                    p.danger.g(),
                                    p.danger.b(),
                                    90,
                                ),
                            ))
                            .corner_radius(egui::CornerRadius::same(12))
                            .inner_margin(Margin::same(14));
                        err_frame.show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(icon_rich(icons::WARNING_CIRCLE, 15.0, p.danger));
                                let title = item
                                    .error_title
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(&guidance.title);
                                ui.label(
                                    egui::RichText::new(title)
                                        .font(FontId::new(12.5, semibold_family()))
                                        .color(p.danger),
                                );
                            });
                            let sol = item
                                .error_solution
                                .as_deref()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(&guidance.solution);
                            if !sol.is_empty() {
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(sol)
                                            .size(12.0)
                                            .color(p.text_primary),
                                    )
                                    .wrap(),
                                );
                            }
                            if let Some(raw) = item.error.as_deref().filter(|s| !s.is_empty()) {
                                let toggle_lbl = if app.inspector_show_raw_error {
                                    crate::i18n::t(app.lang, "Ham hatayı gizle", "Hide raw error")
                                } else {
                                    crate::i18n::t(app.lang, "Ham hatayı göster", "Show raw error")
                                };
                                if ui.small_button(toggle_lbl).clicked() {
                                    app.inspector_show_raw_error = !app.inspector_show_raw_error;
                                }
                                if app.inspector_show_raw_error {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(raw)
                                                .font(FontId::monospace(10.5))
                                                .color(p.text_secondary),
                                        )
                                        .wrap(),
                                    );
                                }
                            }
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                let primary_act = match item.error_action.as_deref() {
                                    Some("editAuth") => crate::engine::errors::ErrorAction::EditAuth,
                                    Some("refreshLink") => crate::engine::errors::ErrorAction::RefreshLink,
                                    Some("openSettings") => crate::engine::errors::ErrorAction::OpenSettings,
                                    Some("checkDisk") => crate::engine::errors::ErrorAction::CheckDisk,
                                    Some("openInBrowser") => crate::engine::errors::ErrorAction::OpenInBrowser,
                                    _ => guidance.action,
                                };
                                if danger_button(
                                    ui,
                                    Some(icons::ARROW_CLOCKWISE),
                                    crate::i18n::t(app.lang, "Yeniden dene", "Retry"),
                                    &p,
                                )
                                .clicked()
                                {
                                    app.perform_row_action(&item.id, RowAction::Retry);
                                }
                                if primary_act == crate::engine::errors::ErrorAction::EditAuth {
                                    if secondary_button(
                                        ui,
                                        Some(icons::LOCK_KEY),
                                        crate::i18n::t(app.lang, "Kimlik gir", "Enter credentials"),
                                        &p,
                                    )
                                    .clicked()
                                    {
                                        app.auth_modal = Some((item.id.clone(), String::new(), String::new(), item.error.as_deref().is_some_and(|e| e.contains("407"))));
                                    }
                                } else if primary_act == crate::engine::errors::ErrorAction::OpenSettings
                                    || primary_act == crate::engine::errors::ErrorAction::CheckDisk
                                {
                                    if secondary_button(
                                        ui,
                                        Some(icons::GEAR),
                                        crate::i18n::t(app.lang, "Ayarlar", "Settings"),
                                        &p,
                                    )
                                    .clicked()
                                    {
                                        app.nav = super::NavSection::Settings;
                                    }
                                } else if primary_act == crate::engine::errors::ErrorAction::OpenInBrowser {
                                    if secondary_button(
                                        ui,
                                        Some(icons::GLOBE),
                                        crate::i18n::t(app.lang, "Tarayıcıda aç", "Open in browser"),
                                        &p,
                                    )
                                    .clicked()
                                    {
                                        let target_url = item.source_url.as_deref().unwrap_or(&item.url);
                                        crate::platform::open_http_url(target_url);
                                    }
                                } else if secondary_button(
                                    ui,
                                    Some(icons::ARROWS_CLOCKWISE),
                                    crate::i18n::t(app.lang, "Link yenile", "Refresh link"),
                                    &p,
                                )
                                .clicked()
                                {
                                    app.perform_row_action(&item.id, RowAction::Refresh);
                                }
                            });
                        });
                    }

                    // Metadata & details card (v0.3.0: inline edit + on-demand hash computation)
                    card_frame(&p).show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(crate::i18n::t(app.lang, "AYRINTILAR", "DETAILS"))
                                .font(FontId::new(10.0, semibold_family()))
                                .color(p.text_muted),
                        );
                        ui.add_space(6.0);

                        detail_row(ui, crate::i18n::t(app.lang, "Kayıt yolu", "Path"), &item.dest_path, &p);
                        if secondary_button(ui, Some(icons::FOLDER_OPEN), crate::i18n::t(app.lang, "Klasörde aç", "Show in folder"), &p)
                            .clicked()
                        {
                            app.perform_row_action(&item.id, RowAction::Reveal);
                        }

                        ui.add_space(8.0);
                        detail_row(ui, crate::i18n::t(app.lang, "Kaynak bağlantı", "Source URL"), &item.url, &p);
                        if !item.final_url.is_empty() && item.final_url != item.url {
                            detail_row(ui, crate::i18n::t(app.lang, "Son adres", "Final URL"), &item.final_url, &p);
                        }
                        if secondary_button(ui, Some(icons::COPY), crate::i18n::t(app.lang, "Bağlantıyı kopyala", "Copy URL"), &p)
                            .clicked()
                        {
                            app.perform_row_action(&item.id, RowAction::CopyUrl);
                        }

                        ui.add_space(8.0);
                        // Inline Queue / Category / Speed Limit editing
                        if !app.queues.is_empty() {
                            let cur_q = item.queue_id.clone().unwrap_or_else(|| "default".into());
                            let cur_qname = app
                                .queues
                                .iter()
                                .find(|q| q.id == cur_q)
                                .map(|q| crate::i18n::queue_display_name(app.lang, &q.id, &q.name))
                                .unwrap_or_else(|| cur_q.clone());
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(crate::i18n::t(app.lang, "Kuyruk:", "Queue:")).size(11.5).color(p.text_muted));
                                egui::ComboBox::from_id_salt("insp_queue_cb")
                                    .width(160.0)
                                    .selected_text(cur_qname)
                                    .show_ui(ui, |ui| {
                                        for q in &app.queues.clone() {
                                            let qlbl = crate::i18n::queue_display_name(app.lang, &q.id, &q.name);
                                            if ui.selectable_label(cur_q == q.id, qlbl).clicked() {
                                                let _ = app.manager.update_download_settings(
                                                    &item.id,
                                                    Some(&q.id),
                                                    item.category_id.as_deref(),
                                                    item.priority,
                                                    item.connections,
                                                    item.speed_limit_bps,
                                                    item.expected_checksum.as_deref(),
                                                );
                                                app.refresh_snapshot_now();
                                            }
                                        }
                                    });
                            });
                        }
                        if !app.categories.is_empty() {
                            let cur_c = item.category_id.clone().unwrap_or_default();
                            let cur_cname = app.categories.iter().find(|c| c.id == cur_c).map(|c| crate::i18n::category_display_name(app.lang, &c.id, &c.name)).unwrap_or_else(|| "—".into());
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(crate::i18n::t(app.lang, "Kategori:", "Category:")).size(11.5).color(p.text_muted));
                                egui::ComboBox::from_id_salt("insp_cat_cb")
                                    .width(160.0)
                                    .selected_text(cur_cname)
                                    .show_ui(ui, |ui| {
                                        for c in &app.categories.clone() {
                                            let lbl = crate::i18n::category_display_name(app.lang, &c.id, &c.name);
                                            if ui.selectable_label(cur_c == c.id, lbl).clicked() {
                                                let _ = app.manager.update_download_settings(
                                                    &item.id,
                                                    item.queue_id.as_deref(),
                                                    Some(&c.id),
                                                    item.priority,
                                                    item.connections,
                                                    item.speed_limit_bps,
                                                    item.expected_checksum.as_deref(),
                                                );
                                                app.refresh_snapshot_now();
                                            }
                                        }
                                    });
                            });
                        }

                        ui.add_space(6.0);
                        let speed_source = (item.id.clone(), item.speed_limit_bps);
                        if app.inspector_speed_source.as_ref() != Some(&speed_source) {
                            app.inspector_edit_speed_kbps = (item.speed_limit_bps / 1024).to_string();
                            app.inspector_speed_source = Some(speed_source);
                        }
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(crate::i18n::t(app.lang, "Hız limiti (KB/s):", "Speed limit (KB/s):")).size(11.5).color(p.text_muted));
                            ui.add(egui::TextEdit::singleline(&mut app.inspector_edit_speed_kbps).desired_width(68.0).hint_text("0"))
                                .on_hover_text(crate::i18n::t(app.lang, "0 = limitsiz", "0 = unlimited"));
                            if secondary_button(ui, None, crate::i18n::t(app.lang, "Uygula", "Apply"), &p).clicked() {
                                if let Ok(kb) = app.inspector_edit_speed_kbps.trim().parse::<u64>() {
                                    app.set_row_speed_limit(&item.id, kb.saturating_mul(1024));
                                }
                            }
                        });

                        ui.add_space(8.0);
                        let chk_text = item
                            .expected_checksum
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(crate::i18n::t(app.lang, "Tanımlanmadı", "Not set"));
                        detail_row(ui, "Checksum", chk_text, &p);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut app.inspector_edit_checksum)
                                    .desired_width(175.0)
                                    .hint_text("sha256:..."),
                            );
                            if secondary_button(ui, None, crate::i18n::t(app.lang, "Kaydet", "Save"), &p).clicked() {
                                let cs = app.inspector_edit_checksum.trim();
                                let cs_opt = if cs.is_empty() { None } else { Some(cs) };
                                let _ = app.manager.update_download_settings(
                                    &item.id,
                                    item.queue_id.as_deref(),
                                    item.category_id.as_deref(),
                                    item.priority,
                                    item.connections,
                                    item.speed_limit_bps,
                                    cs_opt,
                                );
                                app.refresh_snapshot_now();
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.add_enabled_ui(
                                item.status == "completed"
                                    && item
                                        .expected_checksum
                                        .as_deref()
                                        .is_some_and(|s| !s.trim().is_empty()),
                                |ui| {
                                    if secondary_button(
                                        ui,
                                        Some(icons::SHIELD_CHECK),
                                        crate::i18n::t(app.lang, "Doğrula", "Verify"),
                                        &p,
                                    )
                                    .clicked()
                                    {
                                        app.perform_row_action(&item.id, RowAction::Checksum);
                                    }
                                },
                            );
                            ui.add_enabled_ui(item.status == "completed", |ui| {
                                if secondary_button(
                                    ui,
                                    Some(icons::FINGERPRINT),
                                    crate::i18n::t(app.lang, "Hash hesapla", "Compute hashes"),
                                    &p,
                                )
                                .clicked()
                                {
                                    app.compute_hashes_async(item.id.clone());
                                }
                            });
                        });
                        if let Some((ref hid, ref s256, ref s1, ref md5)) = app.computed_hashes {
                            if hid == &item.id {
                                ui.add_space(6.0);
                                detail_row(ui, "SHA-256", s256, &p);
                                detail_row(ui, "SHA-1", s1, &p);
                                detail_row(ui, "MD5", md5, &p);
                            }
                        }

                        if item.content_type.is_some() || item.etag.is_some() || item.last_modified.is_some() {
                            ui.add_space(6.0);
                            if let Some(ref ct) = item.content_type {
                                detail_row(ui, "MIME", ct, &p);
                            }
                            if let Some(ref et) = item.etag {
                                detail_row(ui, "ETag", et, &p);
                            }
                            if let Some(ref lm) = item.last_modified {
                                detail_row(ui, "Last-Modified", lm, &p);
                            }
                        }
                    });
                });
        });
}

fn stat_mini(ui: &mut Ui, label: &str, value: &str, p: &super::theme::ThemePalette) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(egui::RichText::new(label).size(10.5).color(p.text_muted));
        ui.label(
            egui::RichText::new(value)
                .font(FontId::new(12.5, semibold_family()))
                .color(p.text_primary),
        );
    });
}

fn detail_row(ui: &mut Ui, label: &str, value: &str, p: &super::theme::ThemePalette) {
    ui.label(egui::RichText::new(label).size(11.0).color(p.text_muted));
    ui.add(
        egui::Label::new(
            egui::RichText::new(value)
                .font(FontId::monospace(11.0))
                .color(p.text_secondary),
        )
        .wrap(),
    );
    ui.add_space(4.0);
}
