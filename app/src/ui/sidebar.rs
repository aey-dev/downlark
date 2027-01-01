//! The side panel of the download list: all downloads, queues, categories, speed.

use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Margin, Rect, ScrollArea,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};
use egui_phosphor::regular as icons;

use super::format::format_speed;
use super::theme::{
    bold_family, icon_family, icon_text_job, medium_family, radius, semibold_family, ThemePalette,
};
use super::widgets::{focus_ring, icon_button, speed_sparkline};
use super::{MdmApp, NavSection};

pub const WIDTH: f32 = 200.0;
/// Below this window width the panel hides itself.
pub const AUTO_HIDE_WIDTH: f32 = 860.0;

pub fn show_sidebar(ui: &mut Ui, app: &mut MdmApp, visible: bool) {
    let p = app.palette;
    let sidebar_frame = Frame::new()
        .fill(p.sidebar)
        .inner_margin(Margin {
            left: 10,
            right: 10,
            top: 12,
            bottom: 14,
        });

    let mut expanded = visible;
    egui::Panel::left("mdm_sidebar")
        .exact_size(WIDTH)
        .resizable(false)
        .show_separator_line(false)
        .frame(sidebar_frame)
        .show_collapsible(ui, &mut expanded, |ui| {
            // Subtle right hairline separator
            let panel_rect = ui.max_rect().expand2(Vec2::new(10.0, 12.0));
            ui.painter().line_segment(
                [
                    egui::pos2(panel_rect.right(), panel_rect.top()),
                    egui::pos2(panel_rect.right(), panel_rect.bottom()),
                ],
                Stroke::new(1.0, p.border),
            );

            // Brand name (also serves as drag handle)
            let (brand_rect, drag) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 32.0),
                Sense::click_and_drag(),
            );
            ui.painter().text(
                egui::pos2(brand_rect.left() + 6.0, brand_rect.center().y),
                Align2::LEFT_CENTER,
                "Downlark",
                FontId::new(14.0, bold_family()),
                p.text_primary,
            );
            if drag.drag_started_by(egui::PointerButton::Primary) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }

            ui.add_space(8.0);

            let total = app
                .snapshot
                .iter()
                .filter(|d| d.status != "cancelled")
                .count();
            if nav_item(
                ui,
                icons::DOWNLOAD_SIMPLE,
                crate::i18n::t(app.lang, "Tüm İndirmeler", "All downloads"),
                total,
                matches!(app.nav, NavSection::Downloads),
                &p,
            ) {
                app.navigate_to(NavSection::Downloads);
            }

            ui.add_space(12.0);

            // Middle scrollable queues + categories
            let footer_reserve = 92.0;
            let mid_h = (ui.available_height() - footer_reserve).max(40.0);
            ScrollArea::vertical()
                .id_salt("mdm_sidebar_scroll")
                .max_height(mid_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if section_header(
                        ui,
                        crate::i18n::t(app.lang, "KUYRUKLAR", "QUEUES"),
                        &mut app.queues_expanded,
                        crate::i18n::t(app.lang, "Kuyruk ekle / yönet", "Add / manage queues"),
                        &p,
                    ) {
                        app.queue_modal.open = true;
                        app.reload_management_lists();
                    }
                    if app.queues_expanded {
                        let queues = app.queues.clone();
                        for q in queues {
                            let count = app
                                .snapshot
                                .iter()
                                .filter(|d| {
                                    d.status != "cancelled"
                                        && d.queue_id.as_deref() == Some(q.id.as_str())
                                })
                                .count();
                            let active = matches!(&app.nav, NavSection::Queue(id) if id == &q.id);
                            let q_label =
                                crate::i18n::queue_display_name(app.lang, &q.id, &q.name);
                            if nav_item(ui, icons::QUEUE, &q_label, count, active, &p) {
                                app.navigate_to(NavSection::Queue(q.id));
                            }
                        }
                    }

                    ui.add_space(12.0);

                    if section_header(
                        ui,
                        crate::i18n::t(app.lang, "KATEGORİLER", "CATEGORIES"),
                        &mut app.categories_expanded,
                        crate::i18n::t(app.lang, "Kategori ekle / yönet", "Add / manage categories"),
                        &p,
                    ) {
                        app.category_modal.open = true;
                        app.reload_management_lists();
                    }
                    if app.categories_expanded {
                        let cats = app.categories.clone();
                        if cats.is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new(crate::i18n::t(app.lang, "Henüz kategori yok", "No categories yet"))
                                        .size(11.5)
                                        .color(p.text_muted),
                                );
                            });
                        }
                        for c in cats {
                            let count = app
                                .snapshot
                                .iter()
                                .filter(|d| {
                                    d.status != "cancelled"
                                        && d.category_id.as_deref() == Some(c.id.as_str())
                                })
                                .count();
                            let active =
                                matches!(&app.nav, NavSection::Category(id) if id == &c.id);
                            let display_name =
                                crate::i18n::category_display_name(app.lang, &c.id, &c.name);
                            if nav_item(ui, icons::TAG, &display_name, count, active, &p) {
                                app.navigate_to(NavSection::Category(c.id));
                            }
                        }
                    }
                });

            // Pinned full-width footer at bottom
            ui.with_layout(egui::Layout::bottom_up(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;

                // Full-width live speed summary card
                let (dl, queued, total_speed) = app.manager.active_summary();
                let active_total = dl + queued;
                let full_w = ui.available_width();
                let card_bg = if p.dark {
                    Color32::from_rgba_unmultiplied(
                        0x17,
                        0x19,
                        0x1C,
                        if p.mica_active { 215 } else { 255 },
                    )
                } else {
                    Color32::from_rgba_unmultiplied(
                        0xFF,
                        0xFF,
                        0xFF,
                        if p.mica_active { 225 } else { 255 },
                    )
                };
                Frame::new()
                    .fill(card_bg)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::symmetric(12, 9))
                    .show(ui, |ui| {
                        ui.set_min_width((full_w - 26.0).max(40.0));
                        ui.horizontal(|ui| {
                            let dot_color = if active_total > 0 { p.accent } else { p.text_muted };
                            let (dot_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                            ui.painter().circle_filled(dot_rect.center(), 3.0, dot_color);
                            if active_total > 0 {
                                ui.label(
                                    egui::RichText::new(format_speed(total_speed))
                                        .font(FontId::new(12.5, semibold_family()))
                                        .color(p.text_primary),
                                );
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    let active_txt = if app.lang.is_en() {
                                        format!("{active_total} active")
                                    } else {
                                        format!("{active_total} aktif")
                                    };
                                    ui.label(
                                        egui::RichText::new(active_txt)
                                            .size(11.0)
                                            .color(p.text_muted),
                                    );
                                });
                            } else {
                                ui.label(
                                    egui::RichText::new(crate::i18n::t(app.lang, "Boşta", "Idle"))
                                        .font(FontId::new(12.0, medium_family()))
                                        .color(p.text_secondary),
                                );
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        egui::RichText::new("0 KB/s")
                                            .size(11.0)
                                            .color(p.text_muted),
                                    );
                                });
                            }
                        });
                        if active_total > 0 || app.global_speed_samples.iter().any(|&v| v > 0) {
                            ui.add_space(6.0);
                            speed_sparkline(
                                ui,
                                &app.global_speed_samples,
                                ui.available_width(),
                                28.0,
                                p.accent,
                                &p,
                            );
                        }
                    });
            });
        });
}

fn section_header(
    ui: &mut Ui,
    title: &str,
    expanded: &mut bool,
    add_tooltip: &str,
    p: &ThemePalette,
) -> bool {
    let mut add_clicked = false;
    ui.horizontal(|ui| {
        let chevron = if *expanded {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        let size = Vec2::new((ui.available_width() - 26.0).max(60.0), 22.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), *expanded, title)
        });
        focus_ring(ui, &resp, rect, radius::SM, p);
        let fg = if resp.hovered() {
            p.text_secondary
        } else {
            p.text_muted
        };
        let galley = ui.painter().layout_job(icon_text_job(
            chevron,
            title,
            11.0,
            10.5,
            semibold_family(),
            fg,
            fg,
        ));
        ui.painter().galley(
            egui::pos2(rect.left() + 4.0, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            *expanded = !*expanded;
        }
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if icon_button(ui, icons::PLUS, add_tooltip, false, 22.0, p).clicked() {
                add_clicked = true;
            }
        });
    });
    add_clicked
}

fn nav_item(
    ui: &mut Ui,
    icon: &str,
    label: &str,
    count: usize,
    active: bool,
    p: &ThemePalette,
) -> bool {
    let size = Vec2::new(ui.available_width().max(40.0), 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), active, label)
    });

    if ui.is_rect_visible(rect) {
        // Clean neutral active pill — zero muddy accent wash or colored border
        let bg = if active {
            if p.dark {
                p.surface_subtle
            } else {
                p.surface
            }
        } else if resp.hovered() {
            Color32::from_rgba_unmultiplied(
                p.text_primary.r(),
                p.text_primary.g(),
                p.text_primary.b(),
                if p.dark { 12 } else { 9 },
            )
        } else {
            Color32::TRANSPARENT
        };
        let stroke = if active && !p.dark {
            Stroke::new(1.0, p.border)
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, CornerRadius::same(7), bg, stroke, StrokeKind::Inside);

        let icon_color = if active {
            p.text_primary
        } else {
            p.text_secondary
        };
        let text_color = if active {
            p.text_primary
        } else {
            p.text_secondary
        };

        ui.painter().text(
            egui::pos2(rect.left() + 18.0, rect.center().y),
            Align2::CENTER_CENTER,
            icon,
            FontId::new(15.0, icon_family()),
            icon_color,
        );

        let right_reserve = 34.0;
        let text_rect = Rect::from_min_max(
            egui::pos2(rect.left() + 34.0, rect.top()),
            egui::pos2(
                (rect.right() - right_reserve).max(rect.left() + 40.0),
                rect.bottom(),
            ),
        );
        let font = FontId::new(13.0, if active { semibold_family() } else { medium_family() });
        let galley = ui.painter().layout_no_wrap(label.to_string(), font, text_color);
        let painter_clipped = ui.painter().with_clip_rect(text_rect);
        painter_clipped.galley(
            egui::pos2(text_rect.left(), rect.center().y - galley.size().y * 0.5),
            galley,
            text_color,
        );

        {
            let count_str = count.to_string();
            let bf = FontId::new(11.0, medium_family());
            if count > 0 {
                let bfg = if active { p.text_primary } else { p.text_secondary };
                let bgalley = ui.painter().layout_no_wrap(count_str, bf, bfg);
                let bw = (bgalley.size().x + 12.0).max(20.0);
                let brect = Rect::from_min_size(
                    egui::pos2(rect.right() - bw - 8.0, rect.center().y - 9.0),
                    Vec2::new(bw, 18.0),
                );
                let bbg = if active {
                    if p.dark { p.border_strong } else { p.surface_subtle }
                } else {
                    p.surface_subtle
                };
                ui.painter().rect_filled(brect, CornerRadius::same(9), bbg);
                ui.painter().galley(
                    egui::pos2(
                        brect.center().x - bgalley.size().x * 0.5,
                        brect.center().y - bgalley.size().y * 0.5,
                    ),
                    bgalley,
                    bfg,
                );
            } else {
                let bfg = Color32::from_rgba_unmultiplied(
                    p.text_muted.r(),
                    p.text_muted.g(),
                    p.text_muted.b(),
                    155,
                );
                let bgalley = ui.painter().layout_no_wrap(count_str, bf, bfg);
                ui.painter().galley(
                    egui::pos2(
                        rect.right() - bgalley.size().x - 13.0,
                        rect.center().y - bgalley.size().y * 0.5,
                    ),
                    bgalley,
                    bfg,
                );
            }
        }
        focus_ring(ui, &resp, rect, radius::MD, p);
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.clicked()
}
