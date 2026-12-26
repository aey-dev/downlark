use egui::{Align, CornerRadius, FontId, Frame, Margin, ScrollArea, Sense, Ui, Vec2};
use egui_phosphor::regular as icons;

use super::format::format_power_action;
use super::theme::{bold_family, icon_family, semibold_family};
use super::widgets::{card_frame, icon_button, primary_button, secondary_button, toggle_switch};
use super::MdmApp;

pub fn show_scheduler(ui: &mut Ui, app: &mut MdmApp) {
    let p = app.palette;

    Frame::new()
        .fill(p.canvas)
        .inner_margin(Margin::symmetric(24, 14))
        .show(ui, |ui| {
            // Header
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        egui::RichText::new("Zamanlayıcı")
                            .font(FontId::new(22.0, bold_family()))
                            .color(p.text_primary),
                    );
                    ui.label(
                        egui::RichText::new(
                            "Kuyrukları belirlediğiniz saatlerde otomatik başlatıp durdurun.",
                        )
                        .size(12.5)
                        .color(p.text_secondary),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let lbl = if app.schedule_form.open {
                        "Formu gizle"
                    } else {
                        "Yeni Zamanlama"
                    };
                    let icon = if app.schedule_form.open {
                        icons::X
                    } else {
                        icons::PLUS
                    };
                    if app.schedule_form.open {
                        if secondary_button(ui, Some(icon), lbl, &p).clicked() {
                            app.schedule_form.open = false;
                        }
                    } else if primary_button(ui, Some(icon), lbl, &p).clicked() {
                        app.schedule_form.open = true;
                    }
                });
            });

            ui.add_space(16.0);

            ScrollArea::vertical()
                .id_salt("mdm_scheduler_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 12.0;

                    if app.schedule_form.open {
                        card_frame(&p).show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("Yeni Zamanlama Kuralı")
                                    .font(FontId::new(14.5, semibold_family()))
                                    .color(p.text_primary),
                            );
                            ui.add_space(8.0);

                            let queue_names: Vec<String> = if app.queues.is_empty() {
                                vec!["Genel".to_string()]
                            } else {
                                app.queues.iter().map(|q| q.name.clone()).collect()
                            };
                            if app.schedule_form.queue_index >= queue_names.len() {
                                app.schedule_form.queue_index = 0;
                            }

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new("Kuyruk")
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                    egui::ComboBox::from_id_salt("sched_queue_cb")
                                        .width(190.0)
                                        .selected_text(&queue_names[app.schedule_form.queue_index])
                                        .show_ui(ui, |ui| {
                                            for (idx, qn) in queue_names.iter().enumerate() {
                                                ui.selectable_value(
                                                    &mut app.schedule_form.queue_index,
                                                    idx,
                                                    qn,
                                                );
                                            }
                                        });
                                });

                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new("Tür")
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                    let kinds = ["Haftalık (her gün)", "Tek seferlik"];
                                    egui::ComboBox::from_id_salt("sched_kind_cb")
                                        .width(160.0)
                                        .selected_text(kinds[app.schedule_form.kind_index.min(1)])
                                        .show_ui(ui, |ui| {
                                            for (idx, k) in kinds.iter().enumerate() {
                                                ui.selectable_value(
                                                    &mut app.schedule_form.kind_index,
                                                    idx,
                                                    *k,
                                                );
                                            }
                                        });
                                });

                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new("Bitiş güç eylemi")
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                    let powers =
                                        ["Yok", "Uyku", "Hazırda beklet", "Kilitle", "Kapat"];
                                    egui::ComboBox::from_id_salt("sched_power_cb")
                                        .width(150.0)
                                        .selected_text(powers[app.schedule_form.power_index.min(4)])
                                        .show_ui(ui, |ui| {
                                            for (idx, pw) in powers.iter().enumerate() {
                                                ui.selectable_value(
                                                    &mut app.schedule_form.power_index,
                                                    idx,
                                                    *pw,
                                                );
                                            }
                                        });
                                });
                            });

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new("Başlama (SS:DD)")
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut app.schedule_form.start_hm,
                                        )
                                        .desired_width(110.0)
                                        .hint_text("02:00"),
                                    );
                                });
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new("Durdurma (SS:DD, opsiyonel)")
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.schedule_form.stop_hm)
                                            .desired_width(130.0)
                                            .hint_text("07:00"),
                                    );
                                });
                                ui.with_layout(egui::Layout::right_to_left(Align::Max), |ui| {
                                    if primary_button(ui, Some(icons::CHECK), "Kural ekle", &p)
                                        .clicked()
                                    {
                                        app.submit_add_schedule();
                                    }
                                    if secondary_button(ui, None, "Vazgeç", &p).clicked() {
                                        app.schedule_form.open = false;
                                    }
                                });
                            });
                        });
                    }

                    if app.schedules.is_empty() && !app.schedule_form.open {
                        card_frame(&p).show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(28.0);
                                let (icon_r, _) =
                                    ui.allocate_exact_size(Vec2::splat(52.0), Sense::hover());
                                ui.painter().rect_filled(
                                    icon_r,
                                    CornerRadius::same(16),
                                    p.accent_soft,
                                );
                                ui.painter().text(
                                    icon_r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    icons::CLOCK,
                                    FontId::new(24.0, icon_family()),
                                    p.accent,
                                );
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new("Henüz zamanlama kuralı yok")
                                        .font(FontId::new(15.0, semibold_family()))
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    egui::RichText::new(
                                        "Gece indirmeleri veya bitişte uyku/kapatma için bir kural oluşturun.",
                                    )
                                    .size(12.5)
                                    .color(p.text_secondary),
                                );
                                ui.add_space(12.0);
                                if primary_button(
                                    ui,
                                    Some(icons::PLUS),
                                    "İlk Zamanlamayı Oluştur",
                                    &p,
                                )
                                .clicked()
                                {
                                    app.schedule_form.open = true;
                                }
                                ui.add_space(24.0);
                            });
                        });
                    } else {
                        let list = app.schedules.clone();
                        for sc in list {
                            let qname = app
                                .queues
                                .iter()
                                .find(|q| q.id == sc.queue_id)
                                .map(|q| q.name.clone())
                                .unwrap_or_else(|| sc.queue_id.clone());
                            let kind_lbl = if sc.kind.eq_ignore_ascii_case("one_time") {
                                "Tek seferlik"
                            } else {
                                "Haftalık"
                            };
                            let start = sc.start_hm.as_deref().unwrap_or("--:--");
                            let stop = sc.stop_hm.as_deref().unwrap_or("—");
                            let power_lbl = sc
                                .power_action
                                .as_deref()
                                .map(format_power_action)
                                .unwrap_or("");

                            card_frame(&p).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (ic_r, _) =
                                        ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                                    ui.painter().rect_filled(
                                        ic_r,
                                        CornerRadius::same(10),
                                        if sc.enabled {
                                            p.accent_soft
                                        } else {
                                            p.surface_subtle
                                        },
                                    );
                                    ui.painter().text(
                                        ic_r.center(),
                                        egui::Align2::CENTER_CENTER,
                                        icons::CLOCK,
                                        FontId::new(17.0, icon_family()),
                                        if sc.enabled { p.accent } else { p.text_muted },
                                    );

                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        ui.label(
                                            egui::RichText::new(&qname)
                                                .font(FontId::new(13.5, semibold_family()))
                                                .color(if sc.enabled {
                                                    p.text_primary
                                                } else {
                                                    p.text_secondary
                                                }),
                                        );
                                        let meta = if power_lbl.is_empty() {
                                            format!("{kind_lbl} · {start} → {stop}")
                                        } else {
                                            format!("{kind_lbl} · {start} → {stop} · {power_lbl}")
                                        };
                                        ui.label(
                                            egui::RichText::new(meta)
                                                .size(12.0)
                                                .color(p.text_secondary),
                                        );
                                    });

                                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                        if icon_button(
                                            ui,
                                            icons::TRASH,
                                            "Zamanlamayı sil",
                                            true,
                                            30.0,
                                            &p,
                                        )
                                        .clicked()
                                        {
                                            app.delete_schedule(&sc.id);
                                        }
                                        let mut enabled = sc.enabled;
                                        if toggle_switch(ui, &mut enabled, &p).changed() {
                                            app.toggle_schedule(&sc.id);
                                        }
                                    });
                                });
                            });
                        }
                    }
                });
        });
}
