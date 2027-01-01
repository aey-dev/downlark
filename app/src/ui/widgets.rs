use std::collections::VecDeque;
use std::time::{Duration, Instant};

use egui::epaint::{PathShape, Shadow};
use egui::{
    Align, Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Margin, Order,
    Pos2, Rect, ResizeDirection, Response, Sense, Stroke, StrokeKind, Ui, Vec2, ViewportCommand,
};
use egui_phosphor::regular as icons;

use crate::engine::persist::SegmentRecord;

use super::format::{classify_filename, FileKind};
use super::motion;
use super::theme::{
    blend_color, bold_family, icon_family, icon_text_job, medium_family, radius, semibold_family,
    space, text_size, ThemePalette,
};
use super::theme::motion as timing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone)]
pub struct ToastItem {
    pub id: u64,
    pub text: String,
    pub kind: ToastKind,
    pub created_at: Instant,
    /// Set while the pointer rests on the toast; its time stands still.
    hovered_since: Option<Instant>,
    /// Dismissed by the user and fading out.
    closing: bool,
}

const TOAST_LIFE: Duration = Duration::from_secs(4);
const TOAST_FADE: Duration = Duration::from_millis((timing::BASE * 1000.0) as u64);

impl ToastItem {
    pub fn new(id: u64, kind: ToastKind, text: String) -> Self {
        Self {
            id,
            text,
            kind,
            created_at: Instant::now(),
            hovered_since: None,
            closing: false,
        }
    }

    fn life(&self) -> Duration {
        match self.kind {
            ToastKind::Error => TOAST_LIFE * 2,
            _ => TOAST_LIFE,
        }
    }

    pub fn renew(&mut self) {
        self.created_at = Instant::now();
        self.closing = false;
        self.hovered_since = self.hovered_since.map(|_| self.created_at);
    }

    pub fn set_hovered(&mut self, hovered: bool, now: Instant) {
        if self.closing {
            return;
        }
        match (hovered, self.hovered_since) {
            (true, None) => self.hovered_since = Some(now),
            (false, Some(since)) => {
                self.created_at += now.saturating_duration_since(since);
                self.hovered_since = None;
            }
            _ => {}
        }
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        self.hovered_since.is_none() && now.saturating_duration_since(self.created_at) >= self.life()
    }
}

pub fn card_frame(p: &ThemePalette) -> Frame {
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::same(16))
}

/// Accent outline around a painted control that has keyboard focus.
pub(super) fn focus_ring(ui: &Ui, response: &Response, rect: Rect, corner: u8, p: &ThemePalette) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            CornerRadius::same(corner.saturating_add(1)),
            Stroke::new(2.0, p.accent),
            StrokeKind::Outside,
        );
    }
}

pub(super) fn button_info(ui: &Ui, response: &Response, label: &str) {
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
    });
}

/// An on/off switch with an accessible name.
pub fn toggle_switch_labelled(ui: &mut Ui, on: &mut bool, label: &str, p: &ThemePalette) -> Response {
    let desired_size = Vec2::new(36.0, 20.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *on, label)
    });

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let radius = rect.height() * 0.5;
        let off_bg = if p.dark {
            Color32::from_rgb(0x2D, 0x31, 0x3A)
        } else {
            Color32::from_rgb(0xD0, 0xD6, 0xE0)
        };
        let bg = blend_color(off_bg, p.accent_solid, how_on);
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(radius as u8), bg);

        let circle_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let center = Pos2::new(circle_x, rect.center().y);
        painter.circle_filled(center, radius - 2.5, Color32::WHITE);
        focus_ring(ui, &response, rect, radius as u8, p);
    }

    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

pub fn primary_button(ui: &mut Ui, icon: Option<&str>, label: &str, p: &ThemePalette) -> Response {
    let fg = p.on_accent;
    let galley = match icon {
        Some(ic) => ui
            .painter()
            .layout_job(icon_text_job(ic, label, 14.0, 12.5, semibold_family(), fg, fg)),
        None => ui
            .painter()
            .layout_no_wrap(label.to_string(), FontId::new(12.5, semibold_family()), fg),
    };
    let size = Vec2::new(galley.size().x + 24.0, 32.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    button_info(ui, &response, label);

    if ui.is_rect_visible(rect) {
        let enabled = ui.is_enabled();
        let bg = if !enabled {
            blend_color(p.surface_subtle, p.accent_solid, 0.35)
        } else if response.is_pointer_button_down_on() {
            blend_color(p.accent_hover, Color32::BLACK, 0.08)
        } else if response.hovered() {
            p.accent_hover
        } else {
            p.accent_solid
        };
        ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
        let text_pos = Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, fg);
        focus_ring(ui, &response, rect, radius::MD, p);
    }

    if response.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

pub fn secondary_button(ui: &mut Ui, icon: Option<&str>, label: &str, p: &ThemePalette) -> Response {
    let color = if ui.is_enabled() {
        p.text_primary
    } else {
        p.text_muted
    };
    let galley = match icon {
        Some(ic) => ui.painter().layout_job(icon_text_job(
            ic,
            label,
            14.0,
            12.5,
            medium_family(),
            color,
            color,
        )),
        None => ui
            .painter()
            .layout_no_wrap(label.to_string(), FontId::new(12.5, medium_family()), color),
    };
    let size = Vec2::new(galley.size().x + 22.0, 32.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    button_info(ui, &response, label);

    if ui.is_rect_visible(rect) {
        let bg = if response.is_pointer_button_down_on() {
            p.surface_subtle
        } else if response.hovered() {
            p.surface_hover
        } else {
            p.surface
        };
        let stroke = if response.hovered() {
            p.border_strong
        } else {
            p.border
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(8),
            bg,
            Stroke::new(1.0, stroke),
            StrokeKind::Inside,
        );
        let text_pos = Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, color);
        focus_ring(ui, &response, rect, radius::MD, p);
    }

    if response.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

pub fn danger_button(ui: &mut Ui, icon: Option<&str>, label: &str, p: &ThemePalette) -> Response {
    let fg = p.danger;
    let galley = match icon {
        Some(ic) => ui
            .painter()
            .layout_job(icon_text_job(ic, label, 14.0, 12.5, medium_family(), fg, fg)),
        None => ui
            .painter()
            .layout_no_wrap(label.to_string(), FontId::new(12.5, medium_family()), fg),
    };
    let size = Vec2::new(galley.size().x + 22.0, 32.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    button_info(ui, &response, label);

    if ui.is_rect_visible(rect) {
        let bg = if response.hovered() {
            blend_color(p.danger_bg, p.danger, 0.14)
        } else {
            p.danger_bg
        };
        let stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 65));
        ui.painter()
            .rect(rect, CornerRadius::same(8), bg, stroke, StrokeKind::Inside);
        let text_pos = Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, fg);
        focus_ring(ui, &response, rect, radius::MD, p);
    }

    if response.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

pub fn icon_button(
    ui: &mut Ui,
    icon: &str,
    tooltip: &str,
    danger: bool,
    size: f32,
    p: &ThemePalette,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    button_info(ui, &response, tooltip);

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() && ui.is_enabled();
        if hovered {
            let bg = if danger { p.danger_bg } else { p.surface_hover };
            ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
        }
        let color = if !ui.is_enabled() {
            p.text_muted
        } else if danger && hovered {
            p.danger
        } else if hovered {
            p.text_primary
        } else {
            p.text_secondary
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icon,
            FontId::new((size * 0.48).clamp(13.0, 16.0), icon_family()),
            color,
        );
        focus_ring(ui, &response, rect, 7, p);
    }

    if response.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if !tooltip.is_empty() {
        response.on_hover_text(tooltip)
    } else {
        response
    }
}

/// Neutral elevated filter chip — no colored borders or muddy accent washes.
pub fn filter_chip(
    ui: &mut Ui,
    label: &str,
    count: usize,
    active: bool,
    p: &ThemePalette,
) -> Response {
    let label_font = FontId::new(12.0, if active { semibold_family() } else { medium_family() });
    let count_font = FontId::new(11.0, medium_family());
    let fg = if active {
        p.text_primary
    } else {
        p.text_secondary
    };
    let count_fg = if count == 0 {
        Color32::from_rgba_unmultiplied(p.text_muted.r(), p.text_muted.g(), p.text_muted.b(), 145)
    } else if active {
        p.text_secondary
    } else {
        p.text_muted
    };

    let label_galley = ui.painter().layout_no_wrap(label.to_string(), label_font, fg);
    let count_galley = ui.painter().layout_no_wrap(count.to_string(), count_font, count_fg);

    let width = label_galley.size().x + count_galley.size().x + 26.0;
    let height = 28.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), active, label)
    });

    if ui.is_rect_visible(rect) {
        let bg = if active {
            if p.dark { p.surface_subtle } else { p.surface }
        } else if response.hovered() {
            p.surface_hover
        } else {
            Color32::TRANSPARENT
        };
        let stroke = if active {
            Stroke::new(1.0, p.border_strong)
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, CornerRadius::same(7), bg, stroke, StrokeKind::Inside);
        focus_ring(ui, &response, rect, 7, p);

        let lx = rect.left() + 10.0;
        let ly = rect.center().y - label_galley.size().y * 0.5;
        let cx = lx + label_galley.size().x + 6.0;
        let cy = rect.center().y - count_galley.size().y * 0.5;
        ui.painter().galley(Pos2::new(lx, ly), label_galley, fg);
        ui.painter().galley(Pos2::new(cx, cy), count_galley, count_fg);
    }

    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

pub fn status_pill(ui: &mut Ui, status: &str, text: &str, p: &ThemePalette) {
    let (fg, bg) = match status {
        "downloading" => (p.accent, p.accent_soft),
        "completed" => (p.success, p.success_bg),
        "paused" => (p.warning, p.warning_bg),
        "error" => (p.danger, p.danger_bg),
        "queued" => (p.info, p.info_bg),
        _ => (p.text_secondary, p.surface_subtle),
    };
    let font = FontId::new(11.5, medium_family());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let size = Vec2::new(galley.size().x + 22.0, 22.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());

    if ui.is_rect_visible(rect) {
        paint_status_pill(ui.painter(), rect, fg, bg, galley);
    }
}

pub fn paint_status_pill(
    painter: &egui::Painter,
    rect: Rect,
    fg: Color32,
    bg: Color32,
    galley: std::sync::Arc<egui::Galley>,
) {
    painter.rect_filled(rect, CornerRadius::same(11), bg);
    painter.circle_filled(Pos2::new(rect.left() + 9.0, rect.center().y), 2.8, fg);
    painter.galley(
        Pos2::new(rect.left() + 16.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
}

pub fn file_type_icon_and_color(filename: &str, p: &ThemePalette) -> (&'static str, Color32) {
    match classify_filename(filename) {
        FileKind::Video => (
            icons::FILE_VIDEO,
            if p.dark { Color32::from_rgb(0xA4, 0x97, 0xD6) } else { Color32::from_rgb(0x63, 0x52, 0xA8) },
        ),
        FileKind::Audio => (
            icons::FILE_AUDIO,
            if p.dark { Color32::from_rgb(0xCF, 0x8F, 0xAB) } else { Color32::from_rgb(0x9E, 0x45, 0x6D) },
        ),
        FileKind::Archive => (
            icons::FILE_ARCHIVE,
            if p.dark { Color32::from_rgb(0xC9, 0xA8, 0x6C) } else { Color32::from_rgb(0x8F, 0x6B, 0x29) },
        ),
        FileKind::Executable => (
            icons::LIGHTNING,
            if p.dark { Color32::from_rgb(0x7F, 0xA8, 0xE0) } else { Color32::from_rgb(0x32, 0x63, 0xAD) },
        ),
        FileKind::Document => (
            icons::FILE_TEXT,
            if p.dark { Color32::from_rgb(0x73, 0xB8, 0x9A) } else { Color32::from_rgb(0x28, 0x7A, 0x56) },
        ),
        FileKind::Image => (
            icons::FILE_IMAGE,
            if p.dark { Color32::from_rgb(0x7A, 0xB4, 0xCE) } else { Color32::from_rgb(0x2B, 0x6F, 0x8E) },
        ),
        FileKind::DiskImage => (
            icons::DISC,
            if p.dark { Color32::from_rgb(0xCE, 0x9B, 0x75) } else { Color32::from_rgb(0x99, 0x5A, 0x2D) },
        ),
        FileKind::Code => (
            icons::FILE_CODE,
            if p.dark { Color32::from_rgb(0x70, 0xB8, 0xB2) } else { Color32::from_rgb(0x25, 0x7A, 0x72) },
        ),
        FileKind::Other => (icons::FILE, p.text_secondary),
    }
}

/// Quiet neutral container with a subtly tinted file-type icon (zero muddy colored squares).
pub fn paint_file_type_badge(painter: &egui::Painter, rect: Rect, filename: &str, p: &ThemePalette) {
    let (icon, fg) = file_type_icon_and_color(filename, p);
    painter.rect(
        rect,
        CornerRadius::same(9),
        p.surface_subtle,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon,
        FontId::new(rect.height() * 0.48, icon_family()),
        fg,
    );
}

pub fn file_type_badge(ui: &mut Ui, filename: &str, size: f32, p: &ThemePalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_file_type_badge(ui.painter(), rect, filename, p);
    }
}

pub fn progress_bar(
    ui: &mut Ui,
    width: f32,
    height: f32,
    ratio: f32,
    fill_color: Color32,
    p: &ThemePalette,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width.max(1.0), height), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_progress_bar(ui.painter(), rect, ratio, fill_color, p);
    }
}

pub fn paint_progress_bar(
    painter: &egui::Painter,
    rect: Rect,
    ratio: f32,
    fill_color: Color32,
    p: &ThemePalette,
) {
    let r = ratio.clamp(0.0, 1.0);
    let cr = CornerRadius::same((rect.height() * 0.5).ceil() as u8);
    let track = if p.dark {
        Color32::from_rgb(0x25, 0x28, 0x30)
    } else {
        Color32::from_rgb(0xE4, 0xE7, 0xED)
    };
    painter.rect_filled(rect, cr, track);
    if r > 0.0 {
        let fill_w = (rect.width() * r).max(rect.height().min(rect.width()));
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
        painter.rect_filled(fill_rect, cr, fill_color);
    }
}

const SMOOTH_TAU_SECS: f64 = 0.30;

/// Next shown ratio and whether it is still moving. `previous` is `(shown, drawn_at)`.
fn smooth_step(previous: Option<(f32, f64)>, target: f32, width: f32, now: f64) -> (f32, bool) {
    let Some((shown, last)) = previous else {
        return (target, false);
    };
    let dt = (now - last).max(0.0);
    if dt > 1.0 {
        return (target, false);
    }
    // A settled bar was not redrawn; do not cover that idle time in one visible jump.
    let dt = dt.min(0.05);
    let next = shown + (target - shown) * (1.0 - (-dt / SMOOTH_TAU_SECS).exp()) as f32;
    if (target - next).abs() * width < 0.25 {
        (target, false)
    } else {
        (next, true)
    }
}

/// Eases a progress bar towards `target`; asks for repaints only while it moves.
pub fn smooth_ratio(ctx: &egui::Context, id: egui::Id, target: f32, width: f32) -> f32 {
    let now = ctx.input(|i| i.time);
    let previous = ctx.data(|d| d.get_temp::<(f32, f64)>(id));
    let previous = previous.filter(|_| !motion::is_reduced(ctx));
    let (shown, moving) = smooth_step(previous, target, width, now);
    ctx.data_mut(|d| d.insert_temp(id, (shown, now)));
    if moving {
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
    shown
}

/// Sliding chunk for a running download of unknown size.
pub fn paint_indeterminate_bar(ui: &Ui, rect: Rect, fill_color: Color32, p: &ThemePalette) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    paint_progress_bar(ui.painter(), rect, 0.0, fill_color, p);
    let chunk = rect.width() * 0.25;
    let reduced = motion::is_reduced(ui.ctx());
    // Reduced motion: a chunk resting in the middle.
    let phase = if reduced {
        0.5
    } else {
        (ui.input(|i| i.time) / 1.5).fract() as f32
    };
    let left = rect.left() - chunk + (rect.width() + chunk) * phase;
    let fill = Rect::from_min_max(
        Pos2::new(left.max(rect.left()), rect.top()),
        Pos2::new((left + chunk).min(rect.right()), rect.bottom()),
    );
    let cr = CornerRadius::same((rect.height() * 0.5).ceil() as u8);
    ui.painter().rect_filled(fill, cr, fill_color);
    if !reduced {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
    }
}

pub fn speed_sparkline(
    ui: &mut Ui,
    samples: &VecDeque<u64>,
    width: f32,
    height: f32,
    color: Color32,
    p: &ThemePalette,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width.max(16.0), height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let bg = if p.dark {
        Color32::from_rgba_unmultiplied(0x0B, 0x0C, 0x0E, 145)
    } else {
        p.surface_subtle
    };
    ui.painter().rect_filled(rect, CornerRadius::same(7), bg);

    if samples.len() < 2 {
        let y = rect.bottom() - 4.0;
        ui.painter().line_segment(
            [Pos2::new(rect.left() + 6.0, y), Pos2::new(rect.right() - 6.0, y)],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 55)),
        );
        return;
    }

    let max_val = samples.iter().copied().max().unwrap_or(1).max(1) as f32;
    let pad_x = 4.0;
    let pad_top = 6.0;
    let pad_bottom = 3.0;
    let inner_w = (rect.width() - pad_x * 2.0).max(1.0);
    let inner_h = (rect.height() - pad_top - pad_bottom).max(1.0);
    let n = samples.len();

    let mut line_pts = Vec::with_capacity(n);
    for (i, &val) in samples.iter().enumerate() {
        let t = i as f32 / (n - 1) as f32;
        let x = rect.left() + pad_x + t * inner_w;
        let norm = (val as f32 / max_val).clamp(0.0, 1.0);
        let y = rect.bottom() - pad_bottom - norm * inner_h;
        line_pts.push(Pos2::new(x, y));
    }

    // Render filled area using vertical quad strips instead of convex_polygon so concave multi-peak graphs never overlap.
    let fill_color = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), if p.dark { 36 } else { 28 });
    let baseline = rect.bottom() - pad_bottom;
    let mut mesh = egui::Mesh::default();
    for pair in line_pts.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let base_idx = mesh.vertices.len() as u32;
        mesh.colored_vertex(a, fill_color);
        mesh.colored_vertex(b, fill_color);
        mesh.colored_vertex(Pos2::new(b.x, baseline), fill_color);
        mesh.colored_vertex(Pos2::new(a.x, baseline), fill_color);
        mesh.add_triangle(base_idx, base_idx + 1, base_idx + 2);
        mesh.add_triangle(base_idx, base_idx + 2, base_idx + 3);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter()
        .add(PathShape::line(line_pts, Stroke::new(1.6, color)));
}

pub fn segment_bar(
    ui: &mut Ui,
    total_size: u64,
    segments: &[SegmentRecord],
    width: f32,
    height: f32,
    fill_color: Color32,
    p: &ThemePalette,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width.max(16.0), height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let track = if p.dark {
        Color32::from_rgb(0x23, 0x26, 0x2D)
    } else {
        Color32::from_rgb(0xE4, 0xE7, 0xED)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(5), track);

    if total_size == 0 || segments.is_empty() {
        return;
    }

    let total_f = total_size as f64;
    let gap = if segments.len() > 1 { 1.5 } else { 0.0 };
    let divider_color = if p.dark { p.canvas } else { p.surface };

    for seg in segments {
        let len = seg.len();
        if len == 0 {
            continue;
        }
        let x0 = rect.left() + ((seg.start_byte as f64 / total_f) as f32) * rect.width();
        let x1 = rect.left()
            + (((seg.end_byte.saturating_add(1)).min(total_size) as f64 / total_f) as f32)
                * rect.width();
        let seg_w = (x1 - x0 - gap * 0.5).max(1.0);
        let done_ratio = (seg.downloaded.min(len) as f64 / len as f64).clamp(0.0, 1.0) as f32;
        if done_ratio > 0.0 {
            let filled_rect = Rect::from_min_size(
                Pos2::new(x0, rect.top()),
                Vec2::new((seg_w * done_ratio).max(1.0), rect.height()),
            );
            ui.painter()
                .rect_filled(filled_rect, CornerRadius::same(3), fill_color);
        }
        if seg.start_byte > 0 {
            ui.painter().line_segment(
                [Pos2::new(x0, rect.top()), Pos2::new(x0, rect.bottom())],
                Stroke::new(1.0, divider_color),
            );
        }
    }
}

pub fn segmented_tabs(ui: &mut Ui, items: &[&str], active: &mut usize, p: &ThemePalette) -> bool {
    let mut changed = false;
    let outer = Frame::new()
        .fill(p.surface_subtle)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(3));
    outer.show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(2.0);
            for (idx, label) in items.iter().enumerate() {
                let is_active = *active == idx;
                let font = FontId::new(12.0, if is_active { semibold_family() } else { medium_family() });
                let fg = if is_active {
                    p.text_primary
                } else {
                    p.text_secondary
                };
                let galley = ui.painter().layout_no_wrap((*label).to_string(), font, fg);
                let size = Vec2::new(galley.size().x + 22.0, 26.0);
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Tab, ui.is_enabled(), is_active, *label)
                });
                if ui.is_rect_visible(rect) {
                    if is_active {
                        ui.painter().rect(
                            rect,
                            CornerRadius::same(7),
                            p.surface,
                            Stroke::new(1.0, p.border_strong),
                            StrokeKind::Inside,
                        );
                    } else if resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(7),
                            Color32::from_rgba_unmultiplied(
                                p.text_primary.r(),
                                p.text_primary.g(),
                                p.text_primary.b(),
                                10,
                            ),
                        );
                    }
                    ui.painter().galley(
                        Pos2::new(
                            rect.center().x - galley.size().x * 0.5,
                            rect.center().y - galley.size().y * 0.5,
                        ),
                        galley,
                        fg,
                    );
                    focus_ring(ui, &resp, rect, 7, p);
                }
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if resp.clicked() && !is_active {
                    *active = idx;
                    changed = true;
                }
            }
        });
    });
    changed
}

pub fn custom_titlebar(
    ui: &mut Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    lang: crate::i18n::Lang,
    is_maximized: bool,
    on_minimize: &mut bool,
    on_close_to_tray: &mut bool,
) {
    let height = 32.0;
    let available = ui.available_width();
    let (full_rect, _) = ui.allocate_exact_size(Vec2::new(available, height), Sense::hover());

    let btns_w = 132.0;
    let drag_rect = Rect::from_min_max(
        full_rect.min,
        Pos2::new((full_rect.right() - btns_w).max(full_rect.left()), full_rect.bottom()),
    );
    let drag_resp = ui.interact(drag_rect, Id::unique("mdm_titlebar_drag"), Sense::click_and_drag());
    if drag_resp.drag_started_by(egui::PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if drag_resp.double_clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
    }

    let painter = ui.painter();
    let btn_w = 44.0;
    let min_rect = Rect::from_min_size(Pos2::new(full_rect.right() - btn_w * 3.0, full_rect.top()), Vec2::new(btn_w, height));
    let max_rect = Rect::from_min_size(Pos2::new(full_rect.right() - btn_w * 2.0, full_rect.top()), Vec2::new(btn_w, height));
    let close_rect = Rect::from_min_size(Pos2::new(full_rect.right() - btn_w, full_rect.top()), Vec2::new(btn_w, height));

    let min_resp = ui.interact(min_rect, Id::unique("mdm_cap_min"), Sense::click());
    let max_resp = ui.interact(max_rect, Id::unique("mdm_cap_max"), Sense::click());
    let close_resp = ui.interact(close_rect, Id::unique("mdm_cap_close"), Sense::click());

    if min_resp.hovered() {
        painter.rect_filled(min_rect, CornerRadius::ZERO, p.surface_hover);
    }
    painter.text(
        min_rect.center(),
        Align2::CENTER_CENTER,
        icons::MINUS,
        FontId::new(13.0, icon_family()),
        if min_resp.hovered() { p.text_primary } else { p.text_secondary },
    );

    if max_resp.hovered() {
        painter.rect_filled(max_rect, CornerRadius::ZERO, p.surface_hover);
    }
    painter.text(
        max_rect.center(),
        Align2::CENTER_CENTER,
        if is_maximized { icons::STACK } else { icons::SQUARE },
        FontId::new(11.5, icon_family()),
        if max_resp.hovered() { p.text_primary } else { p.text_secondary },
    );

    if close_resp.hovered() {
        painter.rect_filled(close_rect, CornerRadius::ZERO, Color32::from_rgb(0xC7, 0x38, 0x4B));
    }
    painter.text(
        close_rect.center(),
        Align2::CENTER_CENTER,
        icons::X,
        FontId::new(13.0, icon_family()),
        if close_resp.hovered() { Color32::WHITE } else { p.text_secondary },
    );

    let min_name = crate::i18n::t(lang, "Küçült", "Minimize");
    let max_name = if is_maximized {
        crate::i18n::t(lang, "Önceki boyut", "Restore")
    } else {
        crate::i18n::t(lang, "Ekranı kapla", "Maximize")
    };
    let close_name = crate::i18n::t(lang, "Tepsiye gizle", "Hide to tray");
    for (response, name) in [(&min_resp, min_name), (&max_resp, max_name), (&close_resp, close_name)] {
        button_info(ui, response, name);
    }

    if min_resp
        .on_hover_text(min_name)
        .clicked()
    {
        *on_minimize = true;
    }
    if max_resp.on_hover_text(max_name).clicked()
    {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
    }
    if close_resp.on_hover_text(close_name).clicked()
    {
        *on_close_to_tray = true;
    }
}

/// 6px border & corner hit-test for frameless window resizing (excluding titlebar caption buttons).
pub fn handle_frameless_resize(ctx: &egui::Context, is_maximized: bool) {
    if is_maximized {
        return;
    }
    let rect = ctx.content_rect();
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    // Keep top-right caption buttons (Min / Max / Close = 3 * 46px wide, 38px tall) clickable without resize hijack.
    let caption_zone = Rect::from_min_max(
        Pos2::new(rect.right() - 140.0, rect.top()),
        Pos2::new(rect.right(), rect.top() + 38.0),
    );
    if caption_zone.contains(pos) {
        return;
    }
    let border = 6.0;
    let left = pos.x - rect.left() < border;
    let right = rect.right() - pos.x < border;
    let top = pos.y - rect.top() < border;
    let bottom = rect.bottom() - pos.y < border;

    let dir = match (left, right, top, bottom) {
        (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNwSe)),
        (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNeSw)),
        (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeNeSw)),
        (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeNwSe)),
        (true, _, _, _) => Some((ResizeDirection::West, CursorIcon::ResizeHorizontal)),
        (_, true, _, _) => Some((ResizeDirection::East, CursorIcon::ResizeHorizontal)),
        (_, _, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeVertical)),
        (_, _, _, true) => Some((ResizeDirection::South, CursorIcon::ResizeVertical)),
        _ => None,
    };

    if let Some((resize_dir, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(resize_dir));
        }
    }
}

pub fn draw_toasts(
    ctx: &egui::Context,
    toasts: &mut Vec<ToastItem>,
    lang: crate::i18n::Lang,
    p: &ThemePalette,
) {
    let now = Instant::now();
    toasts.retain(|t| !t.is_expired(now));
    if toasts.is_empty() {
        return;
    }

    let reduced = motion::is_reduced(ctx);
    let mut dismiss_id: Option<u64> = None;
    Area::new(Id::unique("mdm_toasts"))
        .order(Order::Foreground)
        .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-18.0, -18.0))
        .show(ctx, |ui| {
            ui.with_layout(egui::Layout::bottom_up(Align::RIGHT), |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for toast in toasts.iter_mut().rev().take(4) {
                    let (icon, fg, tint_bg) = match toast.kind {
                        ToastKind::Success => (icons::CHECK_CIRCLE, p.success, p.success_bg),
                        ToastKind::Error => (icons::WARNING_CIRCLE, p.danger, p.danger_bg),
                        ToastKind::Info => (icons::INFO, p.accent, p.accent_soft),
                    };
                    let frame = Frame::new()
                        .fill(p.surface)
                        .stroke(Stroke::new(1.0, p.border_strong))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(12, 9))
                        .shadow(Shadow {
                            offset: [0, 6],
                            blur: 16,
                            spread: 0,
                            color: p.shadow_color,
                        });

                    let left = toast
                        .life()
                        .saturating_sub(now.saturating_duration_since(toast.created_at));
                    let mut opacity =
                        motion::appear(ui.ctx(), Id::unique(("mdm_toast", toast.id)), ());
                    if !reduced && toast.hovered_since.is_none() {
                        if left < TOAST_FADE {
                            opacity *= left.as_secs_f32() / TOAST_FADE.as_secs_f32();
                            ui.ctx().request_repaint_after(Duration::from_millis(16));
                        } else {
                            // Wake up when the fade is due.
                            ui.ctx().request_repaint_after(left - TOAST_FADE);
                        }
                    }

                    let shown = ui.scope(|ui| {
                        ui.multiply_opacity(opacity);
                        frame.show(ui, |ui| {
                            // The stack is right aligned, so this row runs from
                            // right to left: close, text, icon.
                            ui.horizontal(|ui| {
                                if icon_button(
                                    ui,
                                    icons::X,
                                    crate::i18n::t(lang, "Kapat", "Close"),
                                    false,
                                    22.0,
                                    p,
                                )
                                .clicked()
                                {
                                    dismiss_id = Some(toast.id);
                                }
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&toast.text)
                                            .size(12.5)
                                            .color(p.text_primary),
                                    )
                                    .halign(Align::LEFT)
                                    .wrap(),
                                );
                                let (badge_rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                                ui.painter()
                                    .rect_filled(badge_rect, CornerRadius::same(6), tint_bg);
                                ui.painter().text(
                                    badge_rect.center(),
                                    Align2::CENTER_CENTER,
                                    icon,
                                    FontId::new(13.0, icon_family()),
                                    fg,
                                );
                            });
                        });
                    });
                    let hovered = ui.rect_contains_pointer(shown.response.rect);
                    toast.set_hovered(hovered, now);
                }
            });
        });

    if let Some(id) = dismiss_id {
        if reduced {
            toasts.retain(|t| t.id != id);
        } else if let Some(toast) = toasts.iter_mut().find(|t| t.id == id) {
            toast.closing = true;
            toast.hovered_since = None;
            toast.created_at = now - (toast.life() - TOAST_FADE);
            ctx.request_repaint();
        }
    }
}

pub fn paint_checkbox(painter: &egui::Painter, rect: Rect, checked: bool, hovered: bool, p: &ThemePalette) {
    let bg = if checked {
        p.accent_solid
    } else if hovered {
        p.surface_hover
    } else {
        p.input_bg
    };
    let border = if checked {
        p.accent_solid
    } else {
        p.border_strong
    };
    painter.rect(
        rect,
        CornerRadius::same(5),
        bg,
        Stroke::new(1.2, border),
        StrokeKind::Inside,
    );
    if checked {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            icons::CHECK,
            FontId::new(11.0, icon_family()),
            p.on_accent,
        );
    }
}

#[allow(dead_code)]
pub fn draw_checkbox(ui: &mut Ui, checked: &mut bool, label: &str, p: &ThemePalette) -> Response {
    let size = Vec2::splat(17.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *checked = !*checked;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        paint_checkbox(ui.painter(), rect, *checked, resp.hovered(), p);
        focus_ring(ui, &resp, rect, 5, p);
    }
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *checked, label)
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

// Building blocks for the pages that are rewritten next; `allow(dead_code)` until then.

/// Page title with an optional subtitle; `trailing` is laid out right to left.
pub fn page_header(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    p: &ThemePalette,
    trailing: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| {
            trailing(ui);
            ui.with_layout(egui::Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = space::XS * 0.5;
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(title)
                            .font(FontId::new(text_size::TITLE, bold_family()))
                            .color(p.text_primary),
                    )
                    .wrap(),
                );
                if let Some(subtitle) = subtitle {
                    wrapped_text(ui, subtitle, text_size::LABEL, p.text_secondary);
                }
            });
        });
    });
}

fn wrapped_text(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    ui.add(egui::Label::new(egui::RichText::new(text).size(size).color(color)).wrap());
}

fn title_and_description(ui: &mut Ui, title: &str, description: Option<&str>, p: &ThemePalette) {
    ui.spacing_mut().item_spacing.y = 1.0;
    ui.add(
        egui::Label::new(
            egui::RichText::new(title)
                .font(FontId::new(text_size::BODY, semibold_family()))
                .color(p.text_primary),
        )
        .wrap(),
    );
    if let Some(description) = description {
        wrapped_text(ui, description, text_size::SMALL, p.text_secondary);
    }
}

/// Draws `content` below the text above it with a gap; no gap when it stays empty.
fn below_text(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let mut area = ui.available_rect_before_wrap();
    area.min.y += space::SM;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
    child.spacing_mut().item_spacing.y = space::SM;
    content(&mut child);
    let used = child.min_rect();
    if used.height() > 0.0 {
        ui.advance_cursor_after_rect(used);
    }
}

/// Below this width a [`setting_row`] puts its control under the text.
const SETTING_ROW_STACK_WIDTH: f32 = 440.0;

/// A setting: title and description on the left, `control` on the right.
#[allow(dead_code)]
pub fn setting_row<R>(
    ui: &mut Ui,
    title: &str,
    description: Option<&str>,
    p: &ThemePalette,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    let width = ui.available_width();
    if width < SETTING_ROW_STACK_WIDTH {
        return ui
            .vertical(|ui| {
                title_and_description(ui, title, description, p);
                ui.add_space(space::SM);
                ui.horizontal(control).inner
            })
            .inner;
    }
    // The text takes what the control left free last time it was drawn. The title
    // keeps a row from using the width of another tab's row in the same place.
    let id = ui.next_auto_id().with(("mdm_setting_row", title));
    let control_width = ui.data(|d| d.get_temp::<f32>(id));
    let reserve = control_width.unwrap_or(200.0);
    ui.horizontal(|ui| {
        let text_width = (width - reserve - space::LG).max(160.0);
        ui.vertical(|ui| {
            ui.set_width(text_width);
            title_and_description(ui, title, description, p);
        });
        ui.add_space((space::LG - ui.spacing().item_spacing.x).max(0.0));
        let shown = ui.horizontal(control);
        let measured = shown.response.rect.width();
        if control_width.is_none_or(|w| (w - measured).abs() > 0.5) {
            ui.data_mut(|d| d.insert_temp(id, measured));
            // Lay the frame out again instead of showing the wrong guess.
            ui.ctx().request_discard("setting_row control width");
            ui.ctx().request_repaint();
        }
        shown.inner
    })
    .inner
}

const STEPPER_BUTTON: f32 = 28.0;
const STEPPER_FIELD: f32 = 60.0;

/// `−` field `+` for a whole number. `pending` is typed text that is not saved
/// yet; the caller owns it. The second value is text to save now: what was typed
/// (Enter or focus loss, unchecked) or the result of a button (within `range`).
#[allow(clippy::too_many_arguments)]
pub fn number_stepper(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    current: u64,
    pending: &mut Option<String>,
    range: std::ops::RangeInclusive<u64>,
    step: u64,
    suffix: &str,
    p: &ThemePalette,
) -> (Response, Option<String>) {
    let english = ui.data(|d| d.get_temp::<bool>(Id::unique("mdm_lang_en"))).unwrap_or(false);
    let (min, max) = range.into_inner();
    let edit_id = ui.make_persistent_id(id);
    let value = pending
        .as_deref()
        .and_then(|t| t.trim().parse::<u64>().ok())
        .unwrap_or(current);
    let mut commit = None;

    let suffix_width = if suffix.is_empty() {
        0.0
    } else {
        let font = FontId::new(text_size::LABEL, medium_family());
        let galley = ui.painter().layout_no_wrap(suffix.to_string(), font, p.text_secondary);
        galley.size().x + space::XS
    };
    // `TextEdit` adds its own margin of 4 points on each side.
    let width = 2.0 * STEPPER_BUTTON + STEPPER_FIELD + 8.0 + 2.0 * space::XS + suffix_width;

    let response = ui
        .allocate_ui_with_layout(
            Vec2::new(width, STEPPER_BUTTON),
            egui::Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = space::XS;
                let minus = ui
                    .add_enabled_ui(value > min, |ui| {
                        let name = if english {
                            format!("Decrease {label}")
                        } else {
                            format!("{label}: azalt")
                        };
                        icon_button(ui, icons::MINUS, &name, false, STEPPER_BUTTON, p)
                    })
                    .inner;

                let mut text = pending.clone().unwrap_or_else(|| current.to_string());
                let field = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .id(edit_id)
                        .desired_width(STEPPER_FIELD)
                        .char_limit(20)
                        .align(Align2::CENTER_CENTER),
                );
                ui.ctx()
                    .accesskit_node_builder(field.id, |node| node.set_label(label));
                if field.changed() {
                    *pending = Some(text);
                }
                if field.lost_focus() {
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        *pending = None;
                    } else {
                        commit = pending.clone();
                    }
                }

                let plus = ui
                    .add_enabled_ui(value < max, |ui| {
                        let name = if english {
                            format!("Increase {label}")
                        } else {
                            format!("{label}: artır")
                        };
                        icon_button(ui, icons::PLUS, &name, false, STEPPER_BUTTON, p)
                    })
                    .inner;

                if minus.clicked() {
                    commit = Some(value.saturating_sub(step).clamp(min, max).to_string());
                }
                if plus.clicked() {
                    commit = Some(value.saturating_add(step).clamp(min, max).to_string());
                }
                if !suffix.is_empty() {
                    ui.label(
                        egui::RichText::new(suffix)
                            .font(FontId::new(text_size::LABEL, medium_family()))
                            .color(p.text_secondary),
                    );
                }
                field
            },
        )
        .inner;

    if commit.is_some() {
        ui.ctx().request_repaint();
    }
    (response, commit)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    Info,
    Success,
    Warning,
    Error,
}

/// Names a container's own node, so what it holds are its children. A node on the
/// frame's response would lie over them and swallow their accessibility actions.
fn name_container(ui: &Ui, role: egui::Role, label: impl Into<String>) {
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(role);
        node.set_label(label.into());
    });
}

/// Tinted message with an icon and optional actions.
pub fn status_banner(
    ui: &mut Ui,
    kind: BannerKind,
    title: &str,
    body: Option<&str>,
    p: &ThemePalette,
    actions: impl FnOnce(&mut Ui),
) {
    let (icon, color, tint, role) = match kind {
        BannerKind::Info => (icons::INFO, p.info, p.info_bg, egui::Role::Status),
        BannerKind::Success => (icons::CHECK_CIRCLE, p.success, p.success_bg, egui::Role::Status),
        BannerKind::Warning => (icons::WARNING, p.warning, p.warning_bg, egui::Role::Alert),
        BannerKind::Error => (icons::WARNING_CIRCLE, p.danger, p.danger_bg, egui::Role::Alert),
    };
    Frame::new()
        .fill(tint)
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 70),
        ))
        .corner_radius(CornerRadius::same(radius::MD))
        .inner_margin(Margin::same(space::MD as i8))
        .show(ui, |ui| {
            name_container(ui, role, title);
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.label(
                    egui::RichText::new(icon)
                        .font(FontId::new(18.0, icon_family()))
                        .color(color),
                );
                ui.vertical(|ui| {
                    title_and_description(ui, title, body, p);
                    // A banner without actions leaves no empty row.
                    ui.spacing_mut().interact_size.y = 0.0;
                    below_text(ui, |ui| {
                        ui.horizontal_wrapped(actions);
                    });
                });
            });
        });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Todo,
    Active,
    Done,
    Error,
}

/// One numbered step of a guided flow.
#[allow(clippy::too_many_arguments)]
pub fn step_card(
    ui: &mut Ui,
    number: u32,
    state: StepState,
    title: &str,
    body: &str,
    p: &ThemePalette,
    content: impl FnOnce(&mut Ui),
) {
    let english = ui.data(|d| d.get_temp::<bool>(Id::unique("mdm_lang_en"))).unwrap_or(false);
    let (accent, mark, state_name) = match state {
        StepState::Todo => (p.border_strong, None, ["bekliyor", "to do"]),
        StepState::Active => (p.accent, None, ["sırada", "current"]),
        StepState::Done => (p.success, Some(icons::CHECK), ["tamamlandı", "done"]),
        StepState::Error => (p.danger, Some(icons::X), ["hata", "error"]),
    };
    let (step, state_name) = if english {
        ("Step", state_name[1])
    } else {
        ("Adım", state_name[0])
    };
    let name = format!("{step} {number}: {title} ({state_name})");
    card_frame(p)
        .stroke(Stroke::new(
            1.0,
            if state == StepState::Active { p.accent } else { p.border },
        ))
        .show(ui, |ui| {
            name_container(ui, egui::Role::Group, name);
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = space::MD;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                ui.painter()
                    .circle_stroke(rect.center(), 12.0, Stroke::new(1.5, accent));
                let (text, font) = match mark {
                    Some(icon) => (icon.to_string(), FontId::new(13.0, icon_family())),
                    None => (
                        number.to_string(),
                        FontId::new(text_size::LABEL, semibold_family()),
                    ),
                };
                let color = if state == StepState::Todo {
                    p.text_muted
                } else {
                    accent
                };
                ui.painter()
                    .text(rect.center(), Align2::CENTER_CENTER, text, font, color);
                ui.vertical(|ui| {
                    title_and_description(ui, title, Some(body), p);
                    below_text(ui, content);
                });
            });
        });
}

#[cfg(test)]
mod smooth_tests {
    use super::smooth_step;

    #[test]
    fn approaches_without_overshoot_settles_and_jumps_after_a_gap() {
        assert_eq!(smooth_step(None, 0.4, 400.0, 0.0), (0.4, false));
        let (mut shown, mut now, mut moving) = (0.0_f32, 0.0_f64, true);
        for _ in 0..200 {
            now += 0.033;
            let (next, still) = smooth_step(Some((shown, now - 0.033)), 1.0, 400.0, now);
            assert!(next > shown || !moving);
            assert!(next <= 1.0);
            shown = next;
            moving = still;
            if !moving {
                break;
            }
        }
        assert_eq!((shown, moving), (1.0, false));
        assert_eq!(smooth_step(Some((0.1, 0.0)), 0.9, 400.0, 1.5), (0.9, false));
    }
}
