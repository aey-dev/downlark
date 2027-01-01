use egui::epaint::Shadow;
use egui::text::{CCursor, CCursorRange};
use egui::{Align, CornerRadius, FontId, Frame, Id, Margin, Modal, ModalResponse, ScrollArea, Stroke};
use egui_phosphor::regular as icons;

use super::format::{
    format_bytes, format_eta_lang, format_speed, percent_text_lang, progress_ratio,
    speed_limit_bps_for_index, speed_limit_index_for_bps, speed_limit_label_lang,
};
use super::theme::{bold_family, icon_family, icon_rich, medium_family, semibold_family, ThemePalette};
use super::widgets::{
    ToastKind,
    danger_button, file_type_badge, icon_button, paint_indeterminate_bar, paint_progress_bar,
    primary_button, secondary_button, segment_bar, segmented_tabs, smooth_ratio,
};
use super::{motion, MdmApp, ProgressWindow};
use crate::i18n::{t, Lang};

fn modal_frame(p: &ThemePalette) -> Frame {
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(20))
        .shadow(Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: p.shadow_color,
        })
}

/// Every dialog of the main window: framed card that fades and rises on opening.
/// Only the painting moves; hit testing, focus, Esc and outside clicks do not.
pub(super) fn show_modal<R>(
    ctx: &egui::Context,
    id: Id,
    modal: Modal,
    p: &ThemePalette,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> ModalResponse<R> {
    let modal = modal.frame(Frame::NONE);
    modal.show(ctx, |ui| {
        motion::appear_ui(ui, id.with("appear"), (), |ui| {
            modal_frame(p).show(ui, add).inner
        })
    })
}

pub fn show_modals(ctx: &egui::Context, app: &mut MdmApp) {
    let p = app.palette;

    if app.confirm_quit_open {
        show_quit_confirm_modal(ctx, app, &p);
    } else if app.confirm_delete.is_some() {
        show_delete_confirm_modal(ctx, app, &p);
    } else if app.auth_modal.is_some() {
        show_auth_modal(ctx, app, &p);
    } else if app.media_picker.is_some() {
        show_media_picker_modal(ctx, app, &p);
    } else if app.new_dialog.open {
        show_new_download_modal(ctx, app, &p);
    } else if app.refresh_modal.open {
        show_refresh_modal(ctx, app, &p);
    } else if app.queue_modal.open {
        show_queue_modal(ctx, app, &p);
    } else if app.category_modal.open {
        show_category_modal(ctx, app, &p);
    }
}

fn show_quit_confirm_modal(ctx: &egui::Context, app: &mut MdmApp, p: &ThemePalette) {
    let modal_id = Id::unique("mdm_quit_confirm");
    let modal = Modal::new(modal_id)
        .backdrop_color(p.backdrop);
    let resp = show_modal(ctx, modal_id, modal, p, |ui| {
        ui.set_width(380.0);
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(
            egui::RichText::new(crate::i18n::t(app.lang, "Aktif indirmeler var", "Active downloads in progress"))
                .font(FontId::new(15.5, bold_family()))
                .color(p.text_primary),
        );
        ui.label(
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Çıkış yaparsanız aktif indirmeler güvenle duraklatılıp sonraki açılışta sürdürülebilecek.",
                "Quitting will safely pause active downloads so you can resume them next time.",
            ))
            .size(12.5)
            .color(p.text_secondary),
        );
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if primary_button(ui, Some(icons::POWER), crate::i18n::t(app.lang, "Duraklat ve çık", "Pause & quit"), p).clicked() {
                    app.confirm_quit_open = false;
                    app.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if secondary_button(ui, None, crate::i18n::t(app.lang, "Vazgeç", "Cancel"), p).clicked() {
                    app.confirm_quit_open = false;
                }
            });
        });
    });
    if resp.should_close() {
        app.confirm_quit_open = false;
    }
}

fn show_delete_confirm_modal(ctx: &egui::Context, app: &mut MdmApp, p: &ThemePalette) {
    let Some((ids, mut del_disk)) = app.confirm_delete.clone() else {
        return;
    };
    let modal_id = Id::unique("mdm_del_confirm");
    let modal = Modal::new(modal_id)
        .backdrop_color(p.backdrop);
    let mut close = false;
    let mut confirmed = false;
    let resp = show_modal(ctx, modal_id, modal, p, |ui| {
        ui.set_width(400.0);
        ui.spacing_mut().item_spacing.y = 10.0;
        let title = if app.lang.is_en() {
            format!("Remove {} download(s)?", ids.len())
        } else {
            format!("{} indirme kaldırılsın mı?", ids.len())
        };
        ui.label(egui::RichText::new(title).font(FontId::new(15.5, bold_family())).color(p.text_primary));
        ui.checkbox(
            &mut del_disk,
            crate::i18n::t(
                app.lang,
                "Tamamlanmış dosyaları diskten de kalıcı olarak sil",
                "Also permanently delete completed files from disk",
            ),
        );
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if primary_button(
                    ui,
                    Some(icons::TRASH),
                    if del_disk {
                        crate::i18n::t(app.lang, "Diskten sil", "Delete from disk")
                    } else {
                        crate::i18n::t(app.lang, "Listeden kaldır", "Remove from list")
                    },
                    p,
                )
                .clicked()
                {
                    confirmed = true;
                    close = true;
                }
                if secondary_button(ui, None, crate::i18n::t(app.lang, "Vazgeç", "Cancel"), p).clicked() {
                    close = true;
                }
            });
        });
    });
    if confirmed {
        app.confirm_delete = None;
        for id in ids {
            if del_disk {
                app.run_id_op(&id, "delete_disk");
            } else {
                app.run_id_op(&id, "remove");
            }
        }
    } else if close || resp.should_close() {
        app.confirm_delete = None;
    } else {
        app.confirm_delete = Some((ids, del_disk));
    }
}

fn show_auth_modal(ctx: &egui::Context, app: &mut MdmApp, p: &ThemePalette) {
    let Some((id, mut user, mut pass, is_proxy)) = app.auth_modal.clone() else {
        return;
    };
    let modal_id = Id::unique("mdm_auth_modal");
    let modal = Modal::new(modal_id)
        .backdrop_color(p.backdrop);
    let mut submit = false;
    let mut close = false;
    let resp = show_modal(ctx, modal_id, modal, p, |ui| {
        ui.set_width(380.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.label(
            egui::RichText::new(if is_proxy {
                crate::i18n::t(app.lang, "Proxy Kimlik Doğrulama (407)", "Proxy Authentication (407)")
            } else {
                crate::i18n::t(app.lang, "HTTP Kimlik Doğrulama (401)", "HTTP Authentication (401)")
            })
            .font(FontId::new(15.5, bold_family()))
            .color(p.text_primary),
        );
        ui.label(egui::RichText::new(crate::i18n::t(app.lang, "Kullanıcı adı", "Username")).size(12.0).color(p.text_secondary));
        ui.add(egui::TextEdit::singleline(&mut user).desired_width(f32::INFINITY));
        ui.label(egui::RichText::new(crate::i18n::t(app.lang, "Parola", "Password")).size(12.0).color(p.text_secondary));
        ui.add(egui::TextEdit::singleline(&mut pass).password(true).desired_width(f32::INFINITY));
        ui.label(
            egui::RichText::new(crate::i18n::t(app.lang, "Kimlik bilgileri yalnızca RAM'de tutulur.", "Credentials are kept in RAM only."))
                .size(11.0)
                .color(p.text_muted),
        );
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if primary_button(ui, Some(icons::CHECK), crate::i18n::t(app.lang, "Gönder & dene", "Submit & retry"), p).clicked() {
                    submit = true;
                    close = true;
                }
                if secondary_button(ui, None, crate::i18n::t(app.lang, "Vazgeç", "Cancel"), p).clicked() {
                    close = true;
                }
            });
        });
    });
    if submit {
        app.manager.provide_credentials(&id, &user, &pass, is_proxy);
        app.auth_modal = None;
        app.run_id_op(&id, "retry");
    } else if close || resp.should_close() {
        app.auth_modal = None;
    } else {
        app.auth_modal = Some((id, user, pass, is_proxy));
    }
}

fn show_media_picker_modal(ctx: &egui::Context, app: &mut MdmApp, p: &ThemePalette) {
    let Some(info) = app.media_picker.clone() else {
        return;
    };
    let modal_id = Id::unique("mdm_media_picker");
    let modal = Modal::new(modal_id)
        .backdrop_color(p.backdrop);
    let mut close = false;
    let mut chosen_url: Option<String> = None;
    let resp = show_modal(ctx, modal_id, modal, p, |ui| {
        ui.set_width(480.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.label(
            egui::RichText::new(crate::i18n::t(app.lang, "Medya Kalitesi Seç", "Select Media Quality"))
                .font(FontId::new(15.5, bold_family()))
                .color(p.text_primary),
        );
        ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for opt in &info.video_options {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&opt.label).size(12.5).color(p.text_primary));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if secondary_button(ui, Some(icons::DOWNLOAD_SIMPLE), crate::i18n::t(app.lang, "Seç", "Pick"), p).clicked() {
                            chosen_url = Some(opt.url.clone());
                            close = true;
                        }
                    });
                });
            }
        });
        if secondary_button(ui, None, crate::i18n::t(app.lang, "Kapat", "Close"), p).clicked() {
            close = true;
        }
    });
    if let Some(u) = chosen_url {
        app.new_dialog.url_text = u;
        app.media_picker = None;
    } else if close || resp.should_close() {
        app.media_picker = None;
    }
}

fn field_label(ui: &mut egui::Ui, text: impl Into<String>, p: &ThemePalette) {
    ui.label(egui::RichText::new(text).size(12.0).color(p.text_secondary));
}

/// 32px single-line field, matching the height of the buttons and combo boxes.
fn line_edit(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text)
        .desired_width(f32::INFINITY)
        .min_size(egui::vec2(0.0, 32.0))
        .align(egui::Align2::LEFT_CENTER)
}

/// Focuses `resp` with the cursor at the end; with `select_all` the next keystroke or
/// paste replaces the whole text.
fn focus_field(ctx: &egui::Context, resp: &egui::Response, text: &str, select_all: bool) {
    resp.request_focus();
    let end = CCursor::new(text.chars().count());
    let start = if select_all { CCursor::new(0) } else { end };
    let mut state = egui::TextEdit::load_state(ctx, resp.id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(start, end)));
    state.store(ctx, resp.id);
}

/// "Paste" button; returns the clipboard text, or shows a toast when there is none.
fn paste_button(ui: &mut egui::Ui, app: &mut MdmApp, p: &ThemePalette) -> Option<String> {
    let label = t(app.lang, "Yapıştır", "Paste");
    if !secondary_button(ui, Some(icons::CLIPBOARD_TEXT), label, p).clicked() {
        return None;
    }
    let text = crate::platform::read_clipboard().filter(|s| !s.trim().is_empty());
    if text.is_none() {
        app.push_toast(ToastKind::Info, t(app.lang, "Panoda metin yok.", "The clipboard has no text."));
    }
    text
}

fn advanced_toggle(ui: &mut egui::Ui, open: bool, label: &str, p: &ThemePalette) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, label));
    let color = if resp.hovered() { p.text_primary } else { p.text_secondary };
    let caret = if open { icons::CARET_DOWN } else { icons::CARET_RIGHT };
    let painter = ui.painter();
    painter.text(
        egui::pos2(rect.left() + 6.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        caret,
        FontId::new(12.0, icon_family()),
        color,
    );
    painter.text(
        egui::pos2(rect.left() + 18.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::new(12.0, medium_family()),
        color,
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// Space added on top of the 6px item spacing to get 14px between groups.
const GROUP_GAP: f32 = 8.0;

fn show_new_download_modal(ctx: &egui::Context, app: &mut MdmApp, p: &ThemePalette) {
    let id = Id::unique("mdm_new_dl_modal");
    let screen = ctx.content_rect().size();
    // Fixed top edge: a centered modal would jump whenever its height changes.
    // It only moves up when it would run past the bottom of the window.
    let height = ctx.memory(|m| m.area_rect(id)).map_or(0.0, |r| r.height());
    let top = ((screen.y - 416.0) * 0.5).min(screen.y - height - 16.0).max(16.0);
    let modal = Modal::new(id)
        .area(Modal::default_area(id).anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, top)))
        .backdrop_color(p.backdrop);
    let width = (screen.x - 48.0).min(560.0);
    // Header, tabs, footer and frame stay fixed; only the body scrolls.
    let body_height = (screen.y - 220.0).max(120.0);
    let lang = app.lang;
    let mut submit = false;

    let resp = show_modal(ctx, id, modal, p, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 6.0;

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(t(lang, "Yeni İndirme", "New Download"))
                    .font(FontId::new(17.0, bold_family()))
                    .color(p.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icons::X, t(lang, "Kapat (Esc)", "Close (Esc)"), false, 26.0, p).clicked() {
                    app.new_dialog.open = false;
                }
            });
        });
        ui.add_space(GROUP_GAP);

        let modes = [
            t(lang, "Tekli URL", "Single URL"),
            t(lang, "Toplu URL", "Batch URLs"),
            "Wildcard",
            "cURL",
        ];
        if segmented_tabs(ui, &modes, &mut app.new_dialog.mode, p) {
            app.new_dialog.focus_url = true;
        }
        ui.add_space(GROUP_GAP);

        ScrollArea::vertical()
            .max_height(body_height)
            // The modal sizes itself from the previous pass; without this it could not grow.
            .min_scrolled_height(body_height)
            .auto_shrink([false, true])
            .show(ui, |ui| new_download_body(ui, app, p, &mut submit));
        ui.add_space(GROUP_GAP);

        let has_input = match app.new_dialog.mode {
            0 | 2 => !app.new_dialog.url_text.trim().is_empty(),
            _ => !app.new_dialog.batch_text.trim().is_empty(),
        };
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(has_input, |ui| {
                    if primary_button(ui, Some(icons::DOWNLOAD_SIMPLE), t(lang, "Başlat", "Start"), p).clicked() {
                        submit = true;
                    }
                });
                if secondary_button(ui, None, t(lang, "Vazgeç", "Cancel"), p).clicked() {
                    app.new_dialog.open = false;
                }
                // In the footer, because it arrives late and must not push anything around.
                let warning = &app.new_dialog.duplicate_warning;
                if matches!(app.new_dialog.mode, 0 | 2) && has_input && !warning.is_empty() {
                    ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                        ui.label(icon_rich(icons::WARNING, 14.0, p.warning));
                        ui.add(
                            egui::Label::new(egui::RichText::new(warning).size(12.0).color(p.warning)).truncate(),
                        );
                    });
                }
            });
        });
    });

    if submit {
        app.submit_new_dialog();
    }
    // No close on backdrop click: that would throw away the typed input.
    if resp.is_top_modal
        && !resp.any_popup_open
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        app.new_dialog.open = false;
    }
}

fn new_download_body(ui: &mut egui::Ui, app: &mut MdmApp, p: &ThemePalette, submit: &mut bool) {
    let lang = app.lang;
    ui.spacing_mut().item_spacing.y = 6.0;
    let focus = app.new_dialog.focus_url && !ui.is_sizing_pass();

    let mut dup_changed = false;
    match app.new_dialog.mode {
        0 | 2 => {
            let is_wc = app.new_dialog.mode == 2;
            field_label(
                ui,
                if is_wc {
                    t(lang, "Wildcard URL (ör. https://ornek.com/parca_[01-10].rar)", "Wildcard URL (e.g. https://example.com/part_[01-10].rar)")
                } else {
                    t(lang, "İndirme bağlantısı (URL)", "Download URL")
                },
                p,
            );
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if let Some(text) = paste_button(ui, app, p) {
                        app.new_dialog.url_text = crate::platform::extract_http_url(&text)
                            .unwrap_or_else(|| text.trim().to_string());
                        app.new_dialog.focus_url = true;
                        dup_changed = true;
                    }
                    let r = ui.add(line_edit(&mut app.new_dialog.url_text).hint_text(if is_wc {
                        "https://example.com/file_[01-12].zip"
                    } else {
                        "https://example.com/file.zip"
                    }));
                    if focus {
                        focus_field(ui.ctx(), &r, &app.new_dialog.url_text, app.new_dialog.select_all_url);
                        app.new_dialog.focus_url = false;
                        app.new_dialog.select_all_url = false;
                    }
                    if r.changed() {
                        dup_changed = true;
                    }
                    if r.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !egui::Popup::is_any_open(ui.ctx())
                        && !app.new_dialog.url_text.trim().is_empty()
                    {
                        *submit = true;
                    }
                });
            });

            let u_trim = app.new_dialog.url_text.trim();
            if !is_wc
                && (u_trim.contains(".m3u8") || u_trim.contains(".mpd"))
                && secondary_button(
                    ui,
                    Some(icons::FILM_STRIP),
                    t(lang, "Akış kalitelerini tara", "Inspect stream qualities"),
                    p,
                )
                .clicked()
            {
                app.inspect_media_url_async();
            }
        }
        1 | 3 => {
            let lbl = if app.new_dialog.mode == 3 {
                t(lang, "cURL komutu", "cURL command")
            } else {
                t(lang, "Her satıra bir http:// veya https:// bağlantısı", "One http:// or https:// URL per line")
            };
            ui.horizontal(|ui| {
                field_label(ui, lbl, p);
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if let Some(text) = paste_button(ui, app, p) {
                        app.new_dialog.batch_text = text;
                        app.new_dialog.focus_url = true;
                    }
                });
            });
            let r = ui.add(
                egui::TextEdit::multiline(&mut app.new_dialog.batch_text)
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            if focus {
                focus_field(ui.ctx(), &r, &app.new_dialog.batch_text, false);
                app.new_dialog.focus_url = false;
            }
        }
        _ => {}
    }
    ui.add_space(GROUP_GAP);

    let single_mode = app.new_dialog.mode == 0;
    ui.columns(if single_mode { 2 } else { 1 }, |cols| {
        let q_col = if single_mode {
            cols[0].vertical(|ui| {
                field_label(ui, t(lang, "Dosya adı (isteğe bağlı)", "Filename (optional)"), p);
                if ui
                    .add(line_edit(&mut app.new_dialog.filename).hint_text(t(lang, "Otomatik", "Auto")))
                    .changed()
                {
                    dup_changed = true;
                }
            });
            &mut cols[1]
        } else {
            &mut cols[0]
        };
        q_col.vertical(|ui| {
            field_label(ui, t(lang, "Kuyruk", "Queue"), p);
            let qnames: Vec<String> = if app.queues.is_empty() {
                vec![t(lang, "Genel", "General").into()]
            } else {
                app.queues
                    .iter()
                    .map(|q| crate::i18n::queue_display_name(lang, &q.id, &q.name))
                    .collect()
            };
            if app.new_dialog.queue_index >= qnames.len() {
                app.new_dialog.queue_index = 0;
            }
            egui::ComboBox::from_id_salt("new_dl_queue_cb")
                .width(ui.available_width())
                .truncate()
                .selected_text(&qnames[app.new_dialog.queue_index])
                .show_ui(ui, |ui| {
                    for (i, n) in qnames.iter().enumerate() {
                        ui.selectable_value(&mut app.new_dialog.queue_index, i, n);
                    }
                });
        });
    });
    ui.add_space(GROUP_GAP);

    field_label(ui, t(lang, "Kayıt klasörü", "Save folder"), p);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if secondary_button(ui, Some(icons::FOLDER), t(lang, "Seç", "Browse"), p).clicked() {
                app.pick_new_dest_folder();
            }
            ui.add(line_edit(&mut app.new_dialog.dest_dir));
        });
    });
    ui.add_space(GROUP_GAP);

    if advanced_toggle(
        ui,
        app.new_dialog.advanced_open,
        t(lang, "Gelişmiş (Bağlantı sayısı & Checksum)", "Advanced (Connections & Checksum)"),
        p,
    ) {
        app.new_dialog.advanced_open = !app.new_dialog.advanced_open;
    }
    if app.new_dialog.advanced_open {
        Frame::new()
            .fill(p.surface_subtle)
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.columns(2, |cols| {
                    cols[0].vertical(|ui| {
                        field_label(
                            ui,
                            if lang.is_en() {
                                format!("Connections: {}", app.new_dialog.connections)
                            } else {
                                format!("Bağlantı sayısı: {}", app.new_dialog.connections)
                            },
                            p,
                        );
                        ui.spacing_mut().slider_width = ui.available_width();
                        ui.add(egui::Slider::new(&mut app.new_dialog.connections, 1..=16).show_value(false));
                    });
                    cols[1].vertical(|ui| {
                        field_label(ui, t(lang, "Hız limiti (KB/s, 0 = limitsiz)", "Speed limit (KB/s, 0 = unlimited)"), p);
                        ui.add(line_edit(&mut app.new_dialog.speed_limit_kbps).hint_text("0"));
                    });
                });
                if app.new_dialog.mode != 0 {
                    return;
                }
                ui.add_space(GROUP_GAP);
                ui.columns(2, |cols| {
                    cols[0].vertical(|ui| {
                        field_label(ui, t(lang, "Kategori", "Category"), p);
                        let mut cnames = vec![t(lang, "Otomatik", "Auto").to_string()];
                        cnames.extend(app.categories.iter().map(|c| crate::i18n::category_display_name(lang, &c.id, &c.name)));
                        if app.new_dialog.category_index >= cnames.len() {
                            app.new_dialog.category_index = 0;
                        }
                        egui::ComboBox::from_id_salt("new_dl_cat_cb")
                            .width(ui.available_width())
                            .truncate()
                            .selected_text(&cnames[app.new_dialog.category_index])
                            .show_ui(ui, |ui| {
                                for (i, n) in cnames.iter().enumerate() {
                                    ui.selectable_value(&mut app.new_dialog.category_index, i, n);
                                }
                            });
                    });
                    cols[1].vertical(|ui| {
                        field_label(ui, t(lang, "Öncelik", "Priority"), p);
                        let prios = [
                            t(lang, "Düşük", "Low"),
                            t(lang, "Normal", "Normal"),
                            t(lang, "Yüksek", "High"),
                        ];
                        egui::ComboBox::from_id_salt("new_dl_prio_cb")
                            .width(ui.available_width())
                            .truncate()
                            .selected_text(prios[app.new_dialog.priority_index.min(2)])
                            .show_ui(ui, |ui| {
                                for (i, n) in prios.iter().enumerate() {
                                    ui.selectable_value(&mut app.new_dialog.priority_index, i, *n);
                                }
                            });
                    });
                });
                ui.add_space(GROUP_GAP);
                field_label(ui, t(lang, "Beklenen checksum", "Expected checksum"), p);
                ui.add(line_edit(&mut app.new_dialog.checksum).hint_text("sha256:... / md5:..."));
                ui.add_space(GROUP_GAP);
                field_label(ui, "Referer", p);
                ui.add(line_edit(&mut app.new_dialog.referer).hint_text("https://..."));
                ui.add_space(GROUP_GAP);
                ui.columns(2, |cols| {
                    cols[0].vertical(|ui| {
                        field_label(ui, "Cookie", p);
                        ui.add(line_edit(&mut app.new_dialog.cookie).hint_text("sid=..."));
                    });
                    cols[1].vertical(|ui| {
                        field_label(ui, "Authorization (RAM)", p);
                        ui.add(line_edit(&mut app.new_dialog.authorization).password(true).hint_text("Bearer ..."));
                    });
                });
                ui.add_space(GROUP_GAP);
                field_label(ui, t(lang, "Özel başlıklar (Ad: Değer, satır başına)", "Custom headers (Name: Value, one per line)"), p);
                ui.add(egui::TextEdit::multiline(&mut app.new_dialog.custom_headers).desired_rows(2).desired_width(f32::INFINITY));
                ui.add_space(GROUP_GAP);
                ui.checkbox(&mut app.new_dialog.media_mode, t(lang, "Akış/Medya modu (HLS/DASH)", "Stream/Media mode (HLS/DASH)"));
            });
    }

    if dup_changed {
        if app.new_dialog.url_text.trim().is_empty() {
            app.new_dialog.duplicate_warning.clear();
        }
        app.trigger_duplicate_check();
    }
}

fn show_refresh_modal(ctx: &egui::Context, app: &mut MdmApp, p: &ThemePalette) {
    let modal_id = Id::unique("mdm_refresh_modal");
    let modal = Modal::new(modal_id)
        .backdrop_color(p.backdrop);

    let resp = show_modal(ctx, modal_id, modal, p, |ui| {
        ui.set_width(480.0);
        ui.spacing_mut().item_spacing.y = 8.0;

        ui.horizontal(|ui| {
            let hdr = if app.lang.is_en() {
                format!("Refresh Link · {}", app.refresh_modal.target_name)
            } else {
                format!("Linki Yenile · {}", app.refresh_modal.target_name)
            };
            ui.label(
                egui::RichText::new(hdr)
                    .font(FontId::new(15.5, bold_family()))
                    .color(p.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_button(
                    ui,
                    icons::X,
                    crate::i18n::t(app.lang, "Kapat", "Close"),
                    false,
                    26.0,
                    p,
                )
                .clicked()
                {
                    app.refresh_modal.open = false;
                }
            });
        });

        ui.label(
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Yeni indirme bağlantısı",
                "New download URL",
            ))
            .size(12.0)
            .color(p.text_secondary),
        );
        ui.add(
            egui::TextEdit::singleline(&mut app.refresh_modal.new_url)
                .desired_width(f32::INFINITY)
                .hint_text("https://..."),
        );

        ui.label(
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Çerezler (isteğe bağlı)",
                "Cookies (optional)",
            ))
            .size(12.0)
            .color(p.text_secondary),
        );
        ui.add(
            egui::TextEdit::singleline(&mut app.refresh_modal.cookies)
                .desired_width(f32::INFINITY)
                .hint_text("sid=..."),
        );

        ui.label(
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Referer (isteğe bağlı)",
                "Referer (optional)",
            ))
            .size(12.0)
            .color(p.text_secondary),
        );
        ui.add(
            egui::TextEdit::singleline(&mut app.refresh_modal.referrer)
                .desired_width(f32::INFINITY)
                .hint_text("https://..."),
        );

        ui.label(
            egui::RichText::new(crate::i18n::t(
                app.lang,
                "Authorization (yalnızca RAM'de tutulur)",
                "Authorization (kept in RAM only)",
            ))
            .size(12.0)
            .color(p.text_secondary),
        );
        ui.add(
            egui::TextEdit::singleline(&mut app.refresh_modal.auth)
                .desired_width(f32::INFINITY)
                .password(true)
                .hint_text("Bearer ..."),
        );

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if primary_button(
                    ui,
                    Some(icons::ARROWS_CLOCKWISE),
                    crate::i18n::t(app.lang, "Yenile", "Refresh"),
                    p,
                )
                .clicked()
                {
                    app.submit_refresh_modal();
                }
                if secondary_button(
                    ui,
                    None,
                    crate::i18n::t(app.lang, "Vazgeç", "Cancel"),
                    p,
                )
                .clicked()
                {
                    app.refresh_modal.open = false;
                }
            });
        });
    });

    if resp.should_close() {
        app.refresh_modal.open = false;
    }
}

fn show_queue_modal(ctx: &egui::Context, app: &mut MdmApp, p: &ThemePalette) {
    let modal_id = Id::unique("mdm_queue_modal");
    let modal = Modal::new(modal_id)
        .backdrop_color(p.backdrop);

    let resp = show_modal(ctx, modal_id, modal, p, |ui| {
        ui.set_width(500.0);
        ui.spacing_mut().item_spacing.y = 10.0;

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(crate::i18n::t(app.lang, "Kuyruk Yönetimi", "Manage Queues"))
                    .font(FontId::new(16.0, bold_family()))
                    .color(p.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_button(
                    ui,
                    icons::X,
                    crate::i18n::t(app.lang, "Kapat", "Close"),
                    false,
                    26.0,
                    p,
                )
                .clicked()
                {
                    app.queue_modal.open = false;
                }
            });
        });

        Frame::new()
            .fill(p.surface_subtle)
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(crate::i18n::t(app.lang, "Ad", "Name"))
                                .size(11.0)
                                .color(p.text_secondary),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut app.queue_modal.name)
                                .desired_width(180.0)
                                .hint_text(crate::i18n::t(
                                    app.lang,
                                    "ör. Gece Kuyruğu",
                                    "e.g. Night Queue",
                                )),
                        );
                    });
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(crate::i18n::t(app.lang, "Eşzamanlı", "Concurrent"))
                                .size(11.0)
                                .color(p.text_secondary),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut app.queue_modal.concurrent)
                                .desired_width(70.0),
                        );
                    });
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(crate::i18n::t(app.lang, "Hız (KB/s)", "Speed (KB/s)"))
                                .size(11.0)
                                .color(p.text_secondary),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut app.queue_modal.speed_kbps)
                                .desired_width(90.0),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Max), |ui| {
                        let qbtn = if app.queue_modal.editing_id.is_some() {
                            crate::i18n::t(app.lang, "Kaydet", "Save")
                        } else {
                            crate::i18n::t(app.lang, "Ekle", "Add")
                        };
                        if primary_button(ui, Some(icons::CHECK), qbtn, p).clicked() {
                            app.submit_add_queue();
                        }
                    });
                });
            });

        let queues = app.queues.clone();
        ScrollArea::vertical()
            .id_salt("mdm_queue_modal_list")
            .max_height(240.0)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for q in queues {
                    Frame::new()
                        .fill(p.canvas)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    let q_label = crate::i18n::queue_display_name(
                                        app.lang, &q.id, &q.name,
                                    );
                                    ui.label(
                                        egui::RichText::new(q_label)
                                            .font(FontId::new(13.0, semibold_family()))
                                            .color(p.text_primary),
                                    );
                                    let spd = if q.speed_limit_bps == 0 {
                                        crate::i18n::t(app.lang, "Limitsiz", "Unlimited")
                                            .to_string()
                                    } else {
                                        format_speed(q.speed_limit_bps)
                                    };
                                    let meta = if app.lang.is_en() {
                                        format!("{} concurrent · {spd}", q.max_concurrent)
                                    } else {
                                        format!("{} eşzamanlı · {spd}", q.max_concurrent)
                                    };
                                    ui.label(
                                        egui::RichText::new(meta)
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(Align::Center),
                                    |ui| {
                                        if q.id != "default"
                                            && icon_button(
                                                ui,
                                                icons::TRASH,
                                                crate::i18n::t(app.lang, "Kuyruğu sil", "Delete queue"),
                                                true,
                                                28.0,
                                                p,
                                            )
                                            .clicked()
                                        {
                                            app.delete_queue(&q.id);
                                        }
                                        if icon_button(
                                            ui,
                                            icons::PENCIL_SIMPLE,
                                            crate::i18n::t(app.lang, "Kuyruğu düzenle", "Edit queue"),
                                            false,
                                            28.0,
                                            p,
                                        )
                                        .clicked()
                                        {
                                            app.queue_modal.editing_id = Some(q.id.clone());
                                            app.queue_modal.name = q.name.clone();
                                            app.queue_modal.concurrent = q.max_concurrent.to_string();
                                            app.queue_modal.speed_kbps = (q.speed_limit_bps / 1024).to_string();
                                        }
                                    },
                                );
                            });
                        });
                }
            });
    });

    if resp.should_close() {
        app.queue_modal.open = false;
    }
}

fn show_category_modal(ctx: &egui::Context, app: &mut MdmApp, p: &ThemePalette) {
    let modal_id = Id::unique("mdm_category_modal");
    let modal = Modal::new(modal_id)
        .backdrop_color(p.backdrop);

    let resp = show_modal(ctx, modal_id, modal, p, |ui| {
        ui.set_width(520.0);
        ui.spacing_mut().item_spacing.y = 10.0;

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(crate::i18n::t(app.lang, "Kategori Yönetimi", "Manage Categories"))
                    .font(FontId::new(16.0, bold_family()))
                    .color(p.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_button(
                    ui,
                    icons::X,
                    crate::i18n::t(app.lang, "Kapat", "Close"),
                    false,
                    26.0,
                    p,
                )
                .clicked()
                {
                    app.category_modal.open = false;
                }
            });
        });

        Frame::new()
            .fill(p.surface_subtle)
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.columns(2, |cols| {
                    cols[0].vertical(|ui| {
                        ui.label(
                            egui::RichText::new(crate::i18n::t(app.lang, "Ad", "Name"))
                                .size(11.0)
                                .color(p.text_secondary),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut app.category_modal.name)
                                .desired_width(f32::INFINITY)
                                .hint_text(crate::i18n::t(
                                    app.lang,
                                    "ör. Videolar",
                                    "e.g. Videos",
                                )),
                        );
                    });
                    cols[1].vertical(|ui| {
                        ui.label(
                            egui::RichText::new(crate::i18n::t(app.lang, "Alt klasör", "Subfolder"))
                                .size(11.0)
                                .color(p.text_secondary),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut app.category_modal.folder)
                                .desired_width(f32::INFINITY)
                                .hint_text("Videos"),
                        );
                    });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(crate::i18n::t(
                                app.lang,
                                "Uzantılar (virgülle)",
                                "Extensions (comma-separated)",
                            ))
                            .size(11.0)
                            .color(p.text_secondary),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut app.category_modal.extensions)
                                .desired_width(185.0)
                                .hint_text("mp4, mkv, webm"),
                        );
                    });
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(crate::i18n::t(
                                app.lang,
                                "URL kalıpları",
                                "URL patterns",
                            ))
                            .size(11.0)
                            .color(p.text_secondary),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut app.category_modal.url_patterns)
                                .desired_width(160.0)
                                .hint_text("*cdn*"),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Max), |ui| {
                        let cbtn = if app.category_modal.editing_id.is_some() {
                            crate::i18n::t(app.lang, "Kaydet", "Save")
                        } else {
                            crate::i18n::t(app.lang, "Ekle", "Add")
                        };
                        if primary_button(ui, Some(icons::CHECK), cbtn, p).clicked() {
                            app.submit_add_category();
                        }
                    });
                });
            });

        let cats = app.categories.clone();
        ScrollArea::vertical()
            .id_salt("mdm_cat_modal_list")
            .max_height(240.0)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if cats.is_empty() {
                    ui.label(
                        egui::RichText::new(crate::i18n::t(
                            app.lang,
                            "Henüz kategori tanımlanmadı.",
                            "No categories defined yet.",
                        ))
                        .size(12.0)
                        .color(p.text_muted),
                    );
                }
                for c in cats {
                    Frame::new()
                        .fill(p.canvas)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    let c_label = crate::i18n::category_display_name(
                                        app.lang, &c.id, &c.name,
                                    );
                                    ui.label(
                                        egui::RichText::new(c_label)
                                            .font(FontId::new(13.0, semibold_family()))
                                            .color(p.text_primary),
                                    );
                                    let mut parts = vec![format!(
                                        "{}: {}",
                                        crate::i18n::t(app.lang, "Klasör", "Folder"),
                                        c.folder
                                    )];
                                    if !c.extensions.trim().is_empty() {
                                        parts.push(format!(
                                            "{}: {}",
                                            crate::i18n::t(app.lang, "Uzantılar", "Extensions"),
                                            c.extensions
                                        ));
                                    }
                                    if !c.url_patterns.trim().is_empty() {
                                        parts.push(format!("URL: {}", c.url_patterns));
                                    }
                                    ui.label(
                                        egui::RichText::new(parts.join(" · "))
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(Align::Center),
                                    |ui| {
                                        if icon_button(
                                            ui,
                                            icons::TRASH,
                                            crate::i18n::t(app.lang, "Kategoriyi sil", "Delete category"),
                                            true,
                                            28.0,
                                            p,
                                        )
                                        .clicked()
                                        {
                                            app.delete_category(&c.id);
                                        }
                                        if icon_button(
                                            ui,
                                            icons::PENCIL_SIMPLE,
                                            crate::i18n::t(app.lang, "Kategoriyi düzenle", "Edit category"),
                                            false,
                                            28.0,
                                            p,
                                        )
                                        .clicked()
                                        {
                                            app.category_modal.editing_id = Some(c.id.clone());
                                            app.category_modal.name = c.name.clone();
                                            app.category_modal.folder = c.folder.clone();
                                            app.category_modal.extensions = c.extensions.clone();
                                            app.category_modal.url_patterns = c.url_patterns.clone();
                                        }
                                    },
                                );
                            });
                        });
                }
            });
    });

    if resp.should_close() {
        app.category_modal.open = false;
    }
}

/// Frame shared by the frameless capture and progress windows.
fn window_frame(p: &ThemePalette) -> Frame {
    Frame::new()
        .fill(p.canvas)
        .stroke(Stroke::new(1.0, p.border_strong))
        .inner_margin(Margin::same(18))
}

/// Drags a frameless window by its header, leaving the buttons on the right clickable.
fn drag_window_by(ui: &mut egui::Ui, header: egui::Rect, buttons_w: f32, id: Id) {
    let rect = egui::Rect::from_min_max(
        header.min,
        egui::pos2(header.right() - buttons_w, header.bottom()),
    );
    if ui
        .interact(rect, id, egui::Sense::click_and_drag())
        .drag_started_by(egui::PointerButton::Primary)
    {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

pub fn show_capture_prompt_viewport(ctx: &egui::Context, app: &mut MdmApp) {
    let p = app.palette;
    let lang = app.lang;
    let title = crate::i18n::t(lang, "İndirme Yakalandı — Downlark", "Download Captured — Downlark").to_string();
    let Some(probe_id) = app.capture_prompt.active.as_ref().map(|i| i.probe_id) else {
        return;
    };
    let vp_id = super::capture_viewport_id(probe_id);
    let init_h = if app.capture_prompt.active.as_ref().is_some_and(|i| i.is_ytdlp) {
        396.0
    } else {
        336.0
    };
    let builder = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size([500.0, init_h])
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top()
        .with_visible(true)
        // Must match the progress window: egui recreates the native window if it changes.
        .with_minimize_button(true)
        .with_maximize_button(false);

    let mut action_download = false;
    let mut action_queue = false;
    let mut action_cancel = false;
    let mut action_browse = false;
    let mut action_install_tools = false;
    let mut pending_cat_change: Option<usize> = None;

    let cats = app.categories.clone();
    let default_dir = app.manager.settings.lock().download_dir.clone();
    let logo_id = app.logo_texture.as_ref().map(|t| t.id());
    let queued_more = app.capture_prompt.queue.len();
    let tool_busy = !app.tool_install_progress.is_empty();

    ctx.show_viewport_immediate(vp_id, builder, |ui, _class| {
        if ui.input(|i| i.viewport().close_requested()) {
            action_cancel = true;
        }
        egui::CentralPanel::default()
            .frame(window_frame(&p))
            .show(ui, |ui| {
                let Some(item) = app.capture_prompt.active.as_mut() else {
                    return;
                };
                ui.spacing_mut().item_spacing.y = 10.0;

                // Frameless draggable header with integrated close button
                let header_resp = ui.horizontal(|ui| {
                    if let Some(tid) = logo_id {
                        ui.add(
                            egui::Image::new((tid, egui::Vec2::splat(30.0)))
                                .corner_radius(CornerRadius::same(7)),
                        );
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let heading = if queued_more > 0 {
                            if lang.is_en() {
                                format!("Download Captured (+{queued_more} waiting)")
                            } else {
                                format!("İndirme Yakalandı (+{queued_more} bekliyor)")
                            }
                        } else {
                            crate::i18n::t(lang, "İndirme Yakalandı", "Download Captured").into()
                        };
                        ui.label(
                            egui::RichText::new(heading)
                                .font(FontId::new(15.0, bold_family()))
                                .color(p.text_primary),
                        );
                        ui.label(
                            egui::RichText::new(super::url_site(&item.request.url))
                                .size(11.5)
                                .color(p.text_muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if icon_button(
                            ui,
                            icons::X,
                            crate::i18n::t(lang, "Kapat", "Close"),
                            false,
                            26.0,
                            &p,
                        )
                        .clicked()
                        {
                            action_cancel = true;
                        }
                        let badge_txt = if item.probing {
                            crate::i18n::t(lang, "Boyut alınıyor…", "Probing…").to_string()
                        } else if let Some(sz) = item.total_size {
                            super::format::format_bytes(Some(sz))
                        } else {
                            crate::i18n::t(lang, "Boyut bilinmiyor", "Unknown size").to_string()
                        };
                        Frame::new()
                            .fill(p.accent_soft)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(badge_txt)
                                        .font(FontId::new(11.5, semibold_family()))
                                        .color(p.accent),
                                );
                            });
                    });
                });
                drag_window_by(
                    ui,
                    header_resp.response.rect,
                    34.0,
                    Id::unique(("mdm_capture_prompt_drag", probe_id)),
                );

                // Filename
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        egui::RichText::new(crate::i18n::t(lang, "Dosya Adı", "Filename"))
                            .size(11.5)
                            .color(p.text_secondary),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut item.filename)
                            .desired_width(f32::INFINITY),
                    );
                });

                // Quality selector for YouTube / yt-dlp video pages
                if item.is_ytdlp {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(
                            egui::RichText::new(crate::i18n::t(lang, "Kalite / Biçim", "Quality / Format"))
                                .size(11.5)
                                .color(p.text_secondary),
                        );
                        if item.probing && item.quality_options.is_empty() {
                            ui.label(
                                egui::RichText::new(crate::i18n::t(
                                    lang,
                                    "Kaliteler yt-dlp ile alınıyor…",
                                    "Fetching qualities via yt-dlp…",
                                ))
                                .size(11.5)
                                .color(p.accent),
                            );
                        } else {
                            let cur_q_label = if item.selected_quality == 0 {
                                crate::i18n::t(lang, "En İyi Kalite (Otomatik)", "Best Quality (Auto)").to_string()
                            } else {
                                item.quality_options
                                    .get(item.selected_quality - 1)
                                    .map(|o| match o.approx_size {
                                        Some(sz) => format!("{} (~{})", o.label, super::format::format_bytes(Some(sz))),
                                        None => o.label.clone(),
                                    })
                                    .unwrap_or_else(|| crate::i18n::t(lang, "Otomatik", "Auto").into())
                            };
                            let mut new_q: Option<usize> = None;
                            egui::ComboBox::from_id_salt(("capture_prompt_quality_cb", probe_id))
                                .width(ui.available_width())
                                .selected_text(cur_q_label)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(
                                            item.selected_quality == 0,
                                            crate::i18n::t(lang, "En İyi Kalite (Otomatik)", "Best Quality (Auto)"),
                                        )
                                        .clicked()
                                    {
                                        new_q = Some(0);
                                    }
                                    for (qi, opt) in item.quality_options.iter().enumerate() {
                                        let lbl = match opt.approx_size {
                                            Some(sz) => format!("{} (~{})", opt.label, super::format::format_bytes(Some(sz))),
                                            None => opt.label.clone(),
                                        };
                                        if ui.selectable_label(item.selected_quality == qi + 1, lbl).clicked() {
                                            new_q = Some(qi + 1);
                                        }
                                    }
                                });
                            if let Some(qidx) = new_q {
                                item.selected_quality = qidx;
                                if qidx > 0 {
                                    if let Some(opt) = item.quality_options.get(qidx - 1) {
                                        item.total_size = opt.approx_size;
                                        let (stem, _) = crate::engine::filename::split_compound_ext(&item.filename);
                                        let target_ext = if opt.audio_only { opt.ext.as_str() } else { "mp4" };
                                        item.filename = format!("{stem}.{target_ext}");
                                    }
                                }
                            }
                            if let Some(ref err) = item.quality_error {
                                ui.label(egui::RichText::new(err).size(10.5).color(p.warning));
                            }
                        }
                    });
                }

                // Category dropdown
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        egui::RichText::new(crate::i18n::t(lang, "Kategori", "Category"))
                            .size(11.5)
                            .color(p.text_secondary),
                    );
                    let cur_label = if item.category_index == 0 {
                        crate::i18n::t(lang, "Genel (Varsayılan)", "General (Default)").to_string()
                    } else {
                        cats.get(item.category_index - 1)
                            .map(|c| crate::i18n::category_display_name(lang, &c.id, &c.name))
                            .unwrap_or_else(|| crate::i18n::t(lang, "Genel", "General").into())
                    };
                    egui::ComboBox::from_id_salt(("capture_prompt_cat_cb", probe_id))
                        .width(ui.available_width())
                        .selected_text(cur_label)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    item.category_index == 0,
                                    crate::i18n::t(lang, "Genel (Varsayılan)", "General (Default)"),
                                )
                                .clicked()
                            {
                                pending_cat_change = Some(0);
                            }
                            for (i, c) in cats.iter().enumerate() {
                                let lbl = crate::i18n::category_display_name(lang, &c.id, &c.name);
                                if ui
                                    .selectable_label(item.category_index == i + 1, lbl)
                                    .clicked()
                                {
                                    pending_cat_change = Some(i + 1);
                                }
                            }
                        });
                });

                // Save folder
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        egui::RichText::new(crate::i18n::t(lang, "Kayıt Klasörü", "Save Folder"))
                            .size(11.5)
                            .color(p.text_secondary),
                    );
                    ui.horizontal(|ui| {
                        let w = (ui.available_width() - 88.0).max(160.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut item.dest_dir)
                                .desired_width(w),
                        );
                        if secondary_button(
                            ui,
                            Some(icons::FOLDER),
                            crate::i18n::t(lang, "Seç", "Browse"),
                            &p,
                        )
                        .clicked()
                        {
                            action_browse = true;
                        }
                    });
                });

                // Optional missing media tools notice
                if item.needs_media_tools {
                    Frame::new()
                        .fill(p.warning_bg)
                        .stroke(Stroke::new(1.0, p.warning))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(icon_rich(icons::INFO, 14.0, p.warning));
                                ui.label(
                                    egui::RichText::new(crate::i18n::t(
                                        lang,
                                        "Bu akış için yt-dlp/ffmpeg önerilir.",
                                        "yt-dlp/ffmpeg recommended for this stream.",
                                    ))
                                    .size(11.5)
                                    .color(p.text_primary),
                                );
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    let btn_lbl = if tool_busy {
                                        crate::i18n::t(lang, "Kuruluyor…", "Installing…")
                                    } else {
                                        crate::i18n::t(lang, "Kur", "Install")
                                    };
                                    if !tool_busy
                                        && secondary_button(ui, Some(icons::DOWNLOAD_SIMPLE), btn_lbl, &p).clicked()
                                    {
                                        action_install_tools = true;
                                    } else if tool_busy {
                                        ui.label(egui::RichText::new(btn_lbl).size(11.0).color(p.accent));
                                    }
                                });
                            });
                        });
                }

                if item.probing || tool_busy {
                    ctx.request_repaint_after(std::time::Duration::from_millis(120));
                }

                // Footer
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.checkbox(
                        &mut item.dont_ask_again,
                        egui::RichText::new(crate::i18n::t(
                            lang,
                            "Sormadan otomatik başlat",
                            "Auto-start without asking",
                        ))
                        .size(11.5)
                        .color(p.text_secondary),
                    );
                });
                ui.horizontal(|ui| {
                    if secondary_button(
                        ui,
                        None,
                        crate::i18n::t(lang, "İptal", "Cancel"),
                        &p,
                    )
                    .clicked()
                    {
                        action_cancel = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if primary_button(
                            ui,
                            Some(icons::DOWNLOAD_SIMPLE),
                            crate::i18n::t(lang, "Şimdi İndir", "Download Now"),
                            &p,
                        )
                        .clicked()
                        {
                            action_download = true;
                        }
                        if secondary_button(
                            ui,
                            Some(icons::QUEUE),
                            crate::i18n::t(lang, "Kuyruğa Ekle", "Queue"),
                            &p,
                        )
                        .clicked()
                        {
                            action_queue = true;
                        }
                    });
                });
            });
    });

    if let Some(new_idx) = pending_cat_change {
        if let Some(ref mut item) = app.capture_prompt.active {
            item.category_index = new_idx;
            if new_idx == 0 {
                item.dest_dir = default_dir;
            } else if let Some(cat) = cats.get(new_idx - 1) {
                item.dest_dir = crate::engine::queue::resolve_folder_against(&default_dir, &cat.folder);
            }
        }
    }
    if action_browse {
        app.pick_capture_folder();
    }
    if action_install_tools {
        app.install_all_missing_tools_async();
    }
    if action_download || action_queue || action_cancel {
        ctx.request_repaint();
    }
    if action_download {
        app.accept_capture_prompt(true);
    } else if action_queue {
        app.accept_capture_prompt(false);
    } else if action_cancel {
        app.dismiss_capture_prompt();
    }
}

const PROGRESS_WINDOW_SIZE: [f32; 2] = [500.0, 256.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProgressAction {
    Close,
    Pause,
    Resume,
    Retry,
    Cancel,
    Reveal,
    Open,
    OpenConfirmed,
    Limit(u64),
}

pub fn show_progress_windows(ctx: &egui::Context, app: &mut MdmApp) {
    if app.capture_prompt.windows.is_empty() {
        return;
    }
    let mut windows = std::mem::take(&mut app.capture_prompt.windows);
    let before = windows.len();
    windows.retain_mut(|w| show_progress_window(ctx, app, w));
    if windows.len() != before {
        ctx.request_repaint();
    }
    app.capture_prompt.windows = windows;
    app.sync_progress_open();
}

/// Draws one window and applies its action. Returns `false` once it should close;
/// closing never stops the download.
fn show_progress_window(ctx: &egui::Context, app: &mut MdmApp, w: &mut ProgressWindow) -> bool {
    let p = app.palette;
    let lang = app.lang;
    let name = w.view.as_ref().map_or(w.filename.as_str(), |v| v.filename.as_str());
    let title = match w.view.as_ref() {
        Some(v) if v.total_size.is_some_and(|t| t > 0) || v.status == "completed" => {
            let pct = (progress_ratio(v) * 100.0).floor();
            let pct = if lang.is_en() {
                format!("{pct}%")
            } else {
                format!("%{pct}")
            };
            format!("{pct} — {name} — Downlark")
        }
        _ => format!("{name} — Downlark"),
    };
    let builder = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(PROGRESS_WINDOW_SIZE)
        .with_decorations(false)
        .with_resizable(false)
        .with_window_level(egui::WindowLevel::Normal)
        .with_visible(true)
        .with_minimize_button(true)
        .with_maximize_button(false);

    let mut action = None;
    ctx.show_viewport_immediate(super::capture_viewport_id(w.probe_id), builder, |ui, _class| {
        if ui.input(|i| i.viewport().close_requested()) {
            action = Some(ProgressAction::Close);
        }
        egui::CentralPanel::default()
            .frame(window_frame(&p))
            .show(ui, |ui| progress_window_body(ui, w, &p, lang, &mut action));
    });

    let Some(action) = action else {
        return true;
    };
    ctx.request_repaint();
    let dest = w.view.as_ref().map(|v| v.dest_path.clone());
    let id = w.download_id.clone();
    match (action, id, dest) {
        (ProgressAction::Close, _, _) => return false,
        (ProgressAction::Pause, Some(id), _) => app.run_id_op(&id, "pause"),
        (ProgressAction::Resume, Some(id), _) => app.run_id_op(&id, "resume"),
        (ProgressAction::Retry, Some(id), _) => app.run_id_op(&id, "retry"),
        (ProgressAction::Cancel, Some(id), _) => app.run_id_op(&id, "cancel"),
        (ProgressAction::Limit(bps), Some(id), _) => {
            match app.manager.set_download_speed_limit(&id, bps) {
                Ok(()) => {
                    if let Some(view) = w.view.as_mut() {
                        view.speed_limit_bps = bps;
                    }
                }
                Err(err) => app.push_toast(super::widgets::ToastKind::Error, err.to_string()),
            }
        }
        (ProgressAction::Reveal, _, Some(dest)) => super::platform::reveal_path(&dest),
        (ProgressAction::Open, _, Some(dest)) => {
            if super::platform::is_executable_extension(&dest) {
                w.confirm_open = true;
            } else {
                super::platform::open_path(&dest);
            }
        }
        (ProgressAction::OpenConfirmed, _, Some(dest)) => {
            w.confirm_open = false;
            super::platform::open_path(&dest);
        }
        _ => {}
    }
    true
}

fn progress_window_body(
    ui: &mut egui::Ui,
    w: &mut ProgressWindow,
    p: &ThemePalette,
    lang: Lang,
    action: &mut Option<ProgressAction>,
) {
    ui.spacing_mut().item_spacing.y = 8.0;
    let view = w.view.as_ref();
    let status = view.map_or("", |v| v.status.as_str());
    let name = view.map_or(w.filename.as_str(), |v| v.filename.as_str());

    let header = ui.horizontal(|ui| {
        file_type_badge(ui, name, 30.0, p);
        let text_w = (ui.available_width() - 70.0).max(80.0);
        ui.vertical(|ui| {
            ui.set_width(text_w);
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(
                egui::Label::new(
                    egui::RichText::new(name)
                        .font(FontId::new(14.0, bold_family()))
                        .color(p.text_primary),
                )
                .truncate(),
            );
            ui.add(
                egui::Label::new(egui::RichText::new(&w.site).size(11.5).color(p.text_muted))
                    .truncate(),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if icon_button(ui, icons::X, t(lang, "Kapat", "Close"), false, 26.0, p).clicked() {
                *action = Some(ProgressAction::Close);
            }
            if icon_button(ui, icons::MINUS, t(lang, "Küçült", "Minimize"), false, 26.0, p)
                .clicked()
            {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        });
    });
    drag_window_by(
        ui,
        header.response.rect,
        62.0,
        Id::unique(("mdm_progress_drag", w.probe_id)),
    );

    // Percent and byte counts
    ui.horizontal(|ui| {
        let percent = view.map_or_else(|| "—".to_string(), |v| percent_text_lang(v, lang));
        ui.label(
            egui::RichText::new(percent)
                .font(FontId::new(22.0, bold_family()))
                .color(p.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            let amounts = view.map_or_else(String::new, |v| {
                format!(
                    "{} / {}",
                    format_bytes(Some(v.downloaded)),
                    format_bytes(v.total_size)
                )
            });
            ui.label(
                egui::RichText::new(amounts)
                    .font(FontId::new(12.0, medium_family()))
                    .color(p.text_secondary),
            );
        });
    });

    let color = match status {
        "completed" => p.success,
        "paused" => p.warning,
        "error" => p.danger,
        _ => p.accent_solid,
    };
    let width = ui.available_width();
    let (bar, _) = ui.allocate_exact_size(egui::vec2(width, 8.0), egui::Sense::hover());
    match view {
        Some(v) if status == "downloading" && v.total_size.is_none() => {
            paint_indeterminate_bar(ui, bar, color, p);
        }
        _ => {
            let ratio = smooth_ratio(
                ui.ctx(),
                Id::unique(("win_bar", w.probe_id)),
                view.map_or(0.0, progress_ratio),
                width,
            );
            paint_progress_bar(ui.painter(), bar, ratio, color, p);
        }
    }
    match view.and_then(|v| v.total_size) {
        Some(total) if total > 0 && !w.segments.is_empty() => {
            segment_bar(ui, total, &w.segments, width, 6.0, color, p);
        }
        _ => {
            ui.allocate_exact_size(egui::vec2(width, 6.0), egui::Sense::hover());
        }
    }

    // Fixed-height middle area: telemetry, or the message that needs attention.
    let auto_retry = view.is_some_and(|v| v.auto_retry);
    ui.allocate_ui_with_layout(
        egui::vec2(width, 40.0),
        egui::Layout::top_down(Align::Min),
        |ui| {
            ui.set_min_size(egui::vec2(width, 40.0));
            ui.spacing_mut().item_spacing.y = 3.0;
            let line = |ui: &mut egui::Ui, text: &str, color: egui::Color32| {
                ui.add(
                    egui::Label::new(egui::RichText::new(text).size(12.0).color(color)).truncate(),
                )
                .on_hover_text(text);
            };
            let failure = w.error.clone().or_else(|| {
                view.filter(|v| v.status == "error" && !v.auto_retry)
                    .and_then(|v| v.error.clone())
            });
            if w.confirm_cancel {
                line(
                    ui,
                    t(
                        lang,
                        "İptal edilsin mi? İnen kısım silinir.",
                        "Cancel download? The downloaded part is deleted.",
                    ),
                    p.danger,
                );
            } else if w.confirm_open {
                line(
                    ui,
                    t(
                        lang,
                        "Bu dosya bir program çalıştırabilir. Açılsın mı?",
                        "This file can run a program. Open it?",
                    ),
                    p.warning,
                );
            } else if let Some(err) = failure {
                let guide = crate::engine::errors::describe_error_text_lang(&err, lang);
                line(ui, &guide.title, p.danger);
                line(ui, &guide.solution, p.text_secondary);
            } else if let Some(v) = view {
                ui.horizontal(|ui| {
                    stat(ui, t(lang, "Hız", "Speed"), &format_speed(v.speed_bps), p);
                    stat(
                        ui,
                        t(lang, "Kalan süre", "Remaining"),
                        &format_eta_lang(v.eta_secs, lang),
                        p,
                    );
                    stat(
                        ui,
                        t(lang, "Bağlantı", "Connections"),
                        &if v.status == "downloading" {
                            v.connections.to_string()
                        } else {
                            "—".to_string()
                        },
                        p,
                    );
                    if auto_retry {
                        line(
                            ui,
                            t(lang, "otomatik yeniden denenecek", "will retry automatically"),
                            p.warning,
                        );
                    } else if v.status != "completed" {
                        speed_limit_combo(ui, w.probe_id, v.speed_limit_bps, lang, action);
                    }
                });
            } else {
                line(ui, t(lang, "Başlatılıyor…", "Starting…"), p.text_secondary);
            }
        },
    );

    ui.add_space((ui.available_height() - 32.0).max(0.0));
    ui.horizontal(|ui| {
        let ready = w.download_id.is_some();
        if w.error.is_some() {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if primary_button(ui, None, t(lang, "Kapat", "Close"), p).clicked() {
                    *action = Some(ProgressAction::Close);
                }
            });
        } else if w.confirm_cancel {
            if secondary_button(ui, None, t(lang, "Vazgeç", "Keep downloading"), p).clicked() {
                w.confirm_cancel = false;
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if danger_button(ui, None, t(lang, "Evet, iptal et", "Yes, cancel"), p).clicked() {
                    w.confirm_cancel = false;
                    *action = Some(ProgressAction::Cancel);
                }
            });
        } else if w.confirm_open {
            if secondary_button(ui, None, t(lang, "Vazgeç", "Back"), p).clicked() {
                w.confirm_open = false;
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if primary_button(ui, None, t(lang, "Evet, aç", "Yes, open"), p).clicked() {
                    *action = Some(ProgressAction::OpenConfirmed);
                }
            });
        } else if status == "completed" {
            if secondary_button(ui, None, t(lang, "Kapat", "Close"), p).clicked() {
                *action = Some(ProgressAction::Close);
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if primary_button(ui, Some(icons::FILE), t(lang, "Aç", "Open"), p).clicked() {
                    *action = Some(ProgressAction::Open);
                }
                let reveal = t(lang, "Klasörde Göster", "Show in Folder");
                if secondary_button(ui, Some(icons::FOLDER), reveal, p).clicked() {
                    *action = Some(ProgressAction::Reveal);
                }
            });
        } else {
            ui.add_enabled_ui(ready, |ui| {
                if secondary_button(ui, None, t(lang, "İptal", "Cancel"), p).clicked() {
                    w.confirm_cancel = true;
                }
            });
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(ready, |ui| {
                    let (icon, label, next) =
                        if matches!(status, "downloading" | "queued" | "") || auto_retry {
                            (icons::PAUSE, t(lang, "Duraklat", "Pause"), ProgressAction::Pause)
                        } else if status == "error" {
                            (
                                icons::ARROW_CLOCKWISE,
                                t(lang, "Yeniden Dene", "Retry"),
                                ProgressAction::Retry,
                            )
                        } else {
                            (icons::PLAY, t(lang, "Sürdür", "Resume"), ProgressAction::Resume)
                        };
                    if primary_button(ui, Some(icon), label, p).clicked() {
                        *action = Some(next);
                    }
                });
                let background = t(lang, "Arka Plana Al", "Run in Background");
                if secondary_button(ui, None, background, p).clicked() {
                    *action = Some(ProgressAction::Close);
                }
            });
        }
    });
}

fn stat(ui: &mut egui::Ui, label: &str, value: &str, p: &ThemePalette) {
    ui.vertical(|ui| {
        ui.set_width(74.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(egui::RichText::new(label).size(10.5).color(p.text_muted));
        ui.label(
            egui::RichText::new(value)
                .font(FontId::new(12.5, semibold_family()))
                .color(p.text_primary),
        );
    });
}

fn speed_limit_combo(
    ui: &mut egui::Ui,
    probe_id: u64,
    bps: u64,
    lang: Lang,
    action: &mut Option<ProgressAction>,
) {
    let current = speed_limit_index_for_bps(bps);
    let text = if current < 0 {
        format_speed(bps)
    } else {
        speed_limit_label_lang(current, lang).to_string()
    };
    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
        egui::ComboBox::from_id_salt(("mdm_progress_limit", probe_id))
            .width(110.0)
            .selected_text(text)
            .show_ui(ui, |ui| {
                for i in 0..=4 {
                    let label = speed_limit_label_lang(i, lang);
                    if ui.selectable_label(current == i, label).clicked() {
                        *action = Some(ProgressAction::Limit(speed_limit_bps_for_index(i)));
                    }
                }
            })
            .response
            .on_hover_text(t(lang, "Hız sınırı", "Speed limit"));
    });
}

#[cfg(test)]
mod tests {
    use super::{focus_field, line_edit};

    fn pass(ctx: &egui::Context, events: Vec<egui::Event>, text: &mut String, focus: bool) {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let r = ui.add(line_edit(text));
            if focus {
                focus_field(ui.ctx(), &r, text, true);
            }
        });
        out.textures_delta.clear();
    }

    #[test]
    fn paste_replaces_a_prefilled_url() {
        let ctx = egui::Context::default();
        let mut text = String::from("https://old.example/file.zip");
        pass(&ctx, Vec::new(), &mut text, true);
        pass(&ctx, Vec::new(), &mut text, false);
        pass(&ctx, vec![egui::Event::Paste("https://new.example/a.zip".into())], &mut text, false);
        assert_eq!(text, "https://new.example/a.zip");
    }
}
