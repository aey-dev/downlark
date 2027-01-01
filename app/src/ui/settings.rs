//! The settings page. One rule for saving: a valid change is written at once,
//! into the current settings and only into its own field; an invalid one is not
//! written and the reason stands under the box.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Margin, Rect, ScrollArea,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};
use egui_phosphor::regular as icons;

use super::motion::MotionPref;
use super::settings_model::{
    apply_text, range, reset_section, search, value_of, Field, Item, Problem, Section,
};
use super::theme::{
    bold_family, icon_family, icon_rich, medium_family, radius, semibold_family, space, text_size,
    AccentPreset, ThemeMode, ThemePalette,
};
use super::widgets::{
    card_frame, danger_button, number_stepper, page_header, primary_button, secondary_button,
    segmented_tabs, setting_row, toggle_switch_labelled,
};
use super::{format, MdmApp, NavSection, UiEvent};
use crate::engine::external::ToolKind;
use crate::engine::Settings;
use crate::i18n::t;

/// How long "Saved" stands, and how long a found row stays marked.
const SAVED_SECONDS: f32 = 2.0;
const HIGHLIGHT_SECONDS: f32 = 1.8;

/// Where the "Saved" mark goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Item(Item),
    Field(Field),
}

/// Text the user has typed and that is not in the settings yet.
#[derive(Debug, Default)]
pub struct Edit {
    pub text: String,
    pub error: Option<Problem>,
    /// The folder check this text is waiting for.
    checking: Option<u64>,
}

#[derive(Default)]
pub struct SettingsPage {
    pub section: Section,
    pub query: String,
    pub edits: BTreeMap<Field, Edit>,
    /// What Windows says about starting at sign-in, read on entering a page.
    pub autostart: bool,
    saved: Option<(Target, Instant)>,
    highlight: Option<(Item, Instant)>,
    scroll_to: Option<Item>,
    advanced: [bool; Section::ALL.len()],
    confirm_reset: Option<Section>,
    folder_job: u64,
    applied_language: String,
    /// The rows of the last frame.
    #[cfg(test)]
    pub drawn: Vec<Item>,
}

impl SettingsPage {
    pub fn new(s: &Settings) -> Self {
        Self {
            autostart: s.start_with_windows,
            applied_language: s.language.clone(),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub fn just_saved(&self, target: Target) -> bool {
        self.saved.is_some_and(|(saved, _)| saved == target)
    }

    /// Opens `item`'s section, unfolds it if needed and marks the row.
    pub fn go_to(&mut self, item: Item) {
        self.section = item.section();
        self.query.clear();
        if item.advanced() {
            self.advanced[self.section as usize] = true;
        }
        self.highlight = Some((item, Instant::now()));
        self.scroll_to = Some(item);
    }
}

impl MdmApp {
    /// Writes into the settings as they are now, with everything that follows
    /// from a change.
    pub(super) fn try_save_settings(
        &mut self,
        mutator: impl FnOnce(&mut Settings),
    ) -> Result<(), String> {
        let old = self.manager.settings.lock().clone();
        let mut next = old.clone();
        mutator(&mut next);
        let saved = self
            .manager
            .update_settings(next)
            .map_err(|e| e.to_string())?;
        self.clipboard_enabled
            .store(saved.clipboard_watch, Ordering::SeqCst);
        if saved.extra_chromium_ids != old.extra_chromium_ids {
            self.ext.host.renew_manifest(saved.extra_chromium_ids.clone());
        }
        self.apply_settings_to_ui(&saved);
        Ok(())
    }

    /// Brings what the window caches in line with `s`.
    pub(super) fn apply_settings_to_ui(&mut self, s: &Settings) {
        if s.language != self.settings_page.applied_language {
            self.settings_page.applied_language = s.language.clone();
            self.lang = crate::i18n::resolve_lang(&s.language);
        }
        self.speed_limit_index = format::speed_limit_index_for_bps(s.speed_limit_bps);
        let theme = ThemeMode::parse(&s.theme_mode);
        let accent = AccentPreset::parse(&s.accent_color);
        let motion = MotionPref::parse(&s.ui_motion);
        if theme != self.theme_mode
            || accent != self.accent_preset
            || motion != self.motion_pref
            || s.mica_enabled != self.mica_requested
        {
            self.theme_mode = theme;
            self.accent_preset = accent;
            self.motion_pref = motion;
            self.mica_requested = s.mica_enabled;
            self.needs_chrome_apply = true;
        }
    }

    /// A switch or a choice: saved at once.
    fn change_setting(&mut self, item: Item, mutator: impl FnOnce(&mut Settings)) {
        match self.try_save_settings(mutator) {
            Ok(()) => self.settings_page.saved = Some((Target::Item(item), Instant::now())),
            Err(err) => self.push_toast(super::widgets::ToastKind::Error, err),
        }
    }

    /// Saves what was typed for `field`, if it is valid.
    pub(super) fn commit_setting(&mut self, field: Field) {
        let Some(text) = self.settings_page.edits.get(&field).map(|e| e.text.clone()) else {
            return;
        };
        let current = self.manager.settings.lock().clone();
        let mut probe = current.clone();
        if let Err(problem) = apply_text(field, &text, &mut probe) {
            self.fail_edit(field, problem);
            return;
        }
        if value_of(field, &probe) == value_of(field, &current) {
            self.settings_page.edits.remove(&field);
            return;
        }
        if field == Field::DownloadDir {
            // The disk may be slow: ask it elsewhere.
            self.settings_page.folder_job += 1;
            let job = self.settings_page.folder_job;
            if let Some(edit) = self.settings_page.edits.get_mut(&field) {
                edit.checking = Some(job);
                edit.error = None;
            }
            let (dir, lang) = (probe.download_dir, self.lang);
            self.spawn_blocking_event(move || {
                let result = super::validate_download_dir(&dir, lang);
                UiEvent::DownloadDirChecked { job, dir, result }
            });
            return;
        }
        self.save_field(field, &text);
    }

    fn save_field(&mut self, field: Field, text: &str) {
        let saved = self.try_save_settings(|s| {
            // Checked by the caller against the same settings.
            let _ = apply_text(field, text, s);
        });
        match saved {
            Ok(()) => {
                self.settings_page.edits.remove(&field);
                self.settings_page.saved = Some((Target::Field(field), Instant::now()));
            }
            Err(err) => self.fail_edit(field, Problem::Other(err)),
        }
    }

    fn fail_edit(&mut self, field: Field, problem: Problem) {
        if let Some(edit) = self.settings_page.edits.get_mut(&field) {
            edit.error = Some(problem);
            edit.checking = None;
        }
    }

    /// The answer of a folder check; one the user has typed past is dropped.
    pub(super) fn download_dir_checked(
        &mut self,
        job: u64,
        dir: &str,
        result: Result<(), String>,
    ) {
        let field = Field::DownloadDir;
        let waiting = self.settings_page.edits.get(&field).and_then(|e| e.checking);
        if job != self.settings_page.folder_job || waiting != Some(job) {
            return;
        }
        match result {
            Ok(()) => self.save_field(field, dir),
            Err(err) => self.fail_edit(field, Problem::Other(err)),
        }
    }

    /// A value chosen in a dialog.
    pub(super) fn set_setting_text(&mut self, field: Field, text: String) {
        type_into(&mut self.settings_page, field, text);
        self.commit_setting(field);
    }

    /// Saves half-finished but valid boxes, for when they leave the screen.
    /// The proxy waits for its Apply button.
    pub(super) fn flush_setting_edits(&mut self) {
        let waiting: Vec<Field> = self
            .settings_page
            .edits
            .iter()
            .filter(|(field, e)| {
                **field != Field::Proxy && e.error.is_none() && e.checking.is_none()
            })
            .map(|(field, _)| *field)
            .collect();
        for field in waiting {
            self.commit_setting(field);
        }
    }

    fn reset_settings_section(&mut self, section: Section) {
        self.settings_page
            .edits
            .retain(|field, _| field.section() != Some(section));
        if let Err(err) = self.try_save_settings(|s| reset_section(section, s)) {
            self.push_toast(super::widgets::ToastKind::Error, err);
            return;
        }
        if section == Section::General && !self.ext.host.portable() {
            let on = self.manager.settings.lock().start_with_windows;
            self.ext.host.set_autostart(on);
            self.settings_page.autostart = on;
        }
    }
}

fn type_into(page: &mut SettingsPage, field: Field, text: String) {
    if field == Field::DownloadDir {
        page.folder_job += 1;
    }
    let edit = page.edits.entry(field).or_default();
    edit.text = text;
    edit.error = None;
    edit.checking = None;
}

pub fn show_settings(ui: &mut Ui, app: &mut MdmApp) {
    let p = app.palette;
    let lang = app.lang;
    #[cfg(test)]
    app.settings_page.drawn.clear();

    Frame::new()
        .fill(p.canvas)
        .inner_margin(Margin::symmetric(24, 14))
        .show(ui, |ui| {
            let query = &mut app.settings_page.query;
            page_header(
                ui,
                t(lang, "Ayarlar", "Settings"),
                Some(t(
                    lang,
                    "Değişiklikler hemen kaydedilir.",
                    "Changes are saved at once.",
                )),
                &p,
                |ui| {
                    let hint = t(lang, "Ayarlarda ara", "Search settings");
                    let field = ui.add(
                        egui::TextEdit::singleline(query)
                            .id_salt("mdm_settings_search")
                            .desired_width(200.0)
                            .hint_text(hint),
                    );
                    ui.ctx()
                        .accesskit_node_builder(field.id, |node| node.set_label(hint));
                },
            );
            ui.add_space(space::MD);

            let labels = Section::ALL.map(|s| s.label(lang));
            let mut active = app.settings_page.section as usize;
            if segmented_tabs(ui, &labels, &mut active, &p) {
                app.flush_setting_edits();
                app.settings_page.section = Section::ALL[active];
                app.settings_page.query.clear();
                app.settings_page.highlight = None;
            }
            ui.add_space(space::MD);

            ScrollArea::vertical()
                .id_salt(("mdm_settings_scroll", app.settings_page.section as usize))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(780.0));
                    ui.spacing_mut().item_spacing.y = space::MD;
                    if app.settings_page.query.trim().is_empty() {
                        section(ui, app, &p);
                    } else {
                        results(ui, app, &p);
                    }
                    ui.add_space(space::MD);
                });
        });

    confirm_reset(ui.ctx(), app, &p);
}

fn results(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    let found = search(&app.settings_page.query);
    if found.is_empty() {
        ui.label(
            egui::RichText::new(t(
                lang,
                "Eşleşen ayar yok. Daha kısa bir sözcük deneyin.",
                "No setting matches. Try a shorter word.",
            ))
            .size(text_size::BODY)
            .color(p.text_secondary),
        );
        return;
    }
    let mut chosen = None;
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::XS;
        for item in found {
            let label = format!("{}  ·  {}", item.title(lang), item.section().label(lang));
            let button = egui::Button::new(
                egui::RichText::new(label)
                    .font(FontId::new(text_size::BODY, medium_family()))
                    .color(p.text_primary),
            )
            .frame_when_inactive(false)
            .wrap()
            .min_size(Vec2::new(ui.available_width(), 30.0));
            if ui.add(button).clicked() {
                chosen = Some(item);
            }
        }
    });
    if let Some(item) = chosen {
        app.settings_page.go_to(item);
        ui.ctx().request_repaint();
    }
}

fn section(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let s = app.manager.settings.lock().clone();
    match app.settings_page.section {
        Section::General => general(ui, app, &s, p),
        Section::Downloads => downloads(ui, app, &s, p),
        Section::Network => network(ui, app, &s, p),
        Section::Appearance => appearance(ui, app, p),
        Section::Tools => tools(ui, app, p),
        Section::Data => data(ui, app, p),
        Section::About => about(ui, app, p),
    }
    let current = app.settings_page.section;
    if current.resettable()
        && secondary_button(
            ui,
            Some(icons::ARROW_COUNTER_CLOCKWISE),
            t(
                app.lang,
                "Bu bölümü varsayılana döndür",
                "Reset this section to defaults",
            ),
            p,
        )
        .clicked()
    {
        app.settings_page.confirm_reset = Some(current);
    }
}

fn confirm_reset(ctx: &egui::Context, app: &mut MdmApp, p: &ThemePalette) {
    let Some(section) = app.settings_page.confirm_reset else {
        return;
    };
    let lang = app.lang;
    let name = section.label(lang);
    let mut answer = None;
    let id = egui::Id::unique("mdm_reset_section");
    let frameless = egui::Modal::new(id).backdrop_color(p.backdrop);
    let modal = super::modals::show_modal(ctx, id, frameless, p, |ui| {
            ui.set_width(380.0);
            ui.spacing_mut().item_spacing.y = space::MD;
            let title = if lang.is_en() {
                format!("Reset \"{name}\" to defaults?")
            } else {
                format!("\"{name}\" bölümü varsayılana dönsün mü?")
            };
            ui.label(
                egui::RichText::new(title)
                    .font(FontId::new(text_size::SECTION, bold_family()))
                    .color(p.text_primary),
            );
            ui.label(
                egui::RichText::new(t(
                    lang,
                    "Yalnız bu bölümün ayarları değişir. Kategorilere, öğrenilen sunucu limitlerine, indirme listesine ve indirme klasörüne dokunulmaz.",
                    "Only the settings of this section change. Categories, learned server limits, the download list and the download folder are left alone.",
                ))
                .size(text_size::LABEL)
                .color(p.text_secondary),
            );
            ui.horizontal(|ui| {
                if danger_button(ui, None, t(lang, "Varsayılana döndür", "Reset"), p).clicked() {
                    answer = Some(true);
                }
                if secondary_button(ui, None, t(lang, "Vazgeç", "Cancel"), p).clicked() {
                    answer = Some(false);
                }
            });
    });
    if modal.should_close() {
        answer.get_or_insert(false);
    }
    if let Some(yes) = answer {
        app.settings_page.confirm_reset = None;
        if yes {
            app.reset_settings_section(section);
        }
        ctx.request_repaint();
    }
}

fn card(ui: &mut Ui, p: &ThemePalette, body: impl FnOnce(&mut Ui)) {
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::SM;
        body(ui);
    });
}

/// One setting: can be found by search and shows when it was saved.
fn row(
    ui: &mut Ui,
    app: &mut MdmApp,
    p: &ThemePalette,
    item: Item,
    body: impl FnOnce(&mut Ui, &mut MdmApp),
) {
    #[cfg(test)]
    app.settings_page.drawn.push(item);
    let backdrop = ui.painter().add(egui::Shape::Noop);
    let rect = ui
        .vertical(|ui| {
            ui.set_width(ui.available_width());
            body(ui, app);
        })
        .response
        .rect;
    if let Some((found, since)) = app.settings_page.highlight {
        if found == item {
            let left = HIGHLIGHT_SECONDS - since.elapsed().as_secs_f32();
            if left > 0.0 {
                ui.painter().set(
                    backdrop,
                    egui::Shape::rect_filled(
                        rect.expand2(Vec2::new(8.0, 4.0)),
                        CornerRadius::same(radius::SM),
                        p.accent_soft,
                    ),
                );
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f32(left));
            } else {
                app.settings_page.highlight = None;
            }
        }
    }
    if app.settings_page.scroll_to == Some(item) {
        app.settings_page.scroll_to = None;
        ui.scroll_to_rect(rect, Some(Align::Center));
    }
    saved_mark(ui, app, Target::Item(item), rect, p);
}

/// A short "Saved" under the right end of `rect`; costs one late repaint.
fn saved_mark(ui: &mut Ui, app: &MdmApp, target: Target, rect: Rect, p: &ThemePalette) {
    let Some((saved, at)) = app.settings_page.saved else {
        return;
    };
    let left = SAVED_SECONDS - at.elapsed().as_secs_f32();
    if saved != target || left <= 0.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::default();
    let font = |family| egui::TextFormat {
        font_id: FontId::new(text_size::CAPTION, family),
        color: p.success,
        ..Default::default()
    };
    job.append(icons::CHECK, 0.0, font(icon_family()));
    let saved = t(app.lang, "Kaydedildi", "Saved");
    job.append(saved, space::XS, font(medium_family()));
    let galley = ui.painter().layout_job(job);
    let at = Rect::from_min_size(
        egui::pos2(rect.right() - galley.size().x, rect.bottom() - 4.0),
        galley.size(),
    );
    ui.painter()
        .rect_filled(at.expand(2.0), CornerRadius::same(radius::SM), p.surface);
    ui.painter().galley(at.min, galley, p.success);
    ui.ctx()
        .request_repaint_after(Duration::from_secs_f32(left));
}

fn heading(ui: &mut Ui, item: Item, app: &MdmApp, p: &ThemePalette) {
    ui.spacing_mut().item_spacing.y = 1.0;
    ui.label(
        egui::RichText::new(item.title(app.lang))
            .font(FontId::new(text_size::BODY, semibold_family()))
            .color(p.text_primary),
    );
    ui.add(
        egui::Label::new(
            egui::RichText::new(item.description(app.lang))
                .size(text_size::SMALL)
                .color(p.text_secondary),
        )
        .wrap(),
    );
    ui.add_space(space::XS);
}

fn error_text(ui: &mut Ui, text: &str, p: &ThemePalette) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        ui.label(icon_rich(icons::WARNING_CIRCLE, text_size::SMALL, p.danger));
        ui.add(
            egui::Label::new(
                egui::RichText::new(text)
                    .size(text_size::SMALL)
                    .color(p.danger),
            )
            .wrap(),
        );
    });
}

/// A box saved on Enter or on leaving it, with its problem under it. `browse`
/// puts a button beside it and reports the click.
pub(super) fn text_field(
    ui: &mut Ui,
    app: &mut MdmApp,
    field: Field,
    name: &str,
    hint: &str,
    browse: Option<&str>,
    p: &ThemePalette,
) -> bool {
    let edit = app.settings_page.edits.get(&field);
    let mut text = match edit {
        Some(e) => e.text.clone(),
        None => value_of(field, &app.manager.settings.lock()),
    };
    let mut browsed = false;
    let response = ui
        .horizontal(|ui| {
            // The button's width, measured the last time it was drawn.
            let id = ui.make_persistent_id(("mdm_browse", field as u8));
            let reserve = match browse {
                Some(_) => {
                    ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(110.0)
                        + ui.spacing().item_spacing.x
                }
                None => 0.0,
            };
            let width = (ui.available_width() - reserve).max(140.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .id_salt(("mdm_field", field as u8))
                    .desired_width(width)
                    .hint_text(hint),
            );
            ui.ctx()
                .accesskit_node_builder(response.id, |node| node.set_label(name));
            if let Some(label) = browse {
                let button = secondary_button(ui, Some(icons::FOLDER_OPEN), label, p);
                browsed = button.clicked();
                ui.data_mut(|d| d.insert_temp(id, button.rect.width()));
            }
            response
        })
        .inner;

    if response.changed() {
        type_into(&mut app.settings_page, field, text);
    }
    if response.lost_focus() {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            app.settings_page.edits.remove(&field);
        } else if field != Field::Proxy {
            app.commit_setting(field);
        }
    }
    saved_mark(ui, app, Target::Field(field), response.rect, p);
    if let Some(edit) = app.settings_page.edits.get(&field) {
        if edit.checking.is_some() {
            ui.label(
                egui::RichText::new(t(app.lang, "Klasör denetleniyor…", "Checking the folder…"))
                    .size(text_size::SMALL)
                    .color(p.text_secondary),
            );
        }
        if let Some(problem) = &edit.error {
            error_text(ui, &problem.message(app.lang), p);
        }
    }
    browsed
}

/// A title with a number stepper, saved like any other setting.
pub(super) fn number_field(
    ui: &mut Ui,
    app: &mut MdmApp,
    field: Field,
    title: &str,
    description: Option<&str>,
    (step, suffix): (u64, &str),
    p: &ThemePalette,
) {
    let current = value_of(field, &app.manager.settings.lock())
        .parse()
        .unwrap_or(0);
    let edit = app.settings_page.edits.get(&field);
    let before = edit.map(|e| e.text.clone());
    let mut pending = before.clone();
    let (response, commit) = setting_row(ui, title, description, p, |ui| {
        number_stepper(
            ui,
            ("mdm_number", field as u8),
            title,
            current,
            &mut pending,
            range(field).0..=range(field).1,
            step,
            suffix,
            p,
        )
    });
    if let Some(text) = commit {
        type_into(&mut app.settings_page, field, text);
        app.commit_setting(field);
    } else if pending != before {
        match pending {
            Some(text) => type_into(&mut app.settings_page, field, text),
            None => {
                app.settings_page.edits.remove(&field);
            }
        }
    }
    saved_mark(ui, app, Target::Field(field), response.rect, p);
    if let Some(problem) = app
        .settings_page
        .edits
        .get(&field)
        .and_then(|e| e.error.as_ref())
    {
        error_text(ui, &problem.message(app.lang), p);
    }
}

fn number_row(
    ui: &mut Ui,
    app: &mut MdmApp,
    p: &ThemePalette,
    item: Item,
    field: Field,
    unit: (u64, &str),
) {
    row(ui, app, p, item, |ui, app| {
        let lang = app.lang;
        number_field(
            ui,
            app,
            field,
            item.title(lang),
            Some(item.description(lang)),
            unit,
            p,
        );
    });
}

/// A switch; returns the new value when it was flipped.
fn switch_row(
    ui: &mut Ui,
    app: &mut MdmApp,
    p: &ThemePalette,
    item: Item,
    mut value: bool,
) -> Option<bool> {
    let mut flipped = None;
    row(ui, app, p, item, |ui, app| {
        let lang = app.lang;
        if toggle_row(ui, item.title(lang), item.description(lang), &mut value, p) {
            flipped = Some(value);
        }
    });
    flipped
}

/// A drop-down of stored values and their labels.
fn choice_row(
    ui: &mut Ui,
    app: &mut MdmApp,
    p: &ThemePalette,
    item: Item,
    current: &str,
    choices: &[(&'static str, &str)],
) -> Option<&'static str> {
    let mut chosen = None;
    row(ui, app, p, item, |ui, app| {
        let lang = app.lang;
        let shown = choices.iter().find(|c| c.0 == current).unwrap_or(&choices[0]).1;
        setting_row(ui, item.title(lang), Some(item.description(lang)), p, |ui| {
            let combo = egui::ComboBox::from_id_salt(("mdm_choice", item as u8))
                .selected_text(shown)
                .width(190.0)
                .show_ui(ui, |ui| {
                    for (value, label) in choices {
                        if ui.selectable_label(*value == current, *label).clicked() {
                            chosen = Some(*value);
                        }
                    }
                });
            ui.ctx().accesskit_node_builder(combo.response.id, |node| {
                node.set_label(item.title(lang))
            });
        });
    });
    chosen.filter(|v| *v != current)
}

fn path_row(
    ui: &mut Ui,
    app: &mut MdmApp,
    p: &ThemePalette,
    item: Item,
    field: Field,
    hint: &str,
    browse: Option<&str>,
) -> bool {
    let mut browsed = false;
    row(ui, app, p, item, |ui, app| {
        heading(ui, item, app, p);
        let name = item.title(app.lang);
        browsed = text_field(ui, app, field, name, hint, browse, p);
    });
    browsed
}

/// The closed block for settings few people need.
fn advanced(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette, body: impl FnOnce(&mut Ui, &mut MdmApp)) {
    let index = app.settings_page.section as usize;
    let open = app.settings_page.advanced[index];
    let caret = if open {
        icons::CARET_DOWN
    } else {
        icons::CARET_RIGHT
    };
    if secondary_button(ui, Some(caret), t(app.lang, "Gelişmiş", "Advanced"), p).clicked() {
        app.flush_setting_edits();
        app.settings_page.advanced[index] = !open;
        ui.ctx().request_repaint();
    }
    if open {
        card(ui, p, |ui| body(ui, app));
    }
}

fn general(ui: &mut Ui, app: &mut MdmApp, s: &Settings, p: &ThemePalette) {
    let lang = app.lang;
    card(ui, p, |ui| {
        let languages = [
            ("system", t(lang, "Sistem", "System")),
            ("tr", "Türkçe"),
            ("en", "English"),
        ];
        if let Some(v) = choice_row(ui, app, p, Item::Language, &s.language, &languages) {
            app.change_setting(Item::Language, |s| s.language = v.into());
        }
        row_divider(ui, p);
        let portable = app.ext.host.portable();
        let on = if portable {
            s.start_with_windows
        } else {
            app.settings_page.autostart
        };
        if let Some(v) = switch_row(ui, app, p, Item::Autostart, on) {
            // A portable copy never writes to the registry.
            if !portable {
                app.ext.host.set_autostart(v);
                app.settings_page.autostart = v;
            }
            app.change_setting(Item::Autostart, |s| s.start_with_windows = v);
        }
        row_divider(ui, p);
        if let Some(v) = switch_row(ui, app, p, Item::Clipboard, s.clipboard_watch) {
            app.change_setting(Item::Clipboard, |s| s.clipboard_watch = v);
        }
        row_divider(ui, p);
        if let Some(v) = switch_row(ui, app, p, Item::Notify, s.notify_on_complete) {
            app.change_setting(Item::Notify, |s| s.notify_on_complete = v);
        }
        row_divider(ui, p);
        if let Some(v) = switch_row(ui, app, p, Item::KeepAwake, s.keep_awake) {
            app.change_setting(Item::KeepAwake, |s| s.keep_awake = v);
        }
    });
}

fn downloads(ui: &mut Ui, app: &mut MdmApp, s: &Settings, p: &ThemePalette) {
    let lang = app.lang;
    card(ui, p, |ui| {
        let browse = t(lang, "Klasör seç", "Choose folder");
        if path_row(
            ui,
            app,
            p,
            Item::Folder,
            Field::DownloadDir,
            "",
            Some(browse),
        ) {
            app.pick_download_folder();
        }
        row_divider(ui, p);
        number_row(ui, app, p, Item::Connections, Field::Connections, (1, ""));
        row_divider(ui, p);
        number_row(ui, app, p, Item::MaxConcurrent, Field::MaxConcurrent, (1, ""));
        row_divider(ui, p);
        let strategies = [
            ("rename", t(lang, "Yeni ad ver (1)", "Rename (1)")),
            ("overwrite", t(lang, "Üzerine yaz", "Overwrite")),
            ("skip", t(lang, "Atla", "Skip")),
        ];
        let current = &s.duplicate_strategy;
        if let Some(v) = choice_row(ui, app, p, Item::Duplicate, current, &strategies) {
            app.change_setting(Item::Duplicate, |s| s.duplicate_strategy = v.into());
        }
        row_divider(ui, p);
        if let Some(v) = switch_row(ui, app, p, Item::ServerDate, s.apply_server_timestamp) {
            app.change_setting(Item::ServerDate, |s| s.apply_server_timestamp = v);
        }
        row_divider(ui, p);
        if let Some(v) = switch_row(ui, app, p, Item::Defender, s.defender_scan_on_complete) {
            app.change_setting(Item::Defender, |s| s.defender_scan_on_complete = v);
        }
        row_divider(ui, p);
        let hint = t(lang, "İsteğe bağlı", "Optional");
        path_row(
            ui,
            app,
            p,
            Item::PostCommand,
            Field::PostCommand,
            hint,
            None,
        );
    });
    card(ui, p, |ui| {
        row(ui, app, p, Item::Categories, |ui, app| {
            categories(ui, app, &s.download_dir, p);
        });
    });
}

fn categories(ui: &mut Ui, app: &mut MdmApp, download_dir: &str, p: &ThemePalette) {
    let lang = app.lang;
    heading(ui, Item::Categories, app, p);
    if primary_button(
        ui,
        Some(icons::PLUS),
        t(lang, "Yeni Kategori", "New Category"),
        p,
    )
    .clicked()
    {
        app.category_modal.editing_id = None;
        app.category_modal.name.clear();
        app.category_modal.folder = download_dir.to_string();
        app.category_modal.extensions.clear();
        app.category_modal.url_patterns.clear();
        app.category_modal.open = true;
    }
    ui.add_space(space::SM);

    let cats = app.categories.clone();
    if cats.is_empty() {
        ui.label(
            egui::RichText::new(t(
                lang,
                "Henüz kategori tanımlanmamış.",
                "No categories configured yet.",
            ))
            .size(12.0)
            .color(p.text_muted),
        );
        return;
    }

    let mut save_cat: Option<crate::engine::persist::CategoryRecord> = None;
    let mut del_cat_id: Option<String> = None;
    let mut pick_cat_id: Option<String> = None;

    for c in cats {
        let draft = app
            .category_drafts
            .entry(c.id.clone())
            .or_insert_with(|| super::CategoryDraft {
                name: c.name.clone(),
                folder: c.folder.clone(),
                extensions: c.extensions.clone(),
                url_patterns: c.url_patterns.clone(),
            });
        let display_name = crate::i18n::category_display_name(lang, &c.id, &c.name);
        let changed = draft.folder != c.folder
            || draft.extensions != c.extensions
            || draft.url_patterns != c.url_patterns
            || draft.name != c.name;

        Frame::new()
            .fill(p.surface_subtle)
            .stroke(Stroke::new(1.0, if changed { p.accent } else { p.border }))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.label(icon_rich(icons::TAG, 14.0, p.accent));
                    ui.label(
                        egui::RichText::new(&display_name)
                            .font(FontId::new(13.0, semibold_family()))
                            .color(p.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if secondary_button(ui, Some(icons::TRASH), t(lang, "Sil", "Delete"), p)
                            .clicked()
                        {
                            del_cat_id = Some(c.id.clone());
                        }
                        if changed
                            && primary_button(
                                ui,
                                Some(icons::CHECK),
                                t(lang, "Kaydet", "Save"),
                                p,
                            )
                            .clicked()
                        {
                            save_cat = Some(crate::engine::persist::CategoryRecord {
                                id: c.id.clone(),
                                name: draft.name.trim().to_string(),
                                folder: draft.folder.trim().to_string(),
                                extensions: draft.extensions.trim().to_string(),
                                url_patterns: draft.url_patterns.trim().to_string(),
                                priority: c.priority,
                            });
                        }
                    });
                });

                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(t(lang, "Klasör:", "Folder:"))
                            .size(11.5)
                            .color(p.text_secondary),
                    );
                    let w = (ui.available_width() - 96.0).max(140.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.folder)
                            .desired_width(w)
                            .hint_text(t(lang, "Varsayılan klasörü kullan", "Use default folder")),
                    );
                    if secondary_button(ui, Some(icons::FOLDER), t(lang, "Seç", "Browse"), p)
                        .clicked()
                    {
                        pick_cat_id = Some(c.id.clone());
                    }
                });
                if !draft.folder.trim().is_empty() && !Path::new(draft.folder.trim()).is_absolute() {
                    let resolved =
                        crate::engine::queue::resolve_folder_against(download_dir, &draft.folder);
                    ui.label(
                        egui::RichText::new(format!("→ {resolved}"))
                            .size(11.0)
                            .color(p.text_muted),
                    );
                }

                ui.columns(2, |cols| {
                    cols[0].horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(t(lang, "Uzantılar:", "Extensions:"))
                                .size(11.5)
                                .color(p.text_secondary),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.extensions)
                                .desired_width(f32::INFINITY)
                                .hint_text("mp4, mkv, webm"),
                        );
                    });
                    cols[1].horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(t(lang, "URL deseni:", "URL pattern:"))
                                .size(11.5)
                                .color(p.text_secondary),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.url_patterns)
                                .desired_width(f32::INFINITY)
                                .hint_text("youtube.com"),
                        );
                    });
                });
            });
        ui.add_space(4.0);
    }

    if let Some(cid) = pick_cat_id {
        app.pick_category_folder(cid);
    }
    if let Some(cid) = del_cat_id {
        app.category_drafts.remove(&cid);
        app.delete_category(&cid);
    }
    if let Some(rec) = save_cat {
        match app.manager.save_category(&rec) {
            Ok(()) => {
                app.category_drafts.remove(&rec.id);
                app.reload_management_lists();
                app.push_toast(
                    super::widgets::ToastKind::Success,
                    t(lang, "Kategori klasörü kaydedildi.", "Category folder saved."),
                );
            }
            Err(err) => app.push_toast(super::widgets::ToastKind::Error, err.to_string()),
        }
    }
}

fn network(ui: &mut Ui, app: &mut MdmApp, s: &Settings, p: &ThemePalette) {
    let lang = app.lang;
    card(ui, p, |ui| {
        number_row(ui, app, p, Item::SpeedLimit, Field::SpeedLimit, (128, "KB/s"));
        if s.speed_limit_bps > 0 && s.speed_limit_mode == "off" {
            ui.label(
                egui::RichText::new(t(
                    lang,
                    "Sınır şu an uygulanmıyor; aşağıdan ne zaman geçerli olacağını seçin.",
                    "The limit is not applied now; choose below when it should be.",
                ))
                .size(text_size::SMALL)
                .color(p.warning),
            );
        }
        row_divider(ui, p);
        let modes = [
            ("off", t(lang, "Kapalı", "Off")),
            ("always", t(lang, "Her zaman", "Always")),
            ("when_busy", t(lang, "Bilgisayar meşgulken", "While the PC is busy")),
        ];
        let current = &s.speed_limit_mode;
        if let Some(v) = choice_row(ui, app, p, Item::SpeedMode, current, &modes) {
            app.change_setting(Item::SpeedMode, |s| s.speed_limit_mode = v.into());
        }
        row_divider(ui, p);
        row(ui, app, p, Item::Proxy, |ui, app| {
            heading(ui, Item::Proxy, app, p);
            let hint = t(lang, "Windows ayarı", "Windows setting");
            text_field(ui, app, Field::Proxy, Item::Proxy.title(lang), hint, None, p);
            if app.settings_page.edits.contains_key(&Field::Proxy) {
                ui.horizontal(|ui| {
                    if primary_button(ui, Some(icons::CHECK), t(lang, "Uygula", "Apply"), p)
                        .clicked()
                    {
                        app.commit_setting(Field::Proxy);
                    }
                    if secondary_button(ui, None, t(lang, "Geri al", "Revert"), p).clicked() {
                        app.settings_page.edits.remove(&Field::Proxy);
                    }
                });
            }
        });
        row_divider(ui, p);
        row(ui, app, p, Item::HostLimits, |ui, app| host_limits(ui, app, p));
    });
    advanced(ui, app, p, |ui, app| {
        if let Some(v) = switch_row(ui, app, p, Item::Http1, s.http1_only) {
            app.change_setting(Item::Http1, |s| s.http1_only = v);
        }
        row_divider(ui, p);
        let seconds = t(lang, "sn", "s");
        number_row(ui, app, p, Item::Timeout, Field::Timeout, (5, seconds));
        row_divider(ui, p);
        number_row(ui, app, p, Item::Memory, Field::Memory, (4, "MB"));
        row_divider(ui, p);
        let hint = t(lang, "Varsayılan tarayıcı başlığı", "Default browser header");
        path_row(ui, app, p, Item::UserAgent, Field::UserAgent, hint, None);
    });
}

fn host_limits(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    heading(ui, Item::HostLimits, app, p);
    if app.host_limits_list.is_empty() {
        ui.label(
            egui::RichText::new(t(lang, "Kayıtlı limit yok.", "No throttled hosts recorded."))
                .size(12.0)
                .color(p.text_muted),
        );
        return;
    }
    for hl in app.host_limits_list.clone() {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("{} · max {}", hl.host, hl.max_connections))
                    .size(12.0)
                    .color(p.text_primary),
            );
            if secondary_button(ui, None, t(lang, "Sıfırla", "Reset"), p).clicked() {
                let _ = app.manager.reset_host_limit(&hl.host);
                app.refresh_diagnostics_async();
            }
        });
    }
    if secondary_button(
        ui,
        Some(icons::TRASH),
        t(lang, "Tümünü sıfırla", "Reset all"),
        p,
    )
    .clicked()
    {
        let _ = app.manager.reset_all_host_limits();
        app.host_limits_list.clear();
    }
}

fn appearance(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    card(ui, p, |ui| {
        row(ui, app, p, Item::Theme, |ui, app| {
            heading(ui, Item::Theme, app, p);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for mode in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
                    if theme_card(ui, mode, app.theme_mode == mode, app.lang, p) {
                        app.set_theme_mode(mode);
                        app.settings_page.saved = Some((Target::Item(Item::Theme), Instant::now()));
                    }
                }
            });
        });
    });
    card(ui, p, |ui| {
        row(ui, app, p, Item::Accent, |ui, app| {
            heading(ui, Item::Accent, app, p);
            accents(ui, app, p);
        });
    });
    card(ui, p, |ui| {
        row(ui, app, p, Item::Motion, |ui, app| {
            let prefs = [MotionPref::System, MotionPref::Full, MotionPref::Reduced];
            let labels = prefs.map(|pref| pref.label_lang(lang));
            let mut active = prefs
                .iter()
                .position(|&m| m == app.motion_pref)
                .unwrap_or(0);
            heading(ui, Item::Motion, app, p);
            if segmented_tabs(ui, &labels, &mut active, p) {
                app.set_motion_pref(prefs[active]);
                app.settings_page.saved = Some((Target::Item(Item::Motion), Instant::now()));
            }
        });
    });
    card(ui, p, |ui| {
        let on = app.mica_requested;
        if let Some(v) = switch_row(ui, app, p, Item::Mica, on) {
            app.set_mica_enabled(v);
            app.settings_page.saved = Some((Target::Item(Item::Mica), Instant::now()));
        }
        if app.mica_requested && !app.mica_active {
            ui.label(
                egui::RichText::new(t(
                    lang,
                    "Bu Windows sürümü desteklemiyor; düz arka plan kullanılıyor.",
                    "This Windows version does not support it; a solid background is used.",
                ))
                .size(text_size::SMALL)
                .color(p.text_muted),
            );
        }
    });
}

fn accents(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        for preset in AccentPreset::ALL {
            let selected = app.accent_preset == preset;
            let swatch = preset.swatch(p.dark);
            let size = Vec2::new(112.0, 40.0);
            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
            resp.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::RadioButton,
                    true,
                    selected,
                    preset.label_lang(app.lang),
                )
            });
            let bg = if selected || resp.hovered() {
                p.surface_hover
            } else {
                p.surface_subtle
            };
            let stroke = if selected || resp.has_focus() {
                Stroke::new(1.5, p.border_strong)
            } else {
                Stroke::new(1.0, p.border)
            };
            ui.painter()
                .rect(rect, CornerRadius::same(10), bg, stroke, StrokeKind::Inside);
            let dot_center = egui::pos2(rect.left() + 20.0, rect.center().y);
            ui.painter().circle_filled(dot_center, 9.0, swatch);
            if selected {
                ui.painter().text(
                    dot_center,
                    Align2::CENTER_CENTER,
                    icons::CHECK,
                    FontId::new(10.0, icon_family()),
                    preset.on_solid(),
                );
            }
            ui.painter().text(
                egui::pos2(rect.left() + 36.0, rect.center().y),
                Align2::LEFT_CENTER,
                preset.label_lang(app.lang),
                FontId::new(12.5, semibold_family()),
                p.text_primary,
            );
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                app.set_accent_preset(preset);
                app.settings_page.saved = Some((Target::Item(Item::Accent), Instant::now()));
            }
        }
    });
}

fn tools(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    card(ui, p, |ui| {
        row(ui, app, p, Item::ToolStatus, |ui, app| tool_status(ui, app, p));
    });
    advanced(ui, app, p, |ui, app| {
        let hint = t(lang, "Otomatik algıla", "Auto-detect");
        let browse = Some(t(lang, "Seç", "Browse"));
        if path_row(ui, app, p, Item::FfmpegPath, Field::Ffmpeg, hint, browse) {
            app.pick_tool_exe(true);
        }
        row_divider(ui, p);
        if path_row(ui, app, p, Item::YtdlpPath, Field::Ytdlp, hint, browse) {
            app.pick_tool_exe(false);
        }
        row_divider(ui, p);
        if path_row(ui, app, p, Item::DenoPath, Field::Deno, hint, browse) {
            app.pick_deno_exe();
        }
    });
}

fn tool_status(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    heading(ui, Item::ToolStatus, app, p);
    ui.horizontal_wrapped(|ui| {
        if secondary_button(
            ui,
            Some(icons::ARROWS_CLOCKWISE),
            t(lang, "Tara", "Scan"),
            p,
        )
        .clicked()
        {
            app.refresh_diagnostics_async();
        }
        let any_missing = ["yt-dlp", "ffmpeg", "deno"].iter().any(|name| {
            !app.tools_status
                .iter()
                .any(|(n, info)| n == name && info.is_some())
        });
        if any_missing
            && primary_button(
                ui,
                Some(icons::DOWNLOAD_SIMPLE),
                t(lang, "Tümünü Kur", "Install All"),
                p,
            )
            .clicked()
        {
            app.install_all_missing_tools_async();
        }
    });
    ui.add_space(space::XS);
    ui.add(
        egui::Label::new(
            egui::RichText::new(t(
                lang,
                "Normal dosya indirmeleri için gerekmez; video siteleri içindir.",
                "Not needed for regular files; they are for video sites.",
            ))
            .size(text_size::SMALL)
            .color(p.text_secondary),
        )
        .wrap(),
    );
    ui.add_space(space::SM);

    let tool_defs = [
        (
            "yt-dlp",
            ToolKind::YtDlp,
            t(
                lang,
                "Video sitelerinden kalite seçerek indirir.",
                "Downloads from video sites with a quality choice.",
            ),
        ),
        (
            "ffmpeg",
            ToolKind::Ffmpeg,
            t(
                lang,
                "Ayrı inen video ve sesi kayıpsız birleştirir.",
                "Merges separate video and audio without loss.",
            ),
        ),
        (
            "deno",
            ToolKind::Deno,
            t(
                lang,
                "yt-dlp'nin YouTube için kullandığı yardımcı.",
                "Helper yt-dlp uses for YouTube.",
            ),
        ),
    ];

    for (name, kind, desc) in tool_defs {
        let info_opt = app
            .tools_status
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, i)| i.clone());
        let progress_opt = app.tool_install_progress.get(name).cloned();

        Frame::new()
            .fill(p.surface_subtle)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 130.0).max(160.0));
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(name)
                                    .font(FontId::new(13.0, semibold_family()))
                                    .color(p.text_primary),
                            );
                            let (badge, color) = match &info_opt {
                                Some(info) => (
                                    format!(
                                        "{} ({})",
                                        t(lang, "Kurulu", "Installed"),
                                        info.version.as_deref().unwrap_or("ok")
                                    ),
                                    p.success,
                                ),
                                None => (
                                    t(lang, "Kurulu değil", "Not installed").to_string(),
                                    p.text_muted,
                                ),
                            };
                            ui.label(egui::RichText::new(badge).size(11.0).color(color));
                        });
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(desc)
                                    .size(11.5)
                                    .color(p.text_secondary),
                            )
                            .wrap(),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if let Some((pct, ref label)) = progress_opt {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{}% · {label}",
                                    (pct * 100.0).round() as i32
                                ))
                                .size(11.0)
                                .color(p.accent),
                            );
                        } else {
                            let text = if info_opt.is_some() {
                                t(lang, "Güncelle", "Update")
                            } else {
                                t(lang, "Kur", "Install")
                            };
                            if secondary_button(ui, Some(icons::DOWNLOAD_SIMPLE), text, p).clicked()
                            {
                                app.install_tool_async(kind);
                            }
                        }
                    });
                });
                if let Some((pct, _)) = progress_opt {
                    ui.add_space(4.0);
                    ui.add(egui::ProgressBar::new(pct).desired_height(5.0));
                }
            });
        ui.add_space(4.0);
    }
}

/// A title and description with one button.
fn action_row(
    ui: &mut Ui,
    app: &mut MdmApp,
    p: &ThemePalette,
    item: Item,
    (icon, label): (&str, &str),
) -> bool {
    let mut clicked = false;
    row(ui, app, p, item, |ui, app| {
        let lang = app.lang;
        setting_row(ui, item.title(lang), Some(item.description(lang)), p, |ui| {
            clicked = secondary_button(ui, Some(icon), label, p).clicked();
        });
    });
    clicked
}

fn data(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    card(ui, p, |ui| {
        let export = (icons::ARROW_UP, t(lang, "Dışa aktar", "Export"));
        if action_row(ui, app, p, Item::Export, export) {
            app.export_list();
        }
        row_divider(ui, p);
        let import = (icons::ARROW_DOWN, t(lang, "İçe aktar", "Import"));
        if action_row(ui, app, p, Item::Import, import) {
            app.import_list();
        }
        row_divider(ui, p);
        let clean = (icons::BROOM, t(lang, "Temizle", "Clean up"));
        if action_row(ui, app, p, Item::RemoveMissing, clean) {
            app.remove_missing_files();
        }
        row_divider(ui, p);
        let optimize = (icons::DATABASE, t(lang, "Optimize et", "Optimize"));
        if action_row(ui, app, p, Item::Optimize, optimize) {
            let manager = app.manager.clone();
            app.spawn_blocking_event(move || match manager.maintain_db() {
                Ok(res) => UiEvent::Toast(super::widgets::ToastKind::Success, format!("DB: {res}")),
                Err(err) => UiEvent::Toast(super::widgets::ToastKind::Error, err.to_string()),
            });
        }
        row_divider(ui, p);
        let open = (icons::FOLDER_OPEN, t(lang, "Veri klasörünü aç", "Open data folder"));
        if action_row(ui, app, p, Item::DataFolder, open) {
            app.ext.host.open_folder(&crate::data_dir());
        }
    });
    card(ui, p, |ui| {
        row(ui, app, p, Item::Log, |ui, app| diagnostics_log(ui, app, p));
    });
}

fn diagnostics_log(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    let logs = crate::platform::recent_logs();
    let line = |e: &crate::platform::LogEntry| {
        format!(
            "[{}] {} ({}) {}",
            e.timestamp, e.level, e.module, e.message
        )
    };
    heading(ui, Item::Log, app, p);
    ui.horizontal(|ui| {
        if secondary_button(ui, Some(icons::COPY), t(lang, "Kopyala", "Copy"), p).clicked() {
            let dump = logs.iter().map(line).collect::<Vec<_>>().join("\n");
            crate::platform::write_clipboard(&dump);
        }
        if secondary_button(ui, Some(icons::TRASH), t(lang, "Temizle", "Clear"), p).clicked() {
            crate::platform::clear_logs();
        }
    });
    ScrollArea::vertical()
        .id_salt("mdm_log_scroll")
        .max_height(130.0)
        .show(ui, |ui| {
            if logs.is_empty() {
                ui.label(egui::RichText::new("—").size(11.0).color(p.text_muted));
            }
            for e in logs.iter().rev().take(80) {
                let color = match e.level {
                    "ERROR" => p.danger,
                    "WARN" => p.warning,
                    _ => p.text_secondary,
                };
                ui.label(
                    egui::RichText::new(line(e))
                        .font(FontId::monospace(10.5))
                        .color(color),
                );
            }
        });
}

fn about(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    card(ui, p, |ui| {
        row(ui, app, p, Item::Version, |ui, app| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if let Some(tex) = &app.logo_texture {
                    ui.add(
                        egui::Image::new((tex.id(), Vec2::splat(44.0)))
                            .corner_radius(CornerRadius::same(11)),
                    );
                } else {
                    let (mark, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                    ui.painter()
                        .rect_filled(mark, CornerRadius::same(11), p.accent_solid);
                    ui.painter().text(
                        mark.center(),
                        Align2::CENTER_CENTER,
                        icons::DOWNLOAD_SIMPLE,
                        FontId::new(22.0, icon_family()),
                        p.on_accent,
                    );
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        egui::RichText::new("Downlark")
                            .font(FontId::new(17.0, bold_family()))
                            .color(p.text_primary),
                    );
                    let mode = if app.ext.host.portable() {
                        t(lang, "Portable Mod", "Portable Mode")
                    } else {
                        t(lang, "Kurulu Mod", "Installed Mode")
                    };
                    ui.label(
                        egui::RichText::new(format!("v{}  ·  {mode}", env!("CARGO_PKG_VERSION")))
                            .size(12.0)
                            .color(p.text_secondary),
                    );
                });
            });
        });
        row_divider(ui, p);
        row(ui, app, p, Item::License, |ui, app| {
            heading(ui, Item::License, app, p);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "Pure Rust · egui + glow · Named Pipe IPC · SQLite WAL · Schannel TLS\nFonts: Inter v4.1 (SIL OFL-1.1) · Icons: Phosphor Icons (MIT)",
                    )
                    .font(FontId::monospace(11.0))
                    .color(p.text_muted),
                )
                .wrap(),
            );
        });
        row_divider(ui, p);
        let open = (
            icons::ARROWS_CLOCKWISE,
            t(lang, "Güncellemeler sayfasını aç", "Open the Updates page"),
        );
        if action_row(ui, app, p, Item::Updates, open) {
            app.navigate_to(NavSection::Updates);
        }
    });
}

pub(super) fn section_label(ui: &mut Ui, text: &str, p: &ThemePalette) {
    ui.label(
        egui::RichText::new(text)
            .font(FontId::new(10.5, semibold_family()))
            .color(p.text_muted),
    );
}

pub(super) fn row_divider(ui: &mut Ui, p: &ThemePalette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [egui::pos2(r.left(), r.center().y), egui::pos2(r.right(), r.center().y)],
        Stroke::new(1.0, p.border),
    );
}

pub(super) fn toggle_row(ui: &mut Ui, title: &str, desc: &str, value: &mut bool, p: &ThemePalette) -> bool {
    setting_row(ui, title, Some(desc), p, |ui| {
        toggle_switch_labelled(ui, value, title, p).changed()
    })
}

fn theme_card(
    ui: &mut Ui,
    mode: ThemeMode,
    active: bool,
    lang: crate::i18n::Lang,
    p: &ThemePalette,
) -> bool {
    let size = Vec2::new(160.0, 92.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());

    let bg = if active || resp.hovered() {
        p.surface_hover
    } else {
        p.surface_subtle
    };
    let stroke = if active {
        Stroke::new(1.5, p.accent)
    } else {
        Stroke::new(1.0, p.border)
    };
    ui.painter()
        .rect(rect, CornerRadius::same(11), bg, stroke, StrokeKind::Inside);

    // Mini window preview
    let prev = Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top() + 12.0), Vec2::new(size.x - 24.0, 46.0));
    match mode {
        ThemeMode::Light => {
            ui.painter().rect_filled(prev, CornerRadius::same(6), Color32::from_rgb(0xF7, 0xF8, 0xFA));
            ui.painter().rect_filled(
                Rect::from_min_size(prev.min, Vec2::new(32.0, prev.height())),
                CornerRadius::same(5),
                Color32::from_rgb(0xE8, 0xEC, 0xF2),
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(prev.left() + 40.0, prev.top() + 10.0), Vec2::new(72.0, 10.0)),
                CornerRadius::same(3),
                Color32::WHITE,
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(prev.left() + 40.0, prev.top() + 25.0), Vec2::new(54.0, 10.0)),
                CornerRadius::same(3),
                Color32::WHITE,
            );
        }
        ThemeMode::Dark => {
            ui.painter().rect_filled(prev, CornerRadius::same(6), Color32::from_rgb(0x14, 0x15, 0x19));
            ui.painter().rect_filled(
                Rect::from_min_size(prev.min, Vec2::new(32.0, prev.height())),
                CornerRadius::same(5),
                Color32::from_rgb(0x0D, 0x0E, 0x12),
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(prev.left() + 40.0, prev.top() + 10.0), Vec2::new(72.0, 10.0)),
                CornerRadius::same(3),
                Color32::from_rgb(0x22, 0x25, 0x2D),
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(prev.left() + 40.0, prev.top() + 25.0), Vec2::new(54.0, 10.0)),
                CornerRadius::same(3),
                Color32::from_rgb(0x22, 0x25, 0x2D),
            );
        }
        ThemeMode::System => {
            let half = prev.width() * 0.5;
            ui.painter().rect_filled(
                Rect::from_min_size(prev.min, Vec2::new(half, prev.height())),
                CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 },
                Color32::from_rgb(0xF7, 0xF8, 0xFA),
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(prev.left() + half, prev.top()), Vec2::new(half, prev.height())),
                CornerRadius { nw: 0, sw: 0, ne: 6, se: 6 },
                Color32::from_rgb(0x14, 0x15, 0x19),
            );
        }
    }
    ui.painter()
        .rect_stroke(prev, CornerRadius::same(6), Stroke::new(1.0, p.border_strong), StrokeKind::Inside);

    ui.painter().text(
        egui::pos2(rect.left() + 14.0, rect.bottom() - 16.0),
        Align2::LEFT_CENTER,
        mode.label_lang(lang),
        FontId::new(12.5, semibold_family()),
        p.text_primary,
    );
    if active {
        ui.painter().text(
            egui::pos2(rect.right() - 16.0, rect.bottom() - 16.0),
            Align2::CENTER_CENTER,
            icons::CHECK_CIRCLE,
            FontId::new(15.0, icon_family()),
            p.accent,
        );
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.clicked()
}
