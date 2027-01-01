use std::sync::Arc;

use egui::epaint::text::TextWrapping;
use egui::epaint::Shadow;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align, Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Margin, Order,
    Galley, Popup, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use egui_phosphor::regular as icons;

use crate::engine::errors::{ErrorAction};
use crate::engine::DownloadView;

use super::row_error::{action_button, row_error};
use super::theme::motion as timing;
use super::format::{
    format_bytes, format_eta_lang, format_power_action_lang, format_speed,
    format_status_short_lang, progress_ratio, size_text,
};
use super::theme::{
    blend_color, bold_family, icon_family, icon_rich, icon_text_job, medium_family,
    semibold_family, text_size, ThemePalette,
};
use super::widgets::{
    danger_button, filter_chip, focus_ring, icon_button, paint_checkbox, paint_file_type_badge,
    paint_indeterminate_bar, paint_progress_bar, primary_button, secondary_button, smooth_ratio,
    status_banner, BannerKind,
};
use super::{motion, MdmApp, NavSection, RowAction, SortCol};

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

            // Download card-rows or empty state
            let visible_items = app.filtered_sorted_items();

            // Actionable inline banners
            show_banners(ui, app, &visible_items, &p);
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
                let mut pending_error: Option<(String, ErrorAction, bool)> = None;
                let mut focused_row: Option<String> = None;
                let multi_mode = app.selected_ids.len() > 1;

                // `show_rows` reads the spacing from this ui, not from the rows' ui:
                // set here, the offsets it computes match what the rows take.
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = ROW_GAP;
                    ScrollArea::vertical()
                        .id_salt("mdm_downloads_scroll")
                        .max_height(avail_h)
                        .auto_shrink([false, false])
                        .show_rows(ui, ROW_H, visible_items.len(), |ui, row_range| {
                            for item in &visible_items[row_range] {
                                let is_selected = app.selected_ids.contains(&item.id);
                                let is_primary_selected =
                                    app.selected_id.as_deref() == Some(&item.id);
                                let focused = draw_download_card(
                                    ui,
                                    item,
                                    is_selected,
                                    is_primary_selected && app.inspector_open,
                                    multi_mode,
                                    lang,
                                    &p,
                                    &mut RowOutput {
                                        action: &mut pending_action,
                                        select: &mut pending_select,
                                        toggle_sel: &mut pending_toggle_sel,
                                        open_row: &mut pending_open_row,
                                        error: &mut pending_error,
                                    },
                                );
                                if focused {
                                    focused_row = Some(item.id.clone());
                                }
                            }
                        });
                });
                if focused_row.is_some() {
                    app.focused_row = focused_row;
                }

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
                if let Some((id, action, is_proxy)) = pending_error {
                    app.select_single_row(&id, action == ErrorAction::RefreshLink);
                    app.run_error_action(Some(&id), action, is_proxy);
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

fn show_banners(ui: &mut Ui, app: &mut MdmApp, visible: &[DownloadView], p: &ThemePalette) {
    let lang = app.lang;
    if let Some((action, secs)) = app.manager.pending_power_action() {
        let lbl = format_power_action_lang(&action, lang);
        let msg = if lang.is_en() {
            format!("{lbl} · running in {secs}s")
        } else {
            format!("{lbl} · {secs} sn sonra uygulanacak")
        };
        status_banner(ui, BannerKind::Warning, &msg, None, p, |ui| {
            if danger_button(ui, Some(icons::X), crate::i18n::t(lang, "İptal et", "Cancel"), p)
                .clicked()
            {
                app.manager.cancel_power_action();
                app.push_toast(
                    super::widgets::ToastKind::Info,
                    crate::i18n::t(lang, "Güç eylemi iptal edildi.", "Power action cancelled."),
                );
            }
        });
        ui.add_space(6.0);
    }

    if let Some(url) = app.clipboard_suggestion.clone() {
        let title = crate::i18n::t(lang, "Panoda bağlantı", "Clipboard URL");
        // A very long link must not push the list off the window.
        let shown: String = if url.chars().count() > 140 {
            url.chars().take(140).chain(std::iter::once('…')).collect()
        } else {
            url.clone()
        };
        status_banner(ui, BannerKind::Info, title, Some(&shown), p, |ui| {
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
            if secondary_button(ui, None, crate::i18n::t(lang, "Yoksay", "Dismiss"), p).clicked() {
                app.clipboard_suggestion = None;
            }
        });
        ui.add_space(6.0);
    }

    if let Some((path, name)) = app.confirm_open.clone() {
        let msg = if lang.is_en() {
            format!("Security warning: \"{name}\" is an executable file. Are you sure you want to open it?")
        } else {
            format!("Güvenlik uyarısı: \"{name}\" çalıştırılabilir dosya. Açmak istediğinize emin misiniz?")
        };
        status_banner(ui, BannerKind::Error, &msg, None, p, |ui| {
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
            if secondary_button(ui, None, crate::i18n::t(lang, "Vazgeç", "Cancel"), p).clicked() {
                app.confirm_open = None;
            }
        });
        ui.add_space(6.0);
    }

    if let Some(err) = app.error_banner.clone() {
        // The failed row already says this; repeat it only when that row is not listed.
        let on_a_row = app.error_banner_target_id.as_deref().is_some_and(|id| {
            visible
                .iter()
                .any(|d| d.id == id && d.status == "error")
        });
        if on_a_row {
            return;
        }
        let title = format!("{} — {}", err.title, err.description);
        let body = Some(err.solution.as_str()).filter(|s| !s.is_empty());
        status_banner(ui, BannerKind::Error, &title, body, p, |ui| {
            if let Some((label, _)) = action_button(err.action, lang) {
                if secondary_button(ui, None, label, p).clicked() {
                    app.execute_error_banner_action(err.action);
                }
            }
            if icon_button(ui, icons::X, crate::i18n::t(lang, "Kapat", "Close"), false, 32.0, p)
                .clicked()
            {
                app.error_banner = None;
            }
        });
        ui.add_space(6.0);
    }
}

fn show_empty_state(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    let t = |tr, en| crate::i18n::t(lang, tr, en);
    let none_at_all = !app.snapshot.iter().any(|d| d.status != "cancelled");
    let filtered = app.status_filter != "all" || !app.search.trim().is_empty();
    let scope = match app.nav {
        NavSection::Queue(_) => Some((
            t("Bu kuyruk boş", "This queue is empty"),
            t(
                "Bu kuyrukta henüz indirme yok.",
                "There are no downloads in this queue yet.",
            ),
        )),
        NavSection::Category(_) => Some((
            t("Bu kategori boş", "This category is empty"),
            t(
                "Bu kategoride henüz indirme yok.",
                "There are no downloads in this category yet.",
            ),
        )),
        _ => None,
    };
    let (icon, title, description) = match scope {
        _ if none_at_all => (
            icons::DOWNLOAD_SIMPLE,
            t("İndirme listeniz boş", "Your download list is empty"),
            None,
        ),
        Some((title, description)) if !filtered => (icons::TRAY, title, Some(description)),
        _ => (
            icons::MAGNIFYING_GLASS,
            t("Eşleşen indirme bulunamadı", "No matching downloads"),
            Some(t(
                "Arama terimini veya durum filtresini temizlemeyi deneyin.",
                "Try clearing your search term or status filter.",
            )),
        ),
    };
    let can_clear = !none_at_all && (filtered || scope.is_none());

    ScrollArea::vertical()
        .id_salt("mdm_empty_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.14).max(12.0));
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
                    icon,
                    FontId::new(24.0, icon_family()),
                    p.text_secondary,
                );
                ui.add_space(14.0);
                ui.label(
                    egui::RichText::new(title)
                        .font(FontId::new(text_size::SECTION, semibold_family()))
                        .color(p.text_primary),
                );
                if let Some(description) = description {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(description)
                            .size(text_size::LABEL)
                            .color(p.text_secondary),
                    );
                }
                ui.add_space(14.0);
                if can_clear {
                    if secondary_button(ui, Some(icons::X), t("Filtreleri temizle", "Clear filters"), p)
                        .clicked()
                    {
                        app.status_filter = "all".into();
                        app.search.clear();
                    }
                    return;
                }
                if primary_button(
                    ui,
                    Some(icons::PLUS),
                    t("Yeni İndirme Ekle", "Add New Download"),
                    p,
                )
                .clicked()
                {
                    app.open_new_dialog();
                }
                if !none_at_all {
                    return;
                }
                // The other ways in; each is handled by the shortcuts or the drop handler.
                ui.add_space(18.0);
                for (icon, text) in [
                    (
                        icons::CLIPBOARD_TEXT,
                        t(
                            "Bir bağlantı kopyalayıp Ctrl+V ile yapıştırın",
                            "Copy a link and paste it with Ctrl+V",
                        ),
                    ),
                    (
                        icons::FILE_ARROW_DOWN,
                        t(
                            "Bağlantı içeren .url veya .txt dosyasını pencereye sürükleyin",
                            "Drag a .url or .txt file holding a link onto the window",
                        ),
                    ),
                ] {
                    let job = icon_text_job(
                        icon,
                        text,
                        14.0,
                        text_size::LABEL,
                        medium_family(),
                        p.text_muted,
                        p.text_secondary,
                    );
                    ui.add(egui::Label::new(job).wrap());
                    ui.add_space(6.0);
                }
                if secondary_button(
                    ui,
                    Some(icons::PUZZLE_PIECE),
                    t("Tarayıcı eklentisini kur", "Install the browser extension"),
                    p,
                )
                .clicked()
                {
                    app.navigate_to(NavSection::Extension);
                }
            });
        });
}

/// Every row is this tall; `show_rows` counts on it.
const ROW_H: f32 = 78.0;
const ROW_GAP: f32 = 8.0;
/// Below this card width the error button shows only its icon.
const ERROR_LABEL_MIN_W: f32 = 560.0;

pub(super) fn row_id(id: &str) -> Id {
    Id::unique(("mdm_dl_row", id))
}

/// What the user asked for on a row, applied after the list is drawn.
struct RowOutput<'a> {
    action: &'a mut Option<(String, RowAction)>,
    select: &'a mut Option<(String, bool, bool, bool)>,
    toggle_sel: &'a mut Option<String>,
    open_row: &'a mut Option<String>,
    error: &'a mut Option<(String, ErrorAction, bool)>,
}

/// One line of text cut with "…" at `width`.
fn one_line(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat::simple(font, color));
    job.wrap = TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// `color`, approached over a short moment when it changes.
fn eased_color(ctx: &egui::Context, id: Id, color: Color32) -> Color32 {
    let channel = |i: u8, v: u8| motion::animate_f32(ctx, id.with(i), f32::from(v)).round() as u8;
    Color32::from_rgb(
        channel(0, color.r()),
        channel(1, color.g()),
        channel(2, color.b()),
    )
}

/// "name, status, 42%" or "name, Error, reason" for screen readers.
fn row_name(item: &DownloadView, reason: Option<&str>, lang: crate::i18n::Lang) -> String {
    let status = format_status_short_lang(&item.status, lang);
    let tail = match reason {
        Some(reason) => format!(", {reason}"),
        None if item.total_size.is_some_and(|t| t > 0) && item.status != "completed" => {
            let percent = (progress_ratio(item) * 100.0).floor() as u32;
            if lang.is_en() {
                format!(", {percent}%")
            } else {
                format!(", %{percent}")
            }
        }
        None => String::new(),
    };
    format!("{}, {status}{tail}", item.filename)
}

/// Draws one row; returns whether the row itself has keyboard focus.
#[allow(clippy::too_many_arguments)]
fn draw_download_card(
    ui: &mut Ui,
    item: &DownloadView,
    selected: bool,
    inspector_focused: bool,
    multi_mode: bool,
    lang: crate::i18n::Lang,
    p: &ThemePalette,
    out: &mut RowOutput<'_>,
) -> bool {
    let ctx = ui.ctx().clone();
    let width = ui.available_width().max(200.0);
    let (card_rect, _) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::hover());
    let id = row_id(&item.id);
    let base_resp = ui.interact(card_rect, id, Sense::click());
    let failed = (item.status == "error").then(|| row_error(item, lang));

    let name = row_name(item, failed.as_ref().map(|e| e.guidance.title.as_str()), lang);
    base_resp
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &name));
    if base_resp.has_focus() {
        // Up/Down move the selection (and focus with it), not egui's own focus search.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
    }
    if base_resp.gained_focus() {
        base_resp.scroll_to_me(None);
    }

    // Layer- and clip-aware: no hover behind modals, popups or the scroll edge.
    let hovered = ui.rect_contains_pointer(card_rect);
    let within_id = id.with("focus_within");
    let focus_within = ctx.data(|d| d.get_temp::<bool>(within_id)).unwrap_or(false);

    let hover_t = motion::toggle(&ctx, id.with("hover"), hovered, timing::FAST);
    let select_t = motion::toggle(&ctx, id.with("select"), selected, timing::FAST);
    let bg = blend_color(
        blend_color(p.surface, p.surface_hover, hover_t),
        p.surface_selected,
        select_t,
    );
    let edge_t = if inspector_focused {
        1.0
    } else {
        hover_t.max(select_t)
    };
    ui.painter().rect(
        card_rect,
        CornerRadius::same(10),
        bg,
        Stroke::new(1.0, blend_color(p.border, p.border_strong, edge_t)),
        StrokeKind::Inside,
    );
    focus_ring(ui, &base_resp, card_rect.shrink(2.0), 10, p);

    let mut on_control = false;
    let mut child_focused = false;

    // 1. Fixed 36x36 slot: file-type badge, or the checkbox in the same place.
    let badge_rect = Rect::from_center_size(
        Pos2::new(card_rect.left() + 32.0, card_rect.center().y),
        Vec2::splat(36.0),
    );
    if multi_mode || selected || ui.rect_contains_pointer(badge_rect.expand(4.0)) {
        let chk_resp = ui.interact(badge_rect, id.with("check"), Sense::click());
        chk_resp.widget_info(|| {
            let label = crate::i18n::t(lang, "Seç", "Select");
            egui::WidgetInfo::selected(egui::Role::CheckBox, true, selected, label)
        });
        if chk_resp.hovered() {
            on_control = true;
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        child_focused |= chk_resp.has_focus();
        let chk_rect = Rect::from_center_size(badge_rect.center(), Vec2::splat(18.0));
        paint_checkbox(ui.painter(), chk_rect, selected, chk_resp.hovered(), p);
        focus_ring(ui, &chk_resp, chk_rect, 4, p);
        if chk_resp.clicked() {
            *out.toggle_sel = Some(item.id.clone());
        }
    } else {
        paint_file_type_badge(ui.painter(), badge_rect, &item.filename, p);
    }

    // 2. Right action area. Its room is reserved whether or not the pointer is here,
    // so hovering never moves the text or the bar.
    let button_rect = |x: f32, w: f32, h: f32| {
        Rect::from_min_size(Pos2::new(x, card_rect.center().y - h * 0.5), Vec2::new(w, h))
    };
    let more_x = card_rect.right() - 12.0 - 28.0;
    // Quick actions fade in on hover, selection or keyboard focus.
    let reveal = motion::toggle(
        &ctx,
        id.with("actions"),
        hovered || selected || focus_within || base_resp.has_focus(),
        timing::FAST,
    );

    let mut actions_left = more_x - 60.0;
    if let Some(error) = &failed {
        let primary = match error.action {
            ErrorAction::None => ErrorAction::Retry,
            action => action,
        };
        let mut x = more_x;
        if primary != ErrorAction::Retry {
            x -= 30.0;
            let mut slot = ui.new_child(UiBuilder::new().max_rect(button_rect(x, 28.0, 28.0)));
            let retry = crate::i18n::t(lang, "Yeniden dene", "Retry");
            let resp = icon_button(&mut slot, icons::ARROW_CLOCKWISE, retry, false, 28.0, p);
            on_control |= resp.hovered();
            child_focused |= resp.has_focus();
            if resp.clicked() {
                *out.action = Some((item.id.clone(), RowAction::Retry));
            }
        }
        if let Some((label, icon)) = action_button(primary, lang) {
            let resp = if width >= ERROR_LABEL_MIN_W {
                let text_w = ui
                    .painter()
                    .layout_no_wrap(
                        label.to_string(),
                        FontId::new(12.5, medium_family()),
                        p.text_primary,
                    )
                    .size()
                    .x;
                // Icon, gap and padding of `secondary_button`.
                let w = text_w + 46.0;
                x -= w + 4.0;
                let mut slot = ui.new_child(UiBuilder::new().max_rect(button_rect(x, w, 32.0)));
                secondary_button(&mut slot, Some(icon), label, p)
            } else {
                x -= 30.0;
                let mut slot = ui.new_child(UiBuilder::new().max_rect(button_rect(x, 28.0, 28.0)));
                icon_button(&mut slot, icon, label, false, 28.0, p)
            };
            x = x.min(resp.rect.left());
            on_control |= resp.hovered();
            child_focused |= resp.has_focus();
            if resp.clicked() {
                *out.error = Some((item.id.clone(), primary, error.is_proxy));
            }
        }
        actions_left = x;
    } else {
        let quick: &[(&str, &str, &str, RowAction)] = match item.status.as_str() {
            "downloading" | "queued" => &[(icons::PAUSE, "Duraklat", "Pause", RowAction::Pause)],
            "paused" => &[(icons::PLAY, "Sürdür", "Resume", RowAction::Resume)],
            "completed" => &[
                (icons::ARROW_SQUARE_OUT, "Dosyayı aç", "Open file", RowAction::Open),
                (icons::FOLDER_OPEN, "Klasörde göster", "Show in folder", RowAction::Reveal),
            ],
            _ => &[],
        };
        let mut x = more_x - 30.0 * quick.len() as f32;
        for (icon, tr, en, action) in quick {
            let mut slot = ui.new_child(UiBuilder::new().max_rect(button_rect(x, 28.0, 28.0)));
            slot.multiply_opacity(reveal);
            let tip = crate::i18n::t(lang, tr, en);
            let resp = icon_button(&mut slot, icon, tip, false, 28.0, p);
            on_control |= resp.hovered();
            child_focused |= resp.has_focus();
            if resp.clicked() {
                *out.action = Some((item.id.clone(), *action));
            }
            x += 30.0;
        }
    }

    let mut more_ui = ui.new_child(UiBuilder::new().max_rect(button_rect(more_x, 28.0, 28.0)));
    let more_resp = icon_button(
        &mut more_ui,
        icons::DOTS_THREE,
        crate::i18n::t(lang, "Diğer işlemler", "More actions"),
        false,
        28.0,
        p,
    );
    on_control |= more_resp.hovered();
    child_focused |= more_resp.has_focus();
    Popup::menu(&more_resp).show(|ui| {
        render_row_menu(ui, item, lang, p, out.action);
    });
    if child_focused != focus_within {
        ctx.data_mut(|d| d.insert_temp(within_id, child_focused));
        ctx.request_repaint();
    }

    // 3. Middle: name, status line, then progress bar or what to do about the error.
    let mid_left = badge_rect.right() + 14.0;
    let mid_w = (actions_left - 12.0 - mid_left).max(60.0);
    let name_galley = one_line(
        ui,
        &item.filename,
        FontId::new(13.5, semibold_family()),
        p.text_primary,
        mid_w,
    );
    let name_cut = name_galley.elided;
    ui.painter().galley(
        Pos2::new(mid_left, card_rect.top() + 11.0),
        name_galley,
        p.text_primary,
    );

    let status_color = eased_color(
        &ctx,
        id.with("status"),
        match item.status.as_str() {
            "downloading" => p.accent,
            "completed" => p.success,
            "paused" => p.warning,
            "error" => p.danger,
            "queued" => p.info,
            _ => p.text_secondary,
        },
    );
    let status_y = card_rect.top() + 33.0;
    let status_font = FontId::new(text_size::SMALL, semibold_family());
    let status_galley = ui.painter().layout_no_wrap(
        format_status_short_lang(&item.status, lang).to_string(),
        status_font,
        status_color,
    );
    let detail_x = mid_left + 12.0 + status_galley.size().x;
    ui.painter().circle_filled(
        Pos2::new(mid_left + 3.5, status_y + status_galley.size().y * 0.5),
        3.5,
        status_color,
    );
    ui.painter().galley(
        Pos2::new(mid_left + 12.0, status_y),
        status_galley,
        status_color,
    );

    // Trailing details are dropped first when the row is narrow.
    let mut parts: Vec<String> = Vec::new();
    if let Some(error) = &failed {
        parts.push(error.guidance.title.clone());
        if item.auto_retry {
            parts.push(
                crate::i18n::t(lang, "otomatik yeniden denenecek", "will retry automatically")
                    .to_string(),
            );
        }
    } else if item.status == "completed" {
        parts.push(format_bytes(item.total_size.or(Some(item.downloaded))));
    } else {
        parts.push(size_text(item));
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
    }
    let detail_w = mid_left + mid_w - detail_x;
    let detail_galley = loop {
        let text = format!("·  {}", parts.join("  ·  "));
        let galley = one_line(
            ui,
            &text,
            FontId::new(text_size::SMALL, medium_family()),
            p.text_secondary,
            detail_w - 6.0,
        );
        if !galley.elided || parts.len() <= 1 {
            break galley;
        }
        parts.pop();
    };
    ui.painter().galley(
        Pos2::new(detail_x + 6.0, status_y),
        detail_galley,
        p.text_secondary,
    );

    let mut hint_cut = None;
    if let Some(error) = &failed {
        let hint = if error.guidance.solution.is_empty() {
            &error.guidance.description
        } else {
            &error.guidance.solution
        };
        let galley = one_line(
            ui,
            hint,
            FontId::proportional(text_size::SMALL),
            p.text_secondary,
            mid_w,
        );
        if galley.elided {
            hint_cut = Some(hint.clone());
        }
        let pos = Pos2::new(mid_left, card_rect.top() + 53.0);
        let rect = Rect::from_min_size(pos, galley.size());
        ui.painter().galley(pos, galley, p.text_secondary);
        // Read out by screen readers even when painted short.
        ui.interact(rect, id.with("hint"), Sense::hover())
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, hint));
    } else {
        let bar_color = eased_color(
            &ctx,
            id.with("bar_color"),
            match item.status.as_str() {
                "paused" => p.warning,
                "completed" => blend_color(p.surface, p.success, 0.55),
                _ => p.accent_solid,
            },
        );
        let bar_rect = Rect::from_min_size(
            Pos2::new(mid_left, card_rect.bottom() - 17.0),
            Vec2::new(mid_w, 4.0),
        );
        if item.status == "downloading" && item.total_size.is_none() {
            paint_indeterminate_bar(ui, bar_rect, bar_color, p);
        } else {
            let ratio = smooth_ratio(
                &ctx,
                Id::unique(("row_bar", item.id.as_str())),
                progress_ratio(item),
                mid_w,
            );
            paint_progress_bar(ui.painter(), bar_rect, ratio, bar_color, p);
        }
    }

    base_resp.context_menu(|ui| {
        render_row_menu(ui, item, lang, p, out.action);
    });
    if base_resp.secondary_clicked() && !selected {
        *out.select = Some((item.id.clone(), false, false, false));
    }

    let has_focus = base_resp.has_focus();
    if base_resp.hovered() && !on_control {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if base_resp.double_clicked() && !on_control && item.status == "completed" {
        *out.open_row = Some(item.id.clone());
    } else if base_resp.clicked() && !on_control {
        let (ctrl, shift) =
            ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
        *out.select = Some((item.id.clone(), ctrl, shift, true));
    }
    // What the row had to cut short is shown in full on hover.
    if name_cut || hint_cut.is_some() {
        base_resp.on_hover_ui(|ui| {
            ui.set_max_width(360.0);
            if name_cut {
                ui.label(&item.filename);
            }
            if let Some(hint) = &hint_cut {
                ui.label(hint);
            }
        });
    }
    has_focus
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
