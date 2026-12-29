use egui::epaint::Shadow;
use egui::{
    Align, Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Margin, Order,
    Popup, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use egui_phosphor::regular as icons;

use crate::engine::errors::{describe_error_text_lang, ErrorAction};
use crate::engine::DownloadView;

use super::format::{
    format_bytes, format_eta_lang, format_power_action_lang, format_speed,
    format_status_short_lang, progress_ratio, size_text,
};
use super::theme::{
    bold_family, icon_family, icon_rich, icon_text_job, medium_family, semibold_family,
    ThemePalette,
};
use super::widgets::{
    danger_button, filter_chip, icon_button, paint_checkbox, paint_file_type_badge,
    paint_indeterminate_bar, paint_progress_bar, paint_status_pill, primary_button,
    secondary_button, smooth_ratio,
};
use super::{MdmApp, NavSection, RowAction, SortCol};

/// Room the "New Download" button needs next to the title, including gaps.
const HEADER_NEW_BUTTON_W: f32 = 170.0;
/// Room for every header control on one row, with a usable search box.
const HEADER_CONTROLS_W: f32 = 560.0;
/// Room for the tools plus a usable search box on the second row.
const HEADER_SECOND_ROW_W: f32 = 400.0;
/// Room for the sort dropdown and direction button.
const SORT_CONTROLS_W: f32 = 140.0;
/// Room for the sort controls when the dropdown shrinks to an icon.
const SORT_COMPACT_W: f32 = 64.0;
/// Room for the labelled "Retry failed" button in the longer language.
const RETRY_FAILED_W: f32 = 190.0;

pub fn show_downloads(ui: &mut Ui, app: &mut MdmApp) {
    let p = app.palette;

    let lang = app.lang;

    // Resolve active view title + count
    let (title, total_count, active_count) = match &app.nav {
        NavSection::Queue(qid) => {
            let name = app
                .queues
                .iter()
                .find(|q| q.id == *qid)
                .map(|q| crate::i18n::queue_display_name(lang, &q.id, &q.name))
                .unwrap_or_else(|| crate::i18n::t(lang, "Kuyruk", "Queue").into());
            let cnt = app
                .snapshot
                .iter()
                .filter(|d| d.status != "cancelled" && d.queue_id.as_deref() == Some(qid.as_str()))
                .count();
            (name, cnt, 0)
        }
        NavSection::Category(cid) => {
            let name = app
                .categories
                .iter()
                .find(|c| c.id == *cid)
                .map(|c| crate::i18n::category_display_name(lang, &c.id, &c.name))
                .unwrap_or_else(|| crate::i18n::t(lang, "Kategori", "Category").into());
            let cnt = app
                .snapshot
                .iter()
                .filter(|d| {
                    d.status != "cancelled" && d.category_id.as_deref() == Some(cid.as_str())
                })
                .count();
            (name, cnt, 0)
        }
        _ => {
            let cnt = app
                .snapshot
                .iter()
                .filter(|d| d.status != "cancelled")
                .count();
            let dl_cnt = app
                .snapshot
                .iter()
                .filter(|d| d.status == "downloading")
                .count();
            (
                crate::i18n::t(lang, "İndirmeler", "Downloads").to_string(),
                cnt,
                dl_cnt,
            )
        }
    };

    let inner_margin = Margin {
        left: 24,
        right: 24,
        top: 4,
        bottom: 8,
    };
    Frame::new()
        .fill(Color32::TRANSPARENT)
        .inner_margin(inner_margin)
        .show(ui, |ui| {
            let sub = if active_count > 0 {
                if lang.is_en() {
                    format!("{total_count} items · {active_count} active")
                } else {
                    format!("{total_count} öğe · {active_count} aktif")
                }
            } else if lang.is_en() {
                format!("{total_count} items")
            } else {
                format!("{total_count} öğe")
            };
            let title_font = FontId::new(20.0, bold_family());
            let sub_font = FontId::new(12.0, medium_family());
            let text_w = |text: &str, font: &FontId| {
                ui.painter()
                    .layout_no_wrap(text.to_owned(), font.clone(), p.text_primary)
                    .size()
                    .x
            };
            let sub_w = text_w(&sub, &sub_font);
            // When the title and all controls cannot share one row (narrow window or
            // open inspector), search and tools move to a second row.
            let title_w = text_w(&title, &title_font);
            let compact = ui.available_width() < title_w + sub_w + HEADER_CONTROLS_W;
            // The title matters more than the item count when both do not fit.
            let show_sub = ui.available_width() >= title_w + sub_w + HEADER_NEW_BUTTON_W;
            let sub_w = if show_sub { sub_w } else { 0.0 };

            // Single uniform 32px-aligned header row
            ui.horizontal(|ui| {
                ui.set_min_height(34.0);
                let title_max = (ui.available_width() - sub_w - HEADER_NEW_BUTTON_W).max(60.0);
                ui.scope(|ui| {
                    ui.set_max_width(title_max);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(title)
                                .font(title_font)
                                .color(p.text_primary),
                        )
                        .truncate(),
                    );
                });
                if show_sub {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(sub).font(sub_font).color(p.text_muted));
                }

                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    if primary_button(
                        ui,
                        Some(icons::PLUS),
                        crate::i18n::t(app.lang, "Yeni İndirme", "New Download"),
                        &p,
                    )
                    .clicked()
                    {
                        app.open_new_dialog();
                    }

                    if !compact {
                        header_tools(ui, app, &p);
                        header_search(ui, app, &p, 220.0);
                    }
                });
            });

            if compact {
                // Too narrow even for search next to the tools: give search its own row.
                let split_search = ui.available_width() < HEADER_SECOND_ROW_W;
                ui.add_space(8.0);
                if split_search {
                    ui.horizontal(|ui| header_search(ui, app, &p, f32::INFINITY));
                    ui.add_space(4.0);
                }
                ui.horizontal(|ui| {
                    ui.set_min_height(34.0);
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        header_tools(ui, app, &p);
                        if !split_search {
                            header_search(ui, app, &p, f32::INFINITY);
                        }
                    });
                });
            }

            ui.add_space(12.0);

            // Clean neutral filter pills + compact sort dropdown (localized)
            let counts = app.status_counts();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.spacing_mut().item_spacing.y = 4.0;
                let chips = [
                    ("all", crate::i18n::t(app.lang, "Tümü", "All"), counts.all),
                    ("downloading", crate::i18n::t(app.lang, "İndiriliyor", "Downloading"), counts.downloading),
                    ("queued", crate::i18n::t(app.lang, "Kuyrukta", "Queued"), counts.queued),
                    ("paused", crate::i18n::t(app.lang, "Duraklatıldı", "Paused"), counts.paused),
                    ("completed", crate::i18n::t(app.lang, "Tamamlandı", "Completed"), counts.completed),
                    ("error", crate::i18n::t(app.lang, "Hata", "Failed"), counts.error),
                ];
                for (id, label, count) in chips {
                    if filter_chip(ui, label, count, app.status_filter == id, &p).clicked() {
                        app.status_filter = id.to_string();
                    }
                }
                if counts.error > 1 {
                    let label = crate::i18n::t(app.lang, "Hataları yeniden dene", "Retry failed");
                    let roomy =
                        ui.available_size_before_wrap().x >= RETRY_FAILED_W + SORT_CONTROLS_W;
                    let retry = if roomy {
                        secondary_button(ui, Some(icons::ARROW_CLOCKWISE), label, &p)
                    } else {
                        icon_button(ui, icons::ARROW_CLOCKWISE, label, false, 28.0, &p)
                    };
                    if retry.clicked() {
                        app.retry_all_failed();
                    }
                }

                // Tight row (open inspector): the dropdown becomes an icon menu
                // instead of dropping to a line of its own.
                let sort_room = ui.available_size_before_wrap().x;
                let compact_sort = (SORT_COMPACT_W..SORT_CONTROLS_W).contains(&sort_room);
                if sort_room < SORT_COMPACT_W {
                    ui.end_row();
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let (dir_icon, dir_tip) = if app.sort_asc {
                        (
                            icons::SORT_ASCENDING,
                            crate::i18n::t(app.lang, "Artan sıralama", "Ascending"),
                        )
                    } else {
                        (
                            icons::SORT_DESCENDING,
                            crate::i18n::t(app.lang, "Azalan sıralama", "Descending"),
                        )
                    };
                    if icon_button(ui, dir_icon, dir_tip, false, 28.0, &p).clicked() {
                        app.sort_asc = !app.sort_asc;
                    }
                    let current = app.sort_col.label_lang(app.lang);
                    let mut sort_options = |ui: &mut Ui| {
                        for col in SortCol::ALL {
                            ui.selectable_value(&mut app.sort_col, col, col.label_lang(app.lang));
                        }
                    };
                    if compact_sort {
                        let tip = format!("{}: {current}", crate::i18n::t(lang, "Sırala", "Sort by"));
                        let sort_btn = icon_button(ui, icons::ARROWS_DOWN_UP, &tip, false, 28.0, &p);
                        Popup::menu(&sort_btn).show(|ui| sort_options(ui));
                    } else {
                        egui::ComboBox::from_id_salt("sort_col_cb")
                            .width(102.0)
                            .selected_text(egui::RichText::new(current).size(12.0))
                            .show_ui(ui, |ui| sort_options(ui));
                    }
                });
            });

            ui.add_space(10.0);

            // Actionable inline banners
            show_banners(ui, app, &p);

            // Download card-rows or empty state
            let visible_items = app.filtered_sorted_items();
            let batch_bar_reserve = if app.selected_ids.len() > 1 {
                64.0
            } else {
                8.0
            };

            if visible_items.is_empty() {
                show_empty_state(ui, app, &p);
            } else {
                let avail_h = (ui.available_height() - batch_bar_reserve).max(80.0);
                let mut pending_action: Option<(String, RowAction)> = None;
                let mut pending_select: Option<(String, bool, bool, bool)> = None;
                let mut pending_toggle_sel: Option<String> = None;
                let mut pending_open_row: Option<String> = None;
                let multi_mode = app.selected_ids.len() > 1;
                let row_h = 82.0;

                ScrollArea::vertical()
                    .id_salt("mdm_downloads_scroll")
                    .max_height(avail_h)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, visible_items.len(), |ui, row_range| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        for item in &visible_items[row_range] {
                            let is_selected = app.selected_ids.contains(&item.id);
                            let is_primary_selected = app.selected_id.as_deref() == Some(&item.id);
                            draw_download_card(
                                ui,
                                item,
                                is_selected,
                                is_primary_selected && app.inspector_open,
                                multi_mode,
                                lang,
                                &p,
                                &mut pending_action,
                                &mut pending_select,
                                &mut pending_toggle_sel,
                                &mut pending_open_row,
                            );
                        }
                        ui.add_space(8.0);
                    });

                if let Some((id, ctrl, shift, open_insp)) = pending_select {
                    if shift {
                        app.select_range_to(&id);
                    } else if ctrl {
                        app.toggle_row_selection(&id);
                    } else {
                        app.select_single_row(&id, open_insp);
                    }
                }
                if let Some(id) = pending_toggle_sel {
                    app.toggle_row_selection(&id);
                }
                if let Some(id) = pending_open_row {
                    app.select_single_row(&id, false);
                    app.perform_row_action(&id, RowAction::Open);
                }
                if let Some((id, action)) = pending_action {
                    app.select_single_row(&id, matches!(action, RowAction::Refresh));
                    app.perform_row_action(&id, action);
                }
            }
        });

    if app.selected_ids.len() > 1 {
        show_batch_bar(ui, app, &p);
    }
}

/// Speed limit dropdown and bulk actions (called inside a right-to-left layout).
fn header_tools(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    // Uniform 32px Speed limit dropdown pill (displays custom values accurately!)
    let spd_idx = app.speed_limit_index;
    let settings_snap = app.manager.settings.lock().clone();
    let spd_active = !settings_snap.speed_limit_mode.eq_ignore_ascii_case("off")
        && settings_snap.speed_limit_bps > 0;
    let spd_text = super::format::speed_limit_display_label(
        settings_snap.speed_limit_bps,
        &settings_snap.speed_limit_mode,
        app.lang,
    );
    let spd_col = if spd_active { p.accent } else { p.text_secondary };
    let spd_job = icon_text_job(
        icons::SPEEDOMETER,
        &spd_text,
        13.0,
        12.0,
        medium_family(),
        spd_col,
        spd_col,
    );
    egui::ComboBox::from_id_salt("header_speed_limit")
        .width(124.0)
        .height(220.0)
        .selected_text(spd_job)
        .show_ui(ui, |ui| {
            for idx in 0..=4 {
                let lbl = super::format::speed_limit_label_lang(idx, app.lang);
                if ui.selectable_label(spd_idx == idx, lbl).clicked() {
                    app.apply_speed_limit_preset(idx);
                }
            }
        });

    if icon_button(
        ui,
        icons::BROOM,
        crate::i18n::t(app.lang, "Tamamlananları temizle", "Clear completed"),
        false,
        32.0,
        p,
    )
    .clicked()
    {
        app.clear_completed();
    }
    if icon_button(
        ui,
        icons::PLAY,
        crate::i18n::t(app.lang, "Tümünü sürdür", "Resume all"),
        false,
        32.0,
        p,
    )
    .clicked()
    {
        app.resume_all();
    }
    if icon_button(
        ui,
        icons::PAUSE,
        crate::i18n::t(app.lang, "Tümünü duraklat", "Pause all"),
        false,
        32.0,
        p,
    )
    .clicked()
    {
        app.pause_all();
    }
}

fn header_search(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette, max_w: f32) {
    let lang = app.lang;
    // Full-width search lines up with the left edge; otherwise keep clear of the title.
    let gap = if max_w.is_finite() { 12.0 } else { 2.0 };
    // Left-to-right search pill (explicitly overrides parent right_to_left!)
    let search_w = (ui.available_width() - gap).clamp(110.0, max_w);
    let search_frame = Frame::new()
        .fill(p.input_bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 0));
    search_frame.show(ui, |ui| {
        let inner_w = (search_w - 20.0).max(80.0);
        ui.set_width(inner_w);
        ui.set_height(30.0);
        ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            ui.label(icon_rich(icons::MAGNIFYING_GLASS, 13.5, p.text_muted));
            let clear_reserve = if app.search.is_empty() { 4.0 } else { 24.0 };
            let edit_w = (ui.available_width() - clear_reserve).max(40.0);
            let edit = egui::TextEdit::singleline(&mut app.search)
                .frame(egui::Frame::NONE)
                .desired_width(edit_w)
                .align(Align2::LEFT_CENTER)
                .min_size(Vec2::new(edit_w, 28.0))
                .hint_text(crate::i18n::t(lang, "Ara (Ctrl+F)", "Search (Ctrl+F)"));
            let resp = ui.add(edit);
            app.search_input_id = Some(resp.id);
            if app.request_search_focus {
                resp.request_focus();
                app.request_search_focus = false;
            }
            if !app.search.is_empty()
                && icon_button(
                    ui,
                    icons::X,
                    crate::i18n::t(lang, "Temizle", "Clear"),
                    false,
                    18.0,
                    p,
                )
                .clicked()
            {
                app.search.clear();
            }
        });
    });
}

fn show_banners(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    if let Some((action, secs)) = app.manager.pending_power_action() {
        let lbl = format_power_action_lang(&action, lang);
        banner_frame(p.warning_bg, p.warning).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(icon_rich(icons::POWER, 15.0, p.warning));
                let msg = if lang.is_en() {
                    format!("{lbl} · running in {secs}s")
                } else {
                    format!("{lbl} · {secs} sn sonra uygulanacak")
                };
                ui.label(
                    egui::RichText::new(msg)
                        .font(FontId::new(12.5, semibold_family()))
                        .color(p.warning),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if danger_button(
                        ui,
                        Some(icons::X),
                        crate::i18n::t(lang, "İptal et", "Cancel"),
                        p,
                    )
                    .clicked()
                    {
                        app.manager.cancel_power_action();
                        app.push_toast(
                            super::widgets::ToastKind::Info,
                            crate::i18n::t(lang, "Güç eylemi iptal edildi.", "Power action cancelled."),
                        );
                    }
                });
            });
        });
        ui.add_space(6.0);
    }

    if let Some(url) = app.clipboard_suggestion.clone() {
        banner_frame(p.info_bg, p.info).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(icon_rich(icons::CLIPBOARD_TEXT, 15.0, p.info));
                let text_w = (ui.available_width() - 180.0).max(80.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(text_w, 20.0),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        let msg = if lang.is_en() {
                            format!("Clipboard URL: {url}")
                        } else {
                            format!("Panoda bağlantı: {url}")
                        };
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(msg)
                                    .size(12.0)
                                    .color(p.text_primary),
                            )
                            .truncate(),
                        );
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if secondary_button(ui, None, crate::i18n::t(lang, "Yoksay", "Dismiss"), p).clicked() {
                        app.clipboard_suggestion = None;
                    }
                    if primary_button(
                        ui,
                        Some(icons::DOWNLOAD_SIMPLE),
                        crate::i18n::t(lang, "İndir", "Download"),
                        p,
                    )
                    .clicked()
                    {
                        app.clipboard_suggestion = None;
                        app.enqueue_quick_url(url);
                    }
                });
            });
        });
        ui.add_space(6.0);
    }

    if let Some((path, name)) = app.confirm_open.clone() {
        banner_frame(p.danger_bg, p.danger).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(icon_rich(icons::WARNING, 15.0, p.danger));
                let msg = if lang.is_en() {
                    format!("Security warning: \"{name}\" is an executable file. Are you sure you want to open it?")
                } else {
                    format!("Güvenlik uyarısı: \"{name}\" çalıştırılabilir dosya. Açmak istediğinize emin misiniz?")
                };
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(msg)
                            .size(12.0)
                            .color(p.text_primary),
                    )
                    .wrap(),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if secondary_button(ui, None, crate::i18n::t(lang, "Vazgeç", "Cancel"), p).clicked() {
                        app.confirm_open = None;
                    }
                    if danger_button(
                        ui,
                        Some(icons::ARROW_SQUARE_OUT),
                        crate::i18n::t(lang, "Yine de aç", "Open anyway"),
                        p,
                    )
                    .clicked()
                    {
                        app.confirm_open = None;
                        crate::platform::open_path(&path);
                    }
                });
            });
        });
        ui.add_space(6.0);
    }

    if let Some(err) = app.error_banner.clone() {
        banner_frame(p.danger_bg, p.danger).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(icon_rich(icons::WARNING_CIRCLE, 16.0, p.danger));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(
                        egui::RichText::new(format!("{} — {}", err.title, err.description))
                            .font(FontId::new(12.5, semibold_family()))
                            .color(p.danger),
                    );
                    if !err.solution.is_empty() {
                        ui.label(
                            egui::RichText::new(&err.solution)
                                .size(11.5)
                                .color(p.text_primary),
                        );
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(
                        ui,
                        icons::X,
                        crate::i18n::t(lang, "Kapat", "Close"),
                        false,
                        24.0,
                        p,
                    )
                    .clicked()
                    {
                        app.error_banner = None;
                    }
                    let act_key = match err.action {
                        ErrorAction::Retry => Some("retry"),
                        ErrorAction::RefreshLink => Some("refreshLink"),
                        ErrorAction::OpenSettings => Some("openSettings"),
                        ErrorAction::CheckDisk => Some("checkDisk"),
                        ErrorAction::OpenInBrowser => Some("openInBrowser"),
                        ErrorAction::EditAuth => Some("editAuth"),
                        ErrorAction::None => None,
                    };
                    if let Some(key) = act_key {
                        let lbl = crate::i18n::error_action_label(lang, key);
                        if secondary_button(ui, None, lbl, p).clicked() {
                            app.execute_error_banner_action(err.action);
                        }
                    }
                });
            });
        });
        ui.add_space(6.0);
    }
}

fn banner_frame(bg: Color32, accent: Color32) -> Frame {
    Frame::new()
        .fill(bg)
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 65),
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 9))
}

fn show_empty_state(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    let has_filter = app.status_filter != "all" || !app.search.trim().is_empty();
    ui.vertical_centered(|ui| {
        let top_pad = (ui.available_height() * 0.24).max(36.0);
        ui.add_space(top_pad);

        let (circle_r, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
        ui.painter().rect(
            circle_r,
            CornerRadius::same(16),
            p.surface_subtle,
            Stroke::new(1.0, p.border),
            StrokeKind::Inside,
        );
        ui.painter().text(
            circle_r.center(),
            Align2::CENTER_CENTER,
            if has_filter {
                icons::MAGNIFYING_GLASS
            } else {
                icons::DOWNLOAD_SIMPLE
            },
            FontId::new(24.0, icon_family()),
            p.text_secondary,
        );

        ui.add_space(14.0);
        ui.label(
            egui::RichText::new(if has_filter {
                crate::i18n::t(lang, "Eşleşen indirme bulunamadı", "No matching downloads")
            } else {
                crate::i18n::t(lang, "İndirme listeniz boş", "Your download list is empty")
            })
            .font(FontId::new(15.5, semibold_family()))
            .color(p.text_primary),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(if has_filter {
                crate::i18n::t(
                    lang,
                    "Arama terimini veya durum filtresini temizlemeyi deneyin.",
                    "Try clearing your search term or status filter.",
                )
            } else {
                crate::i18n::t(
                    lang,
                    "Bağlantı yapıştırmak için Ctrl+V basın, bir link sürükleyin veya yeni indirme ekleyin.",
                    "Press Ctrl+V to paste a URL, drag a link here, or add a new download.",
                )
            })
            .size(12.5)
            .color(p.text_secondary),
        );
        ui.add_space(14.0);
        if has_filter {
            if secondary_button(
                ui,
                Some(icons::X),
                crate::i18n::t(lang, "Filtreleri temizle", "Clear filters"),
                p,
            )
            .clicked()
            {
                app.status_filter = "all".into();
                app.search.clear();
            }
        } else if primary_button(
            ui,
            Some(icons::PLUS),
            crate::i18n::t(lang, "Yeni İndirme Ekle", "Add New Download"),
            p,
        )
        .clicked()
        {
            app.open_new_dialog();
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_download_card(
    ui: &mut Ui,
    item: &DownloadView,
    selected: bool,
    inspector_focused: bool,
    multi_mode: bool,
    lang: crate::i18n::Lang,
    p: &ThemePalette,
    pending_action: &mut Option<(String, RowAction)>,
    pending_select: &mut Option<(String, bool, bool, bool)>,
    pending_toggle_sel: &mut Option<String>,
    pending_open_row: &mut Option<String>,
) {
    let is_completed = item.status == "completed";
    let show_bar = !is_completed;
    let width = ui.available_width();
    let height = if show_bar { 74.0 } else { 64.0 };
    let (card_rect, base_resp) =
        ui.allocate_exact_size(Vec2::new(width.max(200.0), height), Sense::click());

    // Layer- and clip-aware: no hover behind modals, popups or the scroll edge.
    let hovered = ui.rect_contains_pointer(card_rect);

    let bg = if selected {
        p.surface_selected
    } else if hovered {
        p.surface_hover
    } else {
        p.surface
    };
    let border_color = if inspector_focused || selected || hovered {
        p.border_strong
    } else {
        p.border
    };

    let painter = ui.painter();
    painter.rect(
        card_rect,
        CornerRadius::same(10),
        bg,
        Stroke::new(1.0, border_color),
        StrokeKind::Inside,
    );

    // 1. Left fixed 36x36 slot — swaps cleanly between file-type badge and checkbox (zero dead gutter, zero shift)
    let badge_rect = Rect::from_center_size(
        Pos2::new(card_rect.left() + 14.0 + 18.0, card_rect.center().y),
        Vec2::splat(36.0),
    );
    let badge_hovered = ui.rect_contains_pointer(badge_rect.expand(4.0));
    let show_checkbox = multi_mode || selected || badge_hovered;
    let mut action_btn_hovered = false;

    if show_checkbox {
        let chk_rect = Rect::from_center_size(badge_rect.center(), Vec2::splat(18.0));
        let chk_resp = ui.interact(
            badge_rect,
            egui::Id::unique(("dl_chk", &item.id)),
            Sense::click(),
        );
        if chk_resp.hovered() {
            action_btn_hovered = true;
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        paint_checkbox(ui.painter(), chk_rect, selected, chk_resp.hovered(), p);
        if chk_resp.clicked() {
            *pending_toggle_sel = Some(item.id.clone());
        }
    } else {
        paint_file_type_badge(ui.painter(), badge_rect, &item.filename, p);
    }

    // 2. Right action area: reserve exact space for status pill + hover icons + `...` menu
    let status_text = format_status_short_lang(&item.status, lang);
    let pill_font = FontId::new(11.5, medium_family());
    let (pill_fg, pill_bg) = match item.status.as_str() {
        "downloading" => (p.accent, p.accent_soft),
        "completed" => (p.success, p.success_bg),
        "paused" => (p.warning, p.warning_bg),
        "error" => (p.danger, p.danger_bg),
        "queued" => (p.info, p.info_bg),
        _ => (p.text_secondary, p.surface_subtle),
    };
    let pill_galley = ui
        .painter()
        .layout_no_wrap(status_text.to_string(), pill_font, pill_fg);
    let pill_w = pill_galley.size().x + 22.0;

    let quick_btn_count = if hovered || selected {
        match item.status.as_str() {
            "completed" | "error" => 2,
            "downloading" | "queued" | "paused" => 1,
            _ => 0,
        }
    } else {
        0
    };
    let right_padding = 12.0;
    let more_w = 28.0;
    let quick_w = if quick_btn_count > 0 {
        quick_btn_count as f32 * 30.0 + 4.0
    } else {
        0.0
    };
    let show_pill = item.status != "downloading";
    let pill_gap = if show_pill { pill_w + 10.0 } else { 0.0 };
    let right_total_w = more_w + quick_w + pill_gap + right_padding;

    // 3. Strictly flush-left middle content region painted directly via clipped Galleys
    let mid_left = badge_rect.right() + 14.0;
    let mid_right = (card_rect.right() - right_total_w - 12.0).max(mid_left + 80.0);
    let mid_w = mid_right - mid_left;

    let name_font = FontId::new(13.5, semibold_family());
    let name_galley =
        ui.painter()
            .layout_no_wrap(item.filename.clone(), name_font, p.text_primary);

    let meta_text = if item.status == "error" {
        let reason = describe_error_text_lang(item.error.as_deref().unwrap_or(""), lang).title;
        if item.auto_retry {
            let note = crate::i18n::t(lang, "otomatik yeniden denenecek", "will retry automatically");
            format!("{reason}  ·  {note}")
        } else {
            reason
        }
    } else if is_completed {
        format_bytes(item.total_size.or(Some(item.downloaded)))
    } else {
        let mut parts = vec![size_text(item)];
        if item.status == "downloading" {
            parts.push(format_speed(item.speed_bps));
            if let Some(eta) = item.eta_secs {
                parts.push(format_eta_lang(Some(eta), lang));
            }
            if item.connections > 1 {
                parts.push(if lang.is_en() {
                    format!("{} parts", item.connections)
                } else {
                    format!("{} parça", item.connections)
                });
            }
        }
        if item.speed_limit_bps > 0 {
            parts.push(format!(
                "{} {}",
                crate::i18n::t(lang, "Sınır", "Limit"),
                super::format::speed_limit_display_label(item.speed_limit_bps, "on", lang)
            ));
        }
        parts.join("  ·  ")
    };
    let meta_color = if item.status == "error" {
        p.danger
    } else {
        p.text_secondary
    };
    let meta_font = FontId::new(11.5, medium_family());
    let meta_galley = ui.painter().layout_no_wrap(meta_text, meta_font, meta_color);

    let clip = Rect::from_min_max(
        Pos2::new(mid_left, card_rect.top()),
        Pos2::new(mid_right, card_rect.bottom()),
    );
    let clipped_painter = ui.painter().with_clip_rect(clip);

    if show_bar {
        let name_y = card_rect.top() + 14.0;
        let meta_y = name_y + 20.0;
        let bar_y = card_rect.bottom() - 15.0;
        clipped_painter.galley(Pos2::new(mid_left, name_y), name_galley, p.text_primary);
        clipped_painter.galley(Pos2::new(mid_left, meta_y), meta_galley, meta_color);

        let bar_color = match item.status.as_str() {
            "paused" => p.warning,
            "error" => p.danger,
            _ => p.accent_solid,
        };
        let bar_rect = Rect::from_min_size(Pos2::new(mid_left, bar_y), Vec2::new(mid_w, 4.0));
        if item.status == "downloading" && item.total_size.is_none() {
            paint_indeterminate_bar(ui, bar_rect, bar_color, p);
        } else {
            let ratio = smooth_ratio(
                ui.ctx(),
                Id::unique(("row_bar", item.id.as_str())),
                progress_ratio(item),
                mid_w,
            );
            paint_progress_bar(ui.painter(), bar_rect, ratio, bar_color, p);
        }
    } else {
        let block_h = name_galley.size().y + 3.0 + meta_galley.size().y;
        let name_y = card_rect.center().y - block_h * 0.5;
        let meta_y = name_y + name_galley.size().y + 3.0;
        clipped_painter.galley(Pos2::new(mid_left, name_y), name_galley, p.text_primary);
        clipped_painter.galley(Pos2::new(mid_left, meta_y), meta_galley, meta_color);
    }

    // 4. Right column: vertically centered status pill + hover action icons + `...` menu
    // Use `ui.new_child` (never `ui.put`) so the parent vertical layout cursor never rewinds.
    let mut cursor_x = card_rect.right() - right_padding - more_w;
    let more_rect = Rect::from_min_size(
        Pos2::new(cursor_x, card_rect.center().y - 14.0),
        Vec2::splat(28.0),
    );
    let mut more_ui = ui.new_child(egui::UiBuilder::new().max_rect(more_rect));
    let more_resp = icon_button(
        &mut more_ui,
        icons::DOTS_THREE,
        crate::i18n::t(lang, "Diğer işlemler", "More actions"),
        false,
        28.0,
        p,
    );
    if more_resp.hovered() {
        action_btn_hovered = true;
    }
    Popup::menu(&more_resp).show(|ui| {
        render_row_menu(ui, item, lang, p, pending_action);
    });

    if hovered || selected {
        let mut add_quick = |icon: &str, tip: &str, act: RowAction| {
            cursor_x -= 30.0;
            let r = Rect::from_min_size(
                Pos2::new(cursor_x, card_rect.center().y - 14.0),
                Vec2::splat(28.0),
            );
            let mut btn_ui = ui.new_child(egui::UiBuilder::new().max_rect(r));
            let resp = icon_button(&mut btn_ui, icon, tip, false, 28.0, p);
            if resp.hovered() {
                action_btn_hovered = true;
            }
            if resp.clicked() {
                *pending_action = Some((item.id.clone(), act));
            }
        };

        match item.status.as_str() {
            "downloading" | "queued" => {
                add_quick(icons::PAUSE, crate::i18n::t(lang, "Duraklat", "Pause"), RowAction::Pause);
            }
            "paused" => {
                add_quick(icons::PLAY, crate::i18n::t(lang, "Sürdür", "Resume"), RowAction::Resume);
            }
            "error" => {
                if item.auto_retry {
                    add_quick(icons::PAUSE, crate::i18n::t(lang, "Duraklat", "Pause"), RowAction::Pause);
                }
                add_quick(icons::ARROW_CLOCKWISE, crate::i18n::t(lang, "Yeniden dene", "Retry"), RowAction::Retry);
                add_quick(icons::ARROWS_CLOCKWISE, crate::i18n::t(lang, "Linki yenile", "Refresh link"), RowAction::Refresh);
            }
            "completed" => {
                add_quick(icons::FOLDER_OPEN, crate::i18n::t(lang, "Klasörde göster", "Show in folder"), RowAction::Reveal);
                add_quick(icons::ARROW_SQUARE_OUT, crate::i18n::t(lang, "Dosyayı aç", "Open file"), RowAction::Open);
            }
            _ => {}
        }
    }

    if show_pill {
        let pill_x = cursor_x - pill_w - 8.0;
        let pill_rect = Rect::from_min_size(
            Pos2::new(pill_x, card_rect.center().y - 11.0),
            Vec2::new(pill_w, 22.0),
        );
        paint_status_pill(ui.painter(), pill_rect, pill_fg, pill_bg, pill_galley);
    }

    base_resp.context_menu(|ui| {
        render_row_menu(ui, item, lang, p, pending_action);
    });
    if base_resp.secondary_clicked() && !selected {
        *pending_select = Some((item.id.clone(), false, false, false));
    }

    if base_resp.hovered() && !action_btn_hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        if item.filename.chars().count() > 42 {
            base_resp.clone().on_hover_text(&item.filename);
        }
    }
    if base_resp.double_clicked() && !action_btn_hovered && item.status == "completed" {
        *pending_open_row = Some(item.id.clone());
    } else if base_resp.clicked() && !action_btn_hovered {
        let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
        *pending_select = Some((item.id.clone(), ctrl, shift, true));
    }
}

fn render_row_menu(
    ui: &mut Ui,
    item: &DownloadView,
    lang: crate::i18n::Lang,
    p: &ThemePalette,
    pending_action: &mut Option<(String, RowAction)>,
) {
    ui.set_min_width(214.0);
    let can_pause = matches!(item.status.as_str(), "downloading" | "queued") || item.auto_retry;
    let can_resume = matches!(item.status.as_str(), "paused" | "error");
    let is_completed = item.status == "completed";

    let menu_item = |ui: &mut Ui, enabled: bool, icon: &str, label: &str, danger: bool| -> bool {
        let fg = if !enabled {
            p.text_muted
        } else if danger {
            p.danger
        } else {
            p.text_primary
        };
        let job = icon_text_job(icon, label, 13.5, 12.5, medium_family(), fg, fg);
        let clicked = ui.add_enabled(enabled, egui::Button::new(job)).clicked();
        if clicked {
            ui.close();
        }
        clicked
    };

    if menu_item(ui, can_pause, icons::PAUSE, crate::i18n::t(lang, "Duraklat", "Pause"), false) {
        *pending_action = Some((item.id.clone(), RowAction::Pause));
    }
    if menu_item(ui, can_resume, icons::PLAY, crate::i18n::t(lang, "Sürdür", "Resume"), false) {
        *pending_action = Some((item.id.clone(), RowAction::Resume));
    }
    if menu_item(ui, can_resume, icons::ARROW_CLOCKWISE, crate::i18n::t(lang, "Yeniden dene", "Retry"), false) {
        *pending_action = Some((item.id.clone(), RowAction::Retry));
    }
    if menu_item(ui, true, icons::ARROWS_CLOCKWISE, crate::i18n::t(lang, "Linki yenile…", "Refresh link…"), false) {
        *pending_action = Some((item.id.clone(), RowAction::Refresh));
    }
    if !is_completed {
        let label = crate::i18n::t(lang, "Hız sınırı", "Speed limit");
        let fg = p.text_primary;
        let job = icon_text_job(icons::GAUGE, label, 13.5, 12.5, medium_family(), fg, fg);
        ui.menu_button(job, |ui| {
            let current = super::format::speed_limit_index_for_bps(item.speed_limit_bps);
            if current < 0 {
                let custom =
                    super::format::speed_limit_display_label(item.speed_limit_bps, "on", lang);
                let _ = ui.selectable_label(true, custom);
            }
            for i in 0..=4 {
                let text = super::format::speed_limit_label_lang(i, lang);
                if ui.selectable_label(current == i, text).clicked() {
                    let bps = super::format::speed_limit_bps_for_index(i);
                    *pending_action = Some((item.id.clone(), RowAction::SpeedLimit(bps)));
                    ui.close();
                }
            }
        });
    }
    if menu_item(ui, is_completed, icons::SHIELD_CHECK, crate::i18n::t(lang, "Checksum doğrula", "Verify checksum"), false) {
        *pending_action = Some((item.id.clone(), RowAction::Checksum));
    }

    ui.separator();

    if menu_item(ui, true, icons::ARROW_LINE_UP, crate::i18n::t(lang, "Sıranın başına al", "Move to top"), false) {
        *pending_action = Some((item.id.clone(), RowAction::MoveTop));
    }
    if menu_item(ui, true, icons::ARROW_UP, crate::i18n::t(lang, "Yukarı taşı", "Move up"), false) {
        *pending_action = Some((item.id.clone(), RowAction::MoveUp));
    }
    if menu_item(ui, true, icons::ARROW_DOWN, crate::i18n::t(lang, "Aşağı taşı", "Move down"), false) {
        *pending_action = Some((item.id.clone(), RowAction::MoveDown));
    }
    if menu_item(ui, true, icons::ARROW_LINE_DOWN, crate::i18n::t(lang, "Sıranın sonuna al", "Move to bottom"), false) {
        *pending_action = Some((item.id.clone(), RowAction::MoveBottom));
    }

    ui.separator();

    if menu_item(ui, is_completed, icons::ARROW_SQUARE_OUT, crate::i18n::t(lang, "Dosyayı aç", "Open file"), false) {
        *pending_action = Some((item.id.clone(), RowAction::Open));
    }
    if menu_item(ui, is_completed, icons::APP_WINDOW, crate::i18n::t(lang, "Birlikte aç…", "Open with…"), false) {
        *pending_action = Some((item.id.clone(), RowAction::OpenWith));
    }
    if menu_item(ui, true, icons::FOLDER_OPEN, crate::i18n::t(lang, "Klasörde göster", "Show in folder"), false) {
        *pending_action = Some((item.id.clone(), RowAction::Reveal));
    }
    if menu_item(ui, true, icons::COPY, crate::i18n::t(lang, "URL kopyala", "Copy URL"), false) {
        *pending_action = Some((item.id.clone(), RowAction::CopyUrl));
    }
    if menu_item(ui, true, icons::FILE_TEXT, crate::i18n::t(lang, "Dosya yolunu kopyala", "Copy file path"), false) {
        *pending_action = Some((item.id.clone(), RowAction::CopyPath));
    }

    ui.separator();

    if menu_item(ui, !is_completed, icons::PROHIBIT, crate::i18n::t(lang, "İptal et", "Cancel"), false) {
        *pending_action = Some((item.id.clone(), RowAction::Cancel));
    }
    if menu_item(ui, true, icons::FILE_MINUS, crate::i18n::t(lang, "Listeden kaldır (dosyayı koru)", "Remove from list (keep file)"), false) {
        *pending_action = Some((item.id.clone(), RowAction::Remove));
    }
    if menu_item(ui, true, icons::TRASH, crate::i18n::t(lang, "Listeden ve diskten sil…", "Delete from list & disk…"), true) {
        *pending_action = Some((item.id.clone(), RowAction::DeleteFromDisk));
    }
}

fn show_batch_bar(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    let count = app.selected_ids.len();
    let total_bytes: u64 = app
        .snapshot
        .iter()
        .filter(|d| app.selected_ids.contains(&d.id))
        .filter_map(|d| d.total_size)
        .sum();
    let size_part = if total_bytes > 0 {
        format!(" · {}", format_bytes(Some(total_bytes)))
    } else {
        String::new()
    };

    let offset_x = if app.inspector_open { -162.0 } else { 0.0 };
    Area::new(Id::unique("mdm_batch_bar"))
        .order(Order::Middle)
        .anchor(Align2::CENTER_BOTTOM, Vec2::new(114.0 + offset_x, -18.0))
        .show(ui.ctx(), |ui| {
            let frame = Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.border_strong))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(14, 8))
                .shadow(Shadow {
                    offset: [0, 8],
                    blur: 24,
                    spread: 0,
                    color: p.shadow_color,
                });
            frame.show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let sel_txt = if lang.is_en() {
                        format!("{count} selected{size_part}")
                    } else {
                        format!("{count} seçili{size_part}")
                    };
                    ui.label(
                        egui::RichText::new(sel_txt)
                            .font(FontId::new(12.5, semibold_family()))
                            .color(p.text_primary),
                    );
                    if secondary_button(ui, Some(icons::PAUSE), crate::i18n::t(lang, "Duraklat", "Pause"), p).clicked() {
                        app.batch_action(RowAction::Pause);
                    }
                    if secondary_button(ui, Some(icons::PLAY), crate::i18n::t(lang, "Sürdür", "Resume"), p).clicked() {
                        app.batch_action(RowAction::Resume);
                    }
                    if danger_button(ui, Some(icons::TRASH), crate::i18n::t(lang, "Sil", "Remove"), p).clicked() {
                        app.batch_action(RowAction::Remove);
                    }
                    if icon_button(
                        ui,
                        icons::X,
                        crate::i18n::t(lang, "Seçimi temizle", "Clear selection"),
                        false,
                        28.0,
                        p,
                    )
                    .clicked()
                    {
                        app.selected_ids.clear();
                        app.selected_id = None;
                        app.inspector_open = false;
                    }
                });
            });
        });
}

#[cfg(test)]
mod hover_tests {
    use egui::{pos2, vec2, Event, Id, Modal, RawInput, Rect};

    /// Row hover uses `rect_contains_pointer`, so a modal above the row must hide it.
    #[test]
    fn modal_blocks_row_hover() {
        let ctx = egui::Context::default();
        let row = Rect::from_min_size(pos2(10.0, 10.0), vec2(300.0, 60.0));
        let pass = |modal: bool| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
                events: vec![Event::PointerMoved(row.center())],
                ..Default::default()
            };
            let mut hovered = false;
            let mut out = ctx.run_ui(input, |ui| {
                hovered = ui.rect_contains_pointer(row);
                if modal {
                    Modal::new(Id::unique("hover_test_modal")).show(ui.ctx(), |ui| {
                        ui.label("modal");
                    });
                }
            });
            out.textures_delta.clear();
            hovered
        };
        pass(false);
        assert!(pass(false));
        // The hit test sees the modal layer one pass after it first appears.
        pass(true);
        pass(true);
        assert!(!pass(true));
    }
}
