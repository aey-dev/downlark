use std::path::PathBuf;
use std::sync::Arc;

use egui::epaint::Shadow;
use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle,
};

const INTER_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
const INTER_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/Inter-Medium.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-SemiBold.ttf");
const INTER_BOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-Bold.ttf");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn label_lang(self, lang: crate::i18n::Lang) -> &'static str {
        match self {
            Self::System => crate::i18n::t(lang, "Sistem", "System"),
            Self::Light => crate::i18n::t(lang, "Açık", "Light"),
            Self::Dark => crate::i18n::t(lang, "Koyu", "Dark"),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }

    pub fn is_dark(self, system_light: bool) -> bool {
        match self {
            Self::System => !system_light,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccentPreset {
    Blue,
    Violet,
    Emerald,
    Coral,
    Amber,
}

impl AccentPreset {
    pub const ALL: [Self; 5] = [
        Self::Blue,
        Self::Violet,
        Self::Emerald,
        Self::Coral,
        Self::Amber,
    ];

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "violet" => Self::Violet,
            "emerald" => Self::Emerald,
            "coral" => Self::Coral,
            "amber" => Self::Amber,
            _ => Self::Blue,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Violet => "violet",
            Self::Emerald => "emerald",
            Self::Coral => "coral",
            Self::Amber => "amber",
        }
    }

    pub fn label_lang(self, lang: crate::i18n::Lang) -> &'static str {
        match self {
            Self::Blue => crate::i18n::t(lang, "Mavi", "Blue"),
            Self::Violet => crate::i18n::t(lang, "Menekşe", "Violet"),
            Self::Emerald => crate::i18n::t(lang, "Zümrüt", "Emerald"),
            Self::Coral => crate::i18n::t(lang, "Mercan", "Coral"),
            Self::Amber => crate::i18n::t(lang, "Kehribar", "Amber"),
        }
    }

    pub fn swatch(self, dark: bool) -> Color32 {
        match (self, dark) {
            (Self::Blue, false) => Color32::from_rgb(0x25, 0x63, 0xEB),
            (Self::Blue, true) => Color32::from_rgb(0x6B, 0xA3, 0xF7),
            (Self::Violet, false) => Color32::from_rgb(0x6D, 0x4A, 0xD8),
            (Self::Violet, true) => Color32::from_rgb(0xA7, 0x8B, 0xFA),
            (Self::Emerald, false) => Color32::from_rgb(0x17, 0x8A, 0x62),
            (Self::Emerald, true) => Color32::from_rgb(0x4E, 0xB8, 0x83),
            (Self::Coral, false) => Color32::from_rgb(0xCC, 0x3B, 0x58),
            (Self::Coral, true) => Color32::from_rgb(0xEC, 0x7C, 0x92),
            (Self::Amber, false) => Color32::from_rgb(0xB8, 0x73, 0x0B),
            (Self::Amber, true) => Color32::from_rgb(0xE7, 0xB1, 0x53),
        }
    }

    pub fn solid_fill(self) -> Color32 {
        match self {
            Self::Blue => Color32::from_rgb(0x2F, 0x6F, 0xE4),
            Self::Violet => Color32::from_rgb(0x6D, 0x4A, 0xD8),
            Self::Emerald => Color32::from_rgb(0x17, 0x8A, 0x62),
            Self::Coral => Color32::from_rgb(0xCC, 0x3B, 0x58),
            Self::Amber => Color32::from_rgb(0xD9, 0x91, 0x1E),
        }
    }

    pub fn solid_hover(self) -> Color32 {
        match self {
            Self::Blue => Color32::from_rgb(0x25, 0x5C, 0xC4),
            Self::Violet => Color32::from_rgb(0x5B, 0x38, 0xC2),
            Self::Emerald => Color32::from_rgb(0x12, 0x71, 0x50),
            Self::Coral => Color32::from_rgb(0xB2, 0x2E, 0x48),
            Self::Amber => Color32::from_rgb(0xC0, 0x7D, 0x12),
        }
    }

    pub fn on_solid(self) -> Color32 {
        match self {
            Self::Amber => Color32::from_rgb(0x14, 0x15, 0x19),
            _ => Color32::WHITE,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub dark: bool,
    pub mica_active: bool,
    pub canvas: Color32,
    pub sidebar: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub surface_selected: Color32,
    pub surface_subtle: Color32,
    pub input_bg: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_solid: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub success: Color32,
    pub success_bg: Color32,
    pub warning: Color32,
    pub warning_bg: Color32,
    pub danger: Color32,
    pub danger_bg: Color32,
    pub info: Color32,
    pub info_bg: Color32,
    pub backdrop: Color32,
    pub shadow_color: Color32,
}

impl ThemePalette {
    pub fn build(dark: bool, accent_preset: AccentPreset, mica_active: bool) -> Self {
        let accent = accent_preset.swatch(dark);
        let accent_solid = accent_preset.solid_fill();
        let accent_hover = accent_preset.solid_hover();
        let on_accent = accent_preset.on_solid();

        if dark {
            let canvas = if mica_active {
                Color32::from_rgba_unmultiplied(0x11, 0x12, 0x14, 234)
            } else {
                Color32::from_rgb(0x11, 0x12, 0x14)
            };
            let sidebar = if mica_active {
                Color32::from_rgba_unmultiplied(0x0C, 0x0D, 0x0F, 178)
            } else {
                Color32::from_rgb(0x0C, 0x0D, 0x0F)
            };
            let accent_soft = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 28);

            Self {
                dark: true,
                mica_active,
                canvas,
                sidebar,
                surface: Color32::from_rgb(0x17, 0x19, 0x1C),
                surface_hover: Color32::from_rgb(0x1D, 0x20, 0x24),
                surface_selected: Color32::from_rgb(0x1E, 0x21, 0x26),
                surface_subtle: Color32::from_rgb(0x21, 0x24, 0x29),
                input_bg: Color32::from_rgb(0x14, 0x16, 0x19),
                border: Color32::from_rgb(0x23, 0x26, 0x2C),
                border_strong: Color32::from_rgb(0x30, 0x34, 0x3D),
                text_primary: Color32::from_rgb(0xEC, 0xED, 0xF0),
                text_secondary: Color32::from_rgb(0x9A, 0x9F, 0xA9),
                text_muted: Color32::from_rgb(0x63, 0x69, 0x75),
                accent,
                accent_solid,
                accent_hover,
                accent_soft,
                on_accent,
                success: Color32::from_rgb(0x4E, 0xB8, 0x83),
                success_bg: Color32::from_rgba_unmultiplied(0x4E, 0xB8, 0x83, 24),
                warning: Color32::from_rgb(0xDC, 0xA3, 0x3A),
                warning_bg: Color32::from_rgba_unmultiplied(0xDC, 0xA3, 0x3A, 24),
                danger: Color32::from_rgb(0xDF, 0x68, 0x78),
                danger_bg: Color32::from_rgba_unmultiplied(0xDF, 0x68, 0x78, 26),
                info: Color32::from_rgb(0x5E, 0x9E, 0xF2),
                info_bg: Color32::from_rgba_unmultiplied(0x5E, 0x9E, 0xF2, 24),
                backdrop: Color32::from_rgba_unmultiplied(0x05, 0x06, 0x08, 128),
                shadow_color: Color32::from_rgba_unmultiplied(0, 0, 0, 92),
            }
        } else {
            let canvas = if mica_active {
                Color32::from_rgba_unmultiplied(0xF6, 0xF7, 0xF9, 238)
            } else {
                Color32::from_rgb(0xF6, 0xF7, 0xF9)
            };
            let sidebar = if mica_active {
                Color32::from_rgba_unmultiplied(0xEF, 0xF1, 0xF4, 184)
            } else {
                Color32::from_rgb(0xEF, 0xF1, 0xF4)
            };
            let accent_soft = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 20);

            Self {
                dark: false,
                mica_active,
                canvas,
                sidebar,
                surface: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                surface_hover: Color32::from_rgb(0xF2, 0xF4, 0xF7),
                surface_selected: Color32::from_rgb(0xEA, 0xEC, 0xEF),
                surface_subtle: Color32::from_rgb(0xE8, 0xEB, 0xF0),
                input_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                border: Color32::from_rgb(0xE2, 0xE5, 0xEB),
                border_strong: Color32::from_rgb(0xCF, 0xD5, 0xDE),
                text_primary: Color32::from_rgb(0x12, 0x14, 0x18),
                text_secondary: Color32::from_rgb(0x56, 0x5E, 0x6B),
                text_muted: Color32::from_rgb(0x8A, 0x92, 0xA0),
                accent,
                accent_solid,
                accent_hover,
                accent_soft,
                on_accent,
                success: Color32::from_rgb(0x16, 0x86, 0x57),
                success_bg: Color32::from_rgba_unmultiplied(0x16, 0x86, 0x57, 18),
                warning: Color32::from_rgb(0xA8, 0x6D, 0x0B),
                warning_bg: Color32::from_rgba_unmultiplied(0xA8, 0x6D, 0x0B, 18),
                danger: Color32::from_rgb(0xC7, 0x38, 0x4B),
                danger_bg: Color32::from_rgba_unmultiplied(0xC7, 0x38, 0x4B, 18),
                info: Color32::from_rgb(0x23, 0x62, 0xC7),
                info_bg: Color32::from_rgba_unmultiplied(0x23, 0x62, 0xC7, 18),
                backdrop: Color32::from_rgba_unmultiplied(0x0F, 0x17, 0x2A, 68),
                shadow_color: Color32::from_rgba_unmultiplied(0x0F, 0x17, 0x2A, 26),
            }
        }
    }
}

pub fn blend_color(base: Color32, tint: Color32, alpha: f32) -> Color32 {
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let r = (base.r() as f32 * inv + tint.r() as f32 * a).round() as u8;
    let g = (base.g() as f32 * inv + tint.g() as f32 * a).round() as u8;
    let b = (base.b() as f32 * inv + tint.b() as f32 * a).round() as u8;
    Color32::from_rgb(r, g, b)
}

pub fn medium_family() -> FontFamily {
    FontFamily::Name("medium".into())
}

pub fn semibold_family() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn icon_family() -> FontFamily {
    FontFamily::Name("icons".into())
}

pub fn icon_rich(icon: &str, size: f32, color: Color32) -> egui::RichText {
    egui::RichText::new(icon)
        .font(FontId::new(size, icon_family()))
        .color(color)
}

#[allow(clippy::too_many_arguments)]
pub fn icon_text_job(
    icon: &str,
    label: &str,
    icon_size: f32,
    text_size: f32,
    text_family: FontFamily,
    icon_color: Color32,
    text_color: Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        icon,
        0.0,
        egui::TextFormat {
            font_id: FontId::new(icon_size, icon_family()),
            color: icon_color,
            ..Default::default()
        },
    );
    job.append(
        &format!("  {label}"),
        0.0,
        egui::TextFormat {
            font_id: FontId::new(text_size, text_family),
            color: text_color,
            ..Default::default()
        },
    );
    job
}

fn load_system_font(filename: &str) -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        let win_dir = std::env::var("WINDIR")
            .or_else(|_| std::env::var("SystemRoot"))
            .unwrap_or_else(|_| r"C:\Windows".to_string());
        let path = PathBuf::from(win_dir).join("Fonts").join(filename);
        std::fs::read(path).ok()
    }
    #[cfg(not(windows))]
    {
        let _ = filename;
        None
    }
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    // Embed official Inter v4.1 static weights (OFL-1.1) for crisp cross-machine typography
    fonts
        .font_data
        .insert("inter_regular".into(), Arc::new(FontData::from_static(INTER_REGULAR)));
    fonts
        .font_data
        .insert("inter_medium".into(), Arc::new(FontData::from_static(INTER_MEDIUM)));
    fonts
        .font_data
        .insert("inter_semibold".into(), Arc::new(FontData::from_static(INTER_SEMIBOLD)));
    fonts
        .font_data
        .insert("inter_bold".into(), Arc::new(FontData::from_static(INTER_BOLD)));

    if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
        list.insert(0, "inter_regular".into());
    }

    if let Some(bytes) = load_system_font("consola.ttf") {
        fonts
            .font_data
            .insert("consolas".into(), Arc::new(FontData::from_owned(bytes)));
        if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
            list.insert(0, "consolas".into());
        }
    }

    // Register Phosphor strictly in its own isolated family so Inter v4.1 PUA glyphs
    // never hijack icon codepoints.
    let phosphor_data = FontData::from_static(egui_phosphor::Variant::Regular.font_bytes()).tweak(
        egui::FontTweak {
            y_offset_factor: 0.08,
            ..Default::default()
        },
    );
    fonts
        .font_data
        .insert("phosphor".into(), Arc::new(phosphor_data));
    fonts
        .families
        .insert(icon_family(), vec!["phosphor".to_string()]);

    let fallback_tail: Vec<String> = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|name| name != "inter_regular")
        .collect();

    let mut med = vec!["inter_medium".to_string()];
    med.extend(fallback_tail.clone());
    fonts.families.insert(medium_family(), med);

    let mut semi = vec!["inter_semibold".to_string()];
    semi.extend(fallback_tail.clone());
    fonts.families.insert(semibold_family(), semi);

    let mut bold = vec!["inter_bold".to_string()];
    bold.extend(fallback_tail);
    fonts.families.insert(bold_family(), bold);

    ctx.set_fonts(fonts);
}

/// Spacing scale in points.
pub mod space {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;
    #[allow(dead_code)]
    pub const XL: f32 = 24.0;
}

/// Corner radii.
pub mod radius {
    pub const SM: u8 = 6;
    pub const MD: u8 = 8;
    pub const LG: u8 = 12;
    #[allow(dead_code)]
    pub const PILL: u8 = 255;
}

/// Font sizes in points.
pub mod text_size {
    pub const CAPTION: f32 = 11.0;
    pub const SMALL: f32 = 11.5;
    pub const BODY: f32 = 13.0;
    pub const LABEL: f32 = 12.5;
    pub const SECTION: f32 = 15.0;
    pub const TITLE: f32 = 20.0;
}

/// Animation durations in seconds.
pub mod motion {
    pub const FAST: f32 = 0.12;
    pub const BASE: f32 = 0.18;
    #[allow(dead_code)]
    pub const SLOW: f32 = 0.22;
}

pub fn apply_egui_style(ctx: &egui::Context, p: &ThemePalette) {
    let mut style = (*ctx.global_style()).clone();

    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(text_size::TITLE, bold_family()),
    );
    style.text_styles.insert(
        TextStyle::Body,
        FontId::new(text_size::BODY, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(text_size::LABEL, medium_family()),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(text_size::SMALL, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(text_size::SMALL, FontFamily::Monospace),
    );

    style.spacing.item_spacing = egui::vec2(space::SM, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);
    style.spacing.window_margin = Margin::same(space::LG as i8);
    style.spacing.combo_height = 220.0;
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.indent = 16.0;
    style.spacing.interact_size = egui::vec2(32.0, 32.0);
    style.spacing.scroll = egui::style::ScrollStyle {
        floating: true,
        bar_width: 6.0,
        handle_min_length: 28.0,
        bar_inner_margin: 3.0,
        bar_outer_margin: 2.0,
        floating_allocated_width: 0.0,
        foreground_color: false,
        ..Default::default()
    };

    let mut v = if p.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.override_text_color = Some(p.text_primary);
    v.weak_text_color = Some(p.text_secondary);
    v.panel_fill = p.canvas;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.input_bg;
    v.faint_bg_color = p.surface_subtle;
    v.window_corner_radius = CornerRadius::same(radius::LG);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_stroke = Stroke::new(1.0, p.border_strong);
    v.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: p.shadow_color,
    };
    v.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: p.shadow_color,
    };
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.danger;
    v.text_edit_bg_color = Some(p.input_bg);

    v.widgets.noninteractive.bg_fill = p.surface;
    v.widgets.noninteractive.weak_bg_fill = p.surface_subtle;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(radius::MD);

    v.widgets.inactive.bg_fill = p.surface;
    v.widgets.inactive.weak_bg_fill = p.surface;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    v.widgets.inactive.corner_radius = CornerRadius::same(radius::MD);

    v.widgets.hovered.bg_fill = p.surface_hover;
    v.widgets.hovered.weak_bg_fill = p.surface_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
    v.widgets.hovered.corner_radius = CornerRadius::same(radius::MD);
    v.widgets.hovered.expansion = 0.0;

    v.widgets.active.bg_fill = p.surface_subtle;
    v.widgets.active.weak_bg_fill = p.surface_subtle;
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.border_strong);
    v.widgets.active.fg_stroke = Stroke::new(1.0, p.text_primary);
    v.widgets.active.corner_radius = CornerRadius::same(radius::MD);
    v.widgets.active.expansion = 0.0;

    v.widgets.open.bg_fill = p.surface_hover;
    v.widgets.open.weak_bg_fill = p.surface_hover;
    v.widgets.open.bg_stroke = Stroke::new(1.0, p.border_strong);
    v.widgets.open.fg_stroke = Stroke::new(1.0, p.text_primary);
    v.widgets.open.corner_radius = CornerRadius::same(radius::MD);

    style.visuals = v;
    // Zero stops egui's own animations too.
    style.animation_time = if super::motion::is_reduced(ctx) {
        0.0
    } else {
        motion::FAST
    };
    let egui_theme = if p.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(egui_theme);
    ctx.set_style_of(egui_theme, style.clone());
    ctx.set_global_style(style);
}
