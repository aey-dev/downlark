use egui::{Align, CornerRadius, FontId, Frame, Margin, ScrollArea, Sense, Ui, Vec2};
use egui_phosphor::regular as icons;

use super::format::format_power_action_lang;
use super::theme::{bold_family, icon_family, semibold_family};
use super::widgets::{card_frame, icon_button, primary_button, secondary_button, toggle_switch_labelled};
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
                        egui::RichText::new(crate::i18n::t(app.lang, "Zamanlayıcı", "Scheduler"))
                            .font(FontId::new(22.0, bold_family()))
                            .color(p.text_primary),
                    );
                    ui.label(
                        egui::RichText::new(crate::i18n::t(
                            app.lang,
                            "Kuyrukları belirlediğiniz saatlerde otomatik başlatıp durdurun.",
                            "Automatically start and stop queues on your schedule.",
                        ))
                        .size(12.5)
                        .color(p.text_secondary),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let lbl = if app.schedule_form.open {
                        crate::i18n::t(app.lang, "Formu gizle", "Hide form")
                    } else {
                        crate::i18n::t(app.lang, "Yeni Zamanlama", "New Schedule")
                    };
                    let icon = if app.schedule_form.open {
                        icons::X
                    } else {
                        icons::PLUS
                    };
                    if app.schedule_form.open {
                        if secondary_button(ui, Some(icon), lbl, &p).clicked() {
                            app.schedule_form.open = false;
                            app.schedule_form.editing_id = None;
                        }
                    } else if primary_button(ui, Some(icon), lbl, &p).clicked() {
                        app.schedule_form.open = true;
                        app.schedule_form.editing_id = None;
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
                            let form_title = if app.schedule_form.editing_id.is_some() {
                                crate::i18n::t(app.lang, "Zamanlama Kuralını Düzenle", "Edit Schedule Rule")
                            } else {
                                crate::i18n::t(app.lang, "Yeni Zamanlama Kuralı", "New Schedule Rule")
                            };
                            ui.label(
                                egui::RichText::new(form_title)
                                    .font(FontId::new(14.5, semibold_family()))
                                    .color(p.text_primary),
                            );
                            ui.add_space(8.0);

                            let queue_names: Vec<String> = if app.queues.is_empty() {
                                vec![crate::i18n::t(app.lang, "Genel", "General").to_string()]
                            } else {
                                app.queues
                                    .iter()
                                    .map(|q| crate::i18n::queue_display_name(app.lang, &q.id, &q.name))
                                    .collect()
                            };
                            if app.schedule_form.queue_index >= queue_names.len() {
                                app.schedule_form.queue_index = 0;
                            }

                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new(crate::i18n::t(app.lang, "Kuyruk", "Queue"))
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
                                        egui::RichText::new(crate::i18n::t(app.lang, "Tür", "Type"))
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                    let kinds = [
                                        crate::i18n::t(app.lang, "Haftalık", "Weekly"),
                                        crate::i18n::t(app.lang, "Tek seferlik", "One-time"),
                                    ];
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
                                        egui::RichText::new(crate::i18n::t(app.lang, "Bitiş güç eylemi", "Power action"))
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                    let powers = [
                                        crate::i18n::t(app.lang, "Yok", "None"),
                                        crate::i18n::t(app.lang, "Uyku", "Sleep"),
                                        crate::i18n::t(app.lang, "Hazırda beklet", "Hibernate"),
                                        crate::i18n::t(app.lang, "Kilitle", "Lock"),
                                        crate::i18n::t(app.lang, "Kapat", "Shutdown"),
                                    ];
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

                            ui.add_space(8.0);
                            if app.schedule_form.kind_index == 0 {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(
                                        egui::RichText::new(crate::i18n::t(app.lang, "Günler:", "Days:"))
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                    for day in 0..7u8 {
                                        let bit = 1u8 << day;
                                        let active = (app.schedule_form.days_mask & bit) != 0;
                                        let lbl = crate::i18n::weekday_short(app.lang, day);
                                        let btn = egui::Button::new(
                                            egui::RichText::new(lbl)
                                                .size(11.5)
                                                .color(if active { egui::Color32::WHITE } else { p.text_secondary }),
                                        )
                                        .fill(if active { p.accent_solid } else { p.surface_subtle })
                                        .corner_radius(CornerRadius::same(7));
                                        if ui.add(btn).clicked() {
                                            app.schedule_form.days_mask ^= bit;
                                        }
                                    }
                                });
                            } else {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(crate::i18n::t(app.lang, "Tarih (YYYY-AA-GG)", "Date (YYYY-MM-DD)"))
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.schedule_form.one_time_date)
                                            .desired_width(130.0)
                                            .hint_text("2026-12-31"),
                                    );
                                });
                            }

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new(crate::i18n::t(app.lang, "Başlama (SS:DD)", "Start (HH:MM)"))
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
                                        egui::RichText::new(crate::i18n::t(app.lang, "Durdurma (SS:DD, opsiyonel)", "Stop (HH:MM, optional)"))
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
                                    let save_lbl = if app.schedule_form.editing_id.is_some() {
                                        crate::i18n::t(app.lang, "Kaydet", "Save")
                                    } else {
                                        crate::i18n::t(app.lang, "Kural ekle", "Add rule")
                                    };
                                    if primary_button(ui, Some(icons::CHECK), save_lbl, &p)
                                        .clicked()
                                    {
                                        app.submit_add_schedule();
                                    }
                                    if secondary_button(ui, None, crate::i18n::t(app.lang, "Vazgeç", "Cancel"), &p).clicked() {
                                        app.schedule_form.open = false;
                                        app.schedule_form.editing_id = None;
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
                                    egui::RichText::new(crate::i18n::t(
                                        app.lang,
                                        "Henüz zamanlama kuralı yok",
                                        "No schedule rules yet",
                                    ))
                                    .font(FontId::new(15.0, semibold_family()))
                                    .color(p.text_primary),
                                );
                                ui.label(
                                    egui::RichText::new(crate::i18n::t(
                                        app.lang,
                                        "Gece indirmeleri veya bitişte uyku/kapatma için bir kural oluşturun.",
                                        "Create a rule for night downloads or sleep/shutdown when finished.",
                                    ))
                                    .size(12.5)
                                    .color(p.text_secondary),
                                );
                                ui.add_space(12.0);
                                if primary_button(
                                    ui,
                                    Some(icons::PLUS),
                                    crate::i18n::t(
                                        app.lang,
                                        "İlk Zamanlamayı Oluştur",
                                        "Create First Schedule",
                                    ),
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
                                .map(|q| crate::i18n::queue_display_name(app.lang, &q.id, &q.name))
                                .unwrap_or_else(|| sc.queue_id.clone());
                            let kind_lbl = if sc.kind.eq_ignore_ascii_case("one_time") {
                                crate::i18n::t(app.lang, "Tek seferlik", "One-time")
                            } else {
                                crate::i18n::t(app.lang, "Haftalık", "Weekly")
                            };
                            let start = sc.start_hm.as_deref().unwrap_or("--:--");
                            let stop = sc.stop_hm.as_deref().unwrap_or("—");
                            let power_lbl = sc
                                .power_action
                                .as_deref()
                                .map(|act| format_power_action_lang(act, app.lang))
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
                                            crate::i18n::t(app.lang, "Zamanlamayı sil", "Delete schedule"),
                                            true,
                                            30.0,
                                            &p,
                                        )
                                        .clicked()
                                        {
                                            app.delete_schedule(&sc.id);
                                        }
                                        if icon_button(
                                            ui,
                                            icons::PENCIL_SIMPLE,
                                            crate::i18n::t(app.lang, "Düzenle", "Edit"),
                                            false,
                                            30.0,
                                            &p,
                                        )
                                        .clicked()
                                        {
                                            let q_idx = app.queues.iter().position(|q| q.id == sc.queue_id).unwrap_or(0);
                                            let pw_idx = match sc.power_action.as_deref() {
                                                Some("sleep") => 1,
                                                Some("hibernate") => 2,
                                                Some("lock") => 3,
                                                Some("shutdown") => 4,
                                                _ => 0,
                                            };
                                            let ot_date = sc
                                                .one_time_ts
                                                .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
                                                .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
                                                .unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
                                            app.schedule_form = super::ScheduleFormState {
                                                open: true,
                                                editing_id: Some(sc.id.clone()),
                                                queue_index: q_idx,
                                                kind_index: usize::from(sc.kind.eq_ignore_ascii_case("one_time")),
                                                days_mask: sc.days_mask as u8,
                                                one_time_date: ot_date,
                                                start_hm: sc.start_hm.clone().unwrap_or_else(|| "02:00".into()),
                                                stop_hm: sc.stop_hm.clone().unwrap_or_default(),
                                                power_index: pw_idx,
                                            };
                                        }
                                        let mut enabled = sc.enabled;
                                        let name = format!(
                                            "{}: {qname} {start}",
                                            crate::i18n::t(app.lang, "Zamanlama etkin", "Schedule enabled"),
                                        );
                                        if toggle_switch_labelled(ui, &mut enabled, &name, &p).changed() {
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
