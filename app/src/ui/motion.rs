//! Motion preference and small animation helpers built on egui's animation manager.
//!
//! The "reduced" flag lives in the egui context, so widgets only need `ctx`.
//! No helper asks for a repaint once its animation has finished.

use std::hash::{Hash, Hasher};

use egui::emath::TSTransform;

use super::theme::motion as timing;

/// Vertical travel of appearing content, in points.
const APPEAR_OFFSET: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionPref {
    System,
    Full,
    Reduced,
}

impl MotionPref {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "full" => MotionPref::Full,
            "reduced" => MotionPref::Reduced,
            _ => MotionPref::System,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            MotionPref::System => "system",
            MotionPref::Full => "full",
            MotionPref::Reduced => "reduced",
        }
    }

    pub fn label_lang(self, lang: crate::i18n::Lang) -> &'static str {
        match self {
            MotionPref::System => crate::i18n::t(lang, "Sistem", "System"),
            MotionPref::Full => crate::i18n::t(lang, "Açık", "Full"),
            MotionPref::Reduced => crate::i18n::t(lang, "Azaltılmış", "Reduced"),
        }
    }

    /// Whether motion is reduced, given the Windows "animation effects" setting.
    pub fn is_reduced(self, system_animations: bool) -> bool {
        match self {
            MotionPref::System => !system_animations,
            MotionPref::Full => false,
            MotionPref::Reduced => true,
        }
    }
}

fn reduced_id() -> egui::Id {
    egui::Id::unique("mdm_motion_reduced")
}

pub fn set_reduced(ctx: &egui::Context, reduced: bool) {
    ctx.data_mut(|d| d.insert_temp(reduced_id(), reduced));
}

pub fn is_reduced(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(reduced_id())).unwrap_or(false)
}

/// Eased 0..1 value following `on` over `duration` seconds.
pub fn toggle(ctx: &egui::Context, id: egui::Id, on: bool, duration: f32) -> f32 {
    let duration = if is_reduced(ctx) { 0.0 } else { duration };
    ctx.animate_bool_with_time_and_easing(id, on, duration, egui::emath::easing::cubic_out)
}

/// `target`, approached over `BASE` seconds after it changes.
pub fn animate_f32(ctx: &egui::Context, id: egui::Id, target: f32) -> f32 {
    let duration = if is_reduced(ctx) { 0.0 } else { timing::BASE };
    ctx.animate_value_with_time(id, target, duration)
}

#[derive(Clone, Copy)]
struct Appear {
    key: u64,
    start: f64,
    frame: u64,
}

/// Eased 0..1 progress that restarts when `key` changes, or when `id` was not
/// drawn in the previous frame. The app's very first frame is already complete.
pub fn appear(ctx: &egui::Context, id: egui::Id, key: impl Hash) -> f32 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    let key = hasher.finish();

    let now = ctx.input(|i| i.time);
    let frame = ctx.cumulative_frame_nr();
    let reduced = is_reduced(ctx);
    let duration = f64::from(timing::BASE);
    let previous = ctx.data(|d| d.get_temp::<Appear>(id));
    let start = match previous {
        Some(a) if a.key == key && frame.saturating_sub(a.frame) <= 1 => a.start,
        None if frame == 0 => now - duration,
        _ if reduced => now - duration,
        _ => now,
    };
    ctx.data_mut(|d| d.insert_temp(id, Appear { key, start, frame }));

    let linear = ((now - start) / duration).clamp(0.0, 1.0) as f32;
    if reduced || linear >= 1.0 {
        return 1.0;
    }
    ctx.request_repaint();
    egui::emath::easing::cubic_out(linear)
}

/// Shows `add` fading in and sliding up by a few points, driven by [`appear`].
/// Layout and hit testing are not moved.
pub fn appear_ui<R>(
    ui: &mut egui::Ui,
    id: egui::Id,
    key: impl Hash,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let progress = appear(ui.ctx(), id, key);
    ui.scope(|ui| {
        ui.multiply_opacity(progress);
        let offset = egui::vec2(0.0, (1.0 - progress) * APPEAR_OFFSET);
        ui.with_visual_transform(TSTransform::from_translation(offset), add)
            .inner
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame at `time`; returns the probed value and whether a repaint was asked.
    fn frame(ctx: &egui::Context, time: f64, probe: impl Fn(&egui::Context) -> f32) -> (f32, bool) {
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let mut value = 0.0;
        let mut output = ctx.run_ui(input, |ui| value = probe(ui.ctx()));
        // There is no renderer to hand the font texture to.
        output.textures_delta.clear();
        let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        (value, delay != std::time::Duration::MAX)
    }

    /// A context whose start-up repaints are over.
    fn settled() -> egui::Context {
        let ctx = egui::Context::default();
        for i in 0..4 {
            frame(&ctx, f64::from(i) * 0.1, |_| 0.0);
        }
        ctx
    }

    fn probe(key: u32) -> impl Fn(&egui::Context) -> f32 {
        move |ctx| appear(ctx, egui::Id::unique("t"), key)
    }

    #[test]
    fn appear_completes_restarts_on_key_change_and_then_goes_quiet() {
        let ctx = settled();
        assert_eq!(frame(&ctx, 1.0, probe(1)).0, 0.0);
        let (mid, repaint) = frame(&ctx, 1.05, probe(1));
        assert!(mid > 0.0 && mid < 1.0 && repaint);
        assert_eq!(frame(&ctx, 1.5, probe(1)).0, 1.0);
        frame(&ctx, 1.6, probe(1));
        assert_eq!(frame(&ctx, 1.7, probe(1)), (1.0, false));

        assert_eq!(frame(&ctx, 2.0, probe(2)).0, 0.0);
        assert_eq!(frame(&ctx, 2.5, probe(2)).0, 1.0);
    }

    #[test]
    fn appear_restarts_after_being_hidden() {
        let ctx = settled();
        frame(&ctx, 1.0, probe(1));
        frame(&ctx, 1.5, probe(1));
        frame(&ctx, 1.6, |_| 0.0);
        frame(&ctx, 1.7, |_| 0.0);
        assert_eq!(frame(&ctx, 1.8, probe(1)).0, 0.0);
    }

    #[test]
    fn first_frame_of_the_app_is_not_blank() {
        let ctx = egui::Context::default();
        assert_eq!(frame(&ctx, 0.0, probe(1)).0, 1.0);
        assert_eq!(frame(&ctx, 0.02, probe(1)).0, 1.0);
    }

    #[test]
    fn reduced_mode_is_immediate_and_quiet() {
        let ctx = settled();
        set_reduced(&ctx, true);
        let all = |key: u32, on: bool| {
            move |ctx: &egui::Context| {
                appear(ctx, egui::Id::unique("a"), key)
                    + toggle(ctx, egui::Id::unique("b"), on, timing::FAST)
                    + animate_f32(ctx, egui::Id::unique("c"), if on { 5.0 } else { 0.0 })
            }
        };
        assert_eq!(frame(&ctx, 1.0, all(1, false)).0, 1.0);
        frame(&ctx, 1.1, all(1, false));
        assert_eq!(frame(&ctx, 1.2, all(2, true)), (7.0, false));
    }

    #[test]
    fn toggle_and_value_animate_when_motion_is_on() {
        let ctx = settled();
        let both = |on: bool| {
            move |ctx: &egui::Context| {
                toggle(ctx, egui::Id::unique("b"), on, timing::BASE)
                    + animate_f32(ctx, egui::Id::unique("c"), if on { 5.0 } else { 0.0 })
            }
        };
        frame(&ctx, 1.0, both(false));
        let (mid, repaint) = frame(&ctx, 1.05, both(true));
        assert!(mid < 6.0 && repaint);
        for i in 0..40 {
            frame(&ctx, 1.1 + f64::from(i) * 0.05, both(true));
        }
        assert_eq!(frame(&ctx, 4.0, both(true)), (6.0, false));
    }

    #[test]
    fn preference_parses_and_follows_the_system() {
        assert_eq!(MotionPref::parse(" Reduced "), MotionPref::Reduced);
        assert_eq!(MotionPref::parse("nonsense"), MotionPref::System);
        assert!(MotionPref::System.is_reduced(false));
        assert!(!MotionPref::System.is_reduced(true));
        assert!(!MotionPref::Full.is_reduced(false));
    }
}
