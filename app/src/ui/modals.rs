use egui::epaint::Shadow;
use egui::{Align, CornerRadius, FontId, Frame, Id, Margin, Modal, ScrollArea, Stroke};
use egui_phosphor::regular as icons;

use super::format::format_speed;
use super::theme::{bold_family, icon_rich, icon_text_job, medium_family, semibold_family, ThemePalette};
use super::widgets::{icon_button, primary_button, secondary_button, segmented_tabs};
use super::MdmApp;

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

pub fn show_modals(ctx: &egui::Context, app: &mut MdmApp) {
    let p = app.palette;

    if app.new_dialog.open {
        show_new_download_modal(ctx, app, &p);
    } else if app.refresh_modal.open {
        show_refresh_modal(ctx, app, &p);
    } else if app.queue_modal.open {
        show_queue_modal(ctx, app, &p);
    } else if app.category_modal.open {
        show_category_modal(ctx, app, &p);
    }
}

fn show_new_download_modal(ctx: &egui::Context, app: &mut MdmApp, p: &ThemePalette) {
    let modal = Modal::new(Id::unique("mdm_new_dl_modal"))
        .backdrop_color(p.backdrop)
        .frame(modal_frame(p));

    let resp = modal.show(ctx, |ui| {
        ui.set_width(560.0);
        ui.spacing_mut().item_spacing.y = 10.0;

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Yeni İndirme")
                    .font(FontId::new(17.0, bold_family()))
                    .color(p.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icons::X, "Kapat (Esc)", false, 26.0, p).clicked() {
                    app.new_dialog.open = false;
                }
            });
        });

        let modes = ["Tekli URL", "Toplu URL", "Wildcard", "cURL"];
        segmented_tabs(ui, &modes, &mut app.new_dialog.mode, p);

        let mut dup_changed = false;
        match app.new_dialog.mode {
            0 | 2 => {
                let is_wc = app.new_dialog.mode == 2;
                let lbl = if is_wc {
                    "Wildcard URL (ör. https://ornek.com/parca_[01-10].rar)"
                } else {
                    "İndirme bağlantısı (URL)"
                };
                ui.label(egui::RichText::new(lbl).size(12.0).color(p.text_secondary));
                let edit = egui::TextEdit::singleline(&mut app.new_dialog.url_text)
                    .desired_width(f32::INFINITY)
                    .hint_text(if is_wc {
                        "https://ornek.com/dosya_[01-12].zip"
                    } else {
                        "https://ornek.com/dosya.zip"
                    });
                let r = ui.add(edit);
                if app.new_dialog.focus_url {
                    r.request_focus();
                    app.new_dialog.focus_url = false;
                }
                if r.changed() {
                    dup_changed = true;
                }
            }
            1 | 3 => {
                let is_curl = app.new_dialog.mode == 3;
                let lbl = if is_curl {
                    "cURL komutu"
                } else {
                    "Her satıra bir http:// veya https:// bağlantısı"
                };
                ui.label(egui::RichText::new(lbl).size(12.0).color(p.text_secondary));
                ui.add(
                    egui::TextEdit::multiline(&mut app.new_dialog.batch_text)
                        .desired_rows(5)
                        .desired_width(f32::INFINITY),
                );
            }
            _ => {}
        }

        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                ui.label(
                    egui::RichText::new("Dosya adı (isteğe bağlı)")
                        .size(12.0)
                        .color(p.text_secondary),
                );
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut app.new_dialog.filename)
                            .desired_width(f32::INFINITY)
                            .hint_text("Otomatik"),
                    )
                    .changed()
                {
                    dup_changed = true;
                }
            });
            cols[1].vertical(|ui| {
                ui.label(
                    egui::RichText::new("Kuyruk")
                        .size(12.0)
                        .color(p.text_secondary),
                );
                let qnames: Vec<String> = if app.queues.is_empty() {
                    vec!["Genel".into()]
                } else {
                    app.queues.iter().map(|q| q.name.clone()).collect()
                };
                if app.new_dialog.queue_index >= qnames.len() {
                    app.new_dialog.queue_index = 0;
                }
                egui::ComboBox::from_id_salt("new_dl_queue_cb")
                    .width(248.0)
                    .selected_text(&qnames[app.new_dialog.queue_index])
                    .show_ui(ui, |ui| {
                        for (i, n) in qnames.iter().enumerate() {
                            ui.selectable_value(&mut app.new_dialog.queue_index, i, n);
                        }
                    });
            });
        });

        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new("Kayıt klasörü")
                    .size(12.0)
                    .color(p.text_secondary),
            );
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 88.0).max(160.0);
                ui.add(
                    egui::TextEdit::singleline(&mut app.new_dialog.dest_dir).desired_width(w),
                );
                if secondary_button(ui, Some(icons::FOLDER), "Seç", p).clicked() {
                    app.pick_new_dest_folder();
                }
            });
        });

        // Collapsible advanced section
        let adv_icon = if app.new_dialog.advanced_open {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        if ui
            .add(
                egui::Button::new(icon_text_job(
                    adv_icon,
                    "Gelişmiş (Bağlantı sayısı & Checksum)",
                    12.0,
                    12.0,
                    medium_family(),
                    p.text_secondary,
                    p.text_secondary,
                ))
                .frame(false),
            )
            .clicked()
        {
            app.new_dialog.advanced_open = !app.new_dialog.advanced_open;
        }
        if app.new_dialog.advanced_open {
            Frame::new()
                .fill(p.surface_subtle)
                .corner_radius(CornerRadius::same(9))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.columns(2, |cols| {
                        cols[0].vertical(|ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Bağlantı sayısı: {}",
                                    app.new_dialog.connections
                                ))
                                .size(12.0)
                                .color(p.text_secondary),
                            );
                            ui.add(
                                egui::Slider::new(&mut app.new_dialog.connections, 1..=16)
                                    .show_value(false),
                            );
                        });
                        cols[1].vertical(|ui| {
                            ui.label(
                                egui::RichText::new("Beklenen checksum")
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut app.new_dialog.checksum)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("sha256:... / md5:..."),
                            );
                        });
                    });
                });
        }

        if dup_changed {
            app.trigger_duplicate_check();
        }

        if !app.new_dialog.duplicate_warning.is_empty() {
            Frame::new()
                .fill(p.warning_bg)
                .stroke(Stroke::new(1.0, p.warning))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(icon_rich(icons::WARNING, 14.0, p.warning));
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&app.new_dialog.duplicate_warning)
                                    .size(12.0)
                                    .color(p.warning),
                            )
                            .wrap(),
                        );
                    });
                });
        }

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if primary_button(ui, Some(icons::DOWNLOAD_SIMPLE), "Başlat", p).clicked() {
                    app.submit_new_dialog();
                }
                if secondary_button(ui, None, "Vazgeç", p).clicked() {
                    app.new_dialog.open = false;
                }
            });
        });
    });

    if resp.should_close() {
        app.new_dialog.open = false;
    }
}

fn show_refresh_modal(ctx: &egui::Context, app: &mut MdmApp, p: &ThemePalette) {
    let modal = Modal::new(Id::unique("mdm_refresh_modal"))
        .backdrop_color(p.backdrop)
        .frame(modal_frame(p));

    let resp = modal.show(ctx, |ui| {
        ui.set_width(480.0);
        ui.spacing_mut().item_spacing.y = 8.0;

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("Linki Yenile · {}", app.refresh_modal.target_name))
                    .font(FontId::new(15.5, bold_family()))
                    .color(p.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icons::X, "Kapat", false, 26.0, p).clicked() {
                    app.refresh_modal.open = false;
                }
            });
        });

        ui.label(egui::RichText::new("Yeni indirme bağlantısı").size(12.0).color(p.text_secondary));
        ui.add(
            egui::TextEdit::singleline(&mut app.refresh_modal.new_url)
                .desired_width(f32::INFINITY)
                .hint_text("https://..."),
        );

        ui.label(egui::RichText::new("Çerezler (isteğe bağlı)").size(12.0).color(p.text_secondary));
        ui.add(
            egui::TextEdit::singleline(&mut app.refresh_modal.cookies)
                .desired_width(f32::INFINITY)
                .hint_text("sid=..."),
        );

        ui.label(egui::RichText::new("Referer (isteğe bağlı)").size(12.0).color(p.text_secondary));
        ui.add(
            egui::TextEdit::singleline(&mut app.refresh_modal.referrer)
                .desired_width(f32::INFINITY)
                .hint_text("https://..."),
        );

        ui.label(
            egui::RichText::new("Authorization (yalnızca RAM'de tutulur)")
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
                if primary_button(ui, Some(icons::ARROWS_CLOCKWISE), "Yenile", p).clicked() {
                    app.submit_refresh_modal();
                }
                if secondary_button(ui, None, "Vazgeç", p).clicked() {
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
    let modal = Modal::new(Id::unique("mdm_queue_modal"))
        .backdrop_color(p.backdrop)
        .frame(modal_frame(p));

    let resp = modal.show(ctx, |ui| {
        ui.set_width(500.0);
        ui.spacing_mut().item_spacing.y = 10.0;

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Kuyruk Yönetimi")
                    .font(FontId::new(16.0, bold_family()))
                    .color(p.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icons::X, "Kapat", false, 26.0, p).clicked() {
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
                        ui.label(egui::RichText::new("Ad").size(11.0).color(p.text_secondary));
                        ui.add(
                            egui::TextEdit::singleline(&mut app.queue_modal.name)
                                .desired_width(180.0)
                                .hint_text("ör. Gece Kuyruğu"),
                        );
                    });
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("Eşzamanlı").size(11.0).color(p.text_secondary));
                        ui.add(
                            egui::TextEdit::singleline(&mut app.queue_modal.concurrent)
                                .desired_width(70.0),
                        );
                    });
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("Hız (KB/s)").size(11.0).color(p.text_secondary));
                        ui.add(
                            egui::TextEdit::singleline(&mut app.queue_modal.speed_kbps)
                                .desired_width(90.0),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Max), |ui| {
                        if primary_button(ui, Some(icons::PLUS), "Ekle", p).clicked() {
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
                                    ui.label(
                                        egui::RichText::new(&q.name)
                                            .font(FontId::new(13.0, semibold_family()))
                                            .color(p.text_primary),
                                    );
                                    let spd = if q.speed_limit_bps == 0 {
                                        "Limitsiz".to_string()
                                    } else {
                                        format_speed(q.speed_limit_bps)
                                    };
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} eşzamanlı · {spd}",
                                            q.max_concurrent
                                        ))
                                        .size(11.5)
                                        .color(p.text_secondary),
                                    );
                                });
                                if q.id != "default" {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(Align::Center),
                                        |ui| {
                                            if icon_button(
                                                ui,
                                                icons::TRASH,
                                                "Kuyruğu sil",
                                                true,
                                                28.0,
                                                p,
                                            )
                                            .clicked()
                                            {
                                                app.delete_queue(&q.id);
                                            }
                                        },
                                    );
                                }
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
    let modal = Modal::new(Id::unique("mdm_category_modal"))
        .backdrop_color(p.backdrop)
        .frame(modal_frame(p));

    let resp = modal.show(ctx, |ui| {
        ui.set_width(520.0);
        ui.spacing_mut().item_spacing.y = 10.0;

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Kategori Yönetimi")
                    .font(FontId::new(16.0, bold_family()))
                    .color(p.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icons::X, "Kapat", false, 26.0, p).clicked() {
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
                        ui.label(egui::RichText::new("Ad").size(11.0).color(p.text_secondary));
                        ui.add(
                            egui::TextEdit::singleline(&mut app.category_modal.name)
                                .desired_width(f32::INFINITY)
                                .hint_text("ör. Videolar"),
                        );
                    });
                    cols[1].vertical(|ui| {
                        ui.label(egui::RichText::new("Alt klasör").size(11.0).color(p.text_secondary));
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
                            egui::RichText::new("Uzantılar (virgülle)")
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
                            egui::RichText::new("URL kalıpları")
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
                        if primary_button(ui, Some(icons::PLUS), "Ekle", p).clicked() {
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
                        egui::RichText::new("Henüz kategori tanımlanmadı.")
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
                                    ui.label(
                                        egui::RichText::new(&c.name)
                                            .font(FontId::new(13.0, semibold_family()))
                                            .color(p.text_primary),
                                    );
                                    let mut parts = vec![format!("Klasör: {}", c.folder)];
                                    if !c.extensions.trim().is_empty() {
                                        parts.push(format!("Uzantılar: {}", c.extensions));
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
                                            "Kategoriyi sil",
                                            true,
                                            28.0,
                                            p,
                                        )
                                        .clicked()
                                        {
                                            app.delete_category(&c.id);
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
