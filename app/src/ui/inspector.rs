use egui::{Align, FontId, Frame, Margin, ScrollArea, Stroke, Ui, Vec2};
use egui_phosphor::regular as icons;

use crate::engine::DownloadView;

use super::format::{
    format_bytes, format_eta, format_speed, format_status_short, percent_text, progress_ratio,
};
use super::theme::{bold_family, icon_rich, semibold_family};
use super::widgets::{
    card_frame, danger_button, file_type_badge, icon_button, progress_bar, secondary_button,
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
                    status_pill(ui, &item.status, format_status_short(&item.status), &p);
                });
                ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| {
                    if icon_button(ui, icons::X, "Paneli kapat (Esc)", false, 26.0, &p).clicked() {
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
                        if secondary_button(ui, Some(icons::PAUSE), "Duraklat", &p).clicked() {
                            app.perform_row_action(&item.id, RowAction::Pause);
                        }
                    }
                    "paused" | "error" => {
                        if super::widgets::primary_button(ui, Some(icons::PLAY), "Sürdür", &p)
                            .clicked()
                        {
                            app.perform_row_action(&item.id, RowAction::Resume);
                        }
                    }
                    "completed" => {
                        if super::widgets::primary_button(
                            ui,
                            Some(icons::ARROW_SQUARE_OUT),
                            "Dosyayı aç",
                            &p,
                        )
                        .clicked()
                        {
                            app.perform_row_action(&item.id, RowAction::Open);
                        }
                    }
                    _ => {}
                }
                if icon_button(ui, icons::FOLDER_OPEN, "Klasörde göster", false, 32.0, &p).clicked()
                {
                    app.perform_row_action(&item.id, RowAction::Reveal);
                }
                if icon_button(ui, icons::COPY, "URL kopyala", false, 32.0, &p).clicked() {
                    app.perform_row_action(&item.id, RowAction::CopyUrl);
                }
                if icon_button(
                    ui,
                    icons::ARROWS_CLOCKWISE,
                    "Linki yenile…",
                    false,
                    32.0,
                    &p,
                )
                .clicked()
                {
                    app.perform_row_action(&item.id, RowAction::Refresh);
                }
                if icon_button(ui, icons::TRASH, "Listeden sil", true, 32.0, &p).clicked() {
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
                                egui::RichText::new(percent_text(item))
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
                        progress_bar(ui, ui.available_width(), 4.5, ratio, status_color, &p);

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            stat_mini(ui, "Hız", &format_speed(item.speed_bps), &p);
                            ui.add_space(14.0);
                            stat_mini(ui, "Kalan süre", &format_eta(item.eta_secs), &p);
                            ui.add_space(14.0);
                            stat_mini(ui, "Bağlantı", &item.connections.to_string(), &p);
                        });

                        // Speed sparkline when downloading or we have samples
                        if let Some(samples) = app.per_item_speed_samples.get(&item.id) {
                            if samples.iter().any(|&v| v > 0) || item.status == "downloading" {
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new("CANLI HIZ")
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
                                    ui.label(
                                        egui::RichText::new(format!("PARÇALAR ({})", segments.len()))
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

                    // Error guidance card
                    if item.status == "error" {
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
                                    .unwrap_or("İndirme hatası");
                                ui.label(
                                    egui::RichText::new(title)
                                        .font(FontId::new(12.5, semibold_family()))
                                        .color(p.danger),
                                );
                            });
                            if let Some(sol) =
                                item.error_solution.as_deref().filter(|s| !s.is_empty())
                            {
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
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if danger_button(
                                    ui,
                                    Some(icons::ARROW_CLOCKWISE),
                                    "Yeniden dene",
                                    &p,
                                )
                                .clicked()
                                {
                                    app.perform_row_action(&item.id, RowAction::Retry);
                                }
                                if secondary_button(
                                    ui,
                                    Some(icons::ARROWS_CLOCKWISE),
                                    "Link yenile",
                                    &p,
                                )
                                .clicked()
                                {
                                    app.perform_row_action(&item.id, RowAction::Refresh);
                                }
                            });
                        });
                    }

                    // Metadata & details card
                    card_frame(&p).show(ui, |ui| {
                        ui.label(
                            egui::RichText::new("AYRINTILAR")
                                .font(FontId::new(10.0, semibold_family()))
                                .color(p.text_muted),
                        );
                        ui.add_space(6.0);

                        detail_row(ui, "Kayıt yolu", &item.dest_path, &p);
                        if secondary_button(ui, Some(icons::FOLDER_OPEN), "Klasörde aç", &p)
                            .clicked()
                        {
                            app.perform_row_action(&item.id, RowAction::Reveal);
                        }

                        ui.add_space(8.0);
                        detail_row(ui, "Kaynak bağlantı", &item.url, &p);
                        if secondary_button(ui, Some(icons::COPY), "Bağlantıyı kopyala", &p)
                            .clicked()
                        {
                            app.perform_row_action(&item.id, RowAction::CopyUrl);
                        }

                        ui.add_space(8.0);
                        let chk_text = item
                            .expected_checksum
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Tanımlanmadı");
                        detail_row(ui, "Checksum", chk_text, &p);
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
                                    "Checksum doğrula",
                                    &p,
                                )
                                .clicked()
                                {
                                    app.perform_row_action(&item.id, RowAction::Checksum);
                                }
                            },
                        );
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
