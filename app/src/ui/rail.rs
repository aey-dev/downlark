//! The icon rail: one button per page, shown on every page.

use egui::{
    Align, Align2, CornerRadius, CursorIcon, FontId, Frame, Margin, Rect, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2,
};
use egui_phosphor::regular as icons;

use super::motion;
use super::theme::{icon_family, medium_family, radius, space, text_size, ThemeMode, ThemePalette};
use super::widgets::{focus_ring, icon_button};
use super::{MdmApp, NavSection};

pub const WIDTH: f32 = 56.0;
const ITEM: f32 = 40.0;

pub fn show_rail(ui: &mut Ui, app: &mut MdmApp) {
    let p = app.palette;
    let frame = Frame::new()
        .fill(p.sidebar)
        .inner_margin(Margin::symmetric(8, 10));

    egui::Panel::left("mdm_rail")
        .exact_size(WIDTH)
        .resizable(false)
        .show_separator_line(false)
        .frame(frame)
        .show(ui, |ui| {
            let full = ui.max_rect().expand2(Vec2::new(8.0, 10.0));
            ui.painter().line_segment(
                [full.right_top(), full.right_bottom()],
                Stroke::new(1.0, p.border),
            );
            ui.spacing_mut().item_spacing.y = space::XS;

            logo(ui, app);
            ui.add_space(space::MD);

            let lang = app.lang;
            let t = |tr, en| crate::i18n::t(lang, tr, en);
            let active_downloads = app
                .snapshot
                .iter()
                .filter(|d| d.status == "downloading")
                .count();
            let active_schedules = app.schedules.iter().filter(|s| s.enabled).count();
            let update_tag = app
                .update
                .notify_tag(&app.manager.settings.lock().update_skipped_tag)
                .map(str::to_owned);

            let downloads_name = match active_downloads {
                0 => t("İndirmeler", "Downloads").to_string(),
                n if lang.is_en() => format!("Downloads, {n} active"),
                n => format!("İndirmeler, {n} aktif"),
            };
            let scheduler_name = match active_schedules {
                0 => t("Zamanlayıcı", "Scheduler").to_string(),
                n if lang.is_en() => format!("Scheduler, {n} enabled"),
                n => format!("Zamanlayıcı, {n} etkin"),
            };
            let updates_name = match &update_tag {
                None => t("Güncellemeler", "Updates").to_string(),
                Some(tag) if lang.is_en() => format!("Updates, new version available: {tag}"),
                Some(tag) => format!("Güncellemeler, yeni sürüm mevcut: {tag}"),
            };

            let items = [
                (
                    icons::DOWNLOAD_SIMPLE,
                    downloads_name,
                    NavSection::Downloads,
                    app.nav.is_download_list(),
                    active_downloads,
                    false,
                ),
                (
                    icons::CLOCK,
                    scheduler_name,
                    NavSection::Scheduler,
                    app.nav == NavSection::Scheduler,
                    active_schedules,
                    false,
                ),
                (
                    icons::PUZZLE_PIECE,
                    t("Eklenti", "Extension").to_string(),
                    NavSection::Extension,
                    app.nav == NavSection::Extension,
                    0,
                    false,
                ),
                (
                    icons::ARROWS_CLOCKWISE,
                    updates_name,
                    NavSection::Updates,
                    app.nav == NavSection::Updates,
                    0,
                    update_tag.is_some(),
                ),
                (
                    icons::GEAR,
                    t("Ayarlar", "Settings").to_string(),
                    NavSection::Settings,
                    app.nav == NavSection::Settings,
                    0,
                    false,
                ),
            ];

            // Painted under the items; filled in once the selected one is laid out.
            let marker = ui.painter().add(Shape::Noop);
            let mut selected_rect = None;
            let mut target = None;
            for (icon, name, nav, selected, badge, dot) in items {
                let rect = rail_item(ui, icon, &name, selected, badge, dot, &p);
                if selected {
                    selected_rect = Some(rect.0);
                }
                if rect.1 {
                    target = Some(nav);
                }
            }
            if let Some(rect) = selected_rect {
                let y = motion::animate_f32(
                    ui.ctx(),
                    egui::Id::unique("mdm_rail_marker"),
                    rect.center().y,
                );
                let pill = Rect::from_center_size(egui::pos2(rect.center().x, y), rect.size());
                let bar =
                    Rect::from_center_size(egui::pos2(full.left() + 1.5, y), Vec2::new(3.0, 20.0));
                let (bg, stroke) = if p.dark {
                    (p.surface_subtle, Stroke::NONE)
                } else {
                    (p.surface, Stroke::new(1.0, p.border))
                };
                ui.painter().set(
                    marker,
                    Shape::Vec(vec![
                        Shape::Rect(egui::epaint::RectShape::new(
                            pill,
                            CornerRadius::same(radius::MD),
                            bg,
                            stroke,
                            StrokeKind::Inside,
                        )),
                        Shape::rect_filled(bar, CornerRadius::same(2), p.accent),
                    ]),
                );
            }
            if let Some(nav) = target {
                app.navigate_to(nav);
            }

            ui.with_layout(egui::Layout::bottom_up(Align::Center), |ui| {
                let (icon, tip) = match app.theme_mode {
                    ThemeMode::System => (
                        icons::MONITOR,
                        t(
                            "Tema: Sistem (değiştirmek için tıkla)",
                            "Theme: System (click to switch)",
                        ),
                    ),
                    ThemeMode::Light => (
                        icons::SUN,
                        t(
                            "Tema: Açık (değiştirmek için tıkla)",
                            "Theme: Light (click to switch)",
                        ),
                    ),
                    ThemeMode::Dark => (
                        icons::MOON,
                        t(
                            "Tema: Koyu (değiştirmek için tıkla)",
                            "Theme: Dark (click to switch)",
                        ),
                    ),
                };
                if icon_button(ui, icon, tip, false, ITEM, &p).clicked() {
                    app.cycle_theme_mode();
                }
            });
        });
}

/// The brand mark, which also drags the window.
fn logo(ui: &mut Ui, app: &MdmApp) {
    let p = app.palette;
    let (rect, drag) = ui.allocate_exact_size(Vec2::new(ITEM, 32.0), Sense::click_and_drag());
    let mark = Rect::from_center_size(rect.center(), Vec2::splat(28.0));
    if let Some(tex) = &app.logo_texture {
        egui::Image::new((tex.id(), mark.size()))
            .corner_radius(CornerRadius::same(7))
            .paint_at(ui, mark);
    } else {
        ui.painter()
            .rect_filled(mark, CornerRadius::same(7), p.accent_solid);
        ui.painter().text(
            mark.center(),
            Align2::CENTER_CENTER,
            icons::DOWNLOAD_SIMPLE,
            FontId::new(14.0, icon_family()),
            p.on_accent,
        );
    }
    if drag.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

/// One rail button; returns its rectangle and whether it was activated.
fn rail_item(
    ui: &mut Ui,
    icon: &str,
    name: &str,
    selected: bool,
    badge: usize,
    dot: bool,
    p: &ThemePalette,
) -> (Rect, bool) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(ITEM), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, name)
    });

    if resp.hovered() && !selected {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(radius::MD), p.surface_hover);
    }
    let color = if selected {
        p.text_primary
    } else {
        p.text_secondary
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon,
        FontId::new(18.0, icon_family()),
        color,
    );
    if badge > 0 {
        let galley = ui.painter().layout_no_wrap(
            badge.to_string(),
            FontId::new(text_size::CAPTION - 1.5, medium_family()),
            p.on_accent,
        );
        let size = Vec2::new((galley.size().x + 7.0).max(14.0), 14.0);
        let chip = Rect::from_min_size(egui::pos2(rect.right() - size.x + 2.0, rect.top()), size);
        ui.painter()
            .rect_filled(chip, CornerRadius::same(7), p.accent_solid);
        ui.painter()
            .galley(chip.center() - galley.size() * 0.5, galley, p.on_accent);
    }
    if dot {
        let center = rect.right_top() + Vec2::new(-9.0, 9.0);
        ui.painter().circle_filled(center, 4.0, p.accent);
    }
    focus_ring(ui, &resp, rect, radius::MD, p);

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let clicked = resp.clicked();
    resp.on_hover_text(name);
    (rect, clicked)
}
