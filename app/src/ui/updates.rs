//! The updates page: check, download and install new releases.

use egui::{FontId, Frame, Margin, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icons;

use super::format::{format_bytes, format_speed};
use super::theme::{icon_rich, radius, semibold_family, space, text_size, ThemePalette};
use super::update_state::{FailStage, UpdateState};
use super::widgets::{
    card_frame, page_header, primary_button, progress_bar, secondary_button, segmented_tabs,
    smooth_ratio, status_banner, BannerKind,
};
use super::{release_notes, MdmApp, NavSection};
use crate::i18n::Lang;
use crate::updater::{UpdateOutcome, UpdateResultKind};

const RELEASES_URL: &str = "https://github.com/aey-dev/downlark/releases";
const MODES: [&str; 3] = ["off", "startup", "daily"];

/// What the user asked for while the page was being drawn.
enum Action {
    Check,
    Download,
    Cancel,
    Restart,
    Later,
    Retry,
    Skip(String),
    Mode(&'static str),
    DismissOutcome,
}

pub fn show_updates(ui: &mut Ui, app: &mut MdmApp) {
    let p = app.palette;
    let lang = app.lang;
    let mut action = None;
    Frame::new()
        .fill(p.canvas)
        .inner_margin(Margin::symmetric(24, 14))
        .show(ui, |ui| {
            page_header(
                ui,
                crate::i18n::t(lang, "Güncellemeler", "Updates"),
                Some(crate::i18n::t(
                    lang,
                    "Yeni sürümleri denetleyin ve kurun.",
                    "Check for new releases and install them.",
                )),
                &p,
                |_| {},
            );
            ui.add_space(space::MD);

            ScrollArea::vertical()
                .id_salt("mdm_updates_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(780.0));
                    ui.spacing_mut().item_spacing.y = space::MD;
                    content(ui, app, &p, &mut action);
                });
        });

    let Some(action) = action else {
        return;
    };
    match action {
        Action::Check => app.check_for_updates_async(),
        Action::Download => app.start_app_update_async(),
        Action::Cancel => app.cancel_app_update(),
        Action::Restart => app.restart_to_update(ui.ctx()),
        Action::Later => app.navigate_to(NavSection::Downloads),
        Action::Retry => app.retry_update(ui.ctx()),
        Action::Skip(tag) => app.save_instant_settings(|s| s.update_skipped_tag = tag),
        Action::Mode(mode) => app.save_instant_settings(|s| {
            s.update_check_mode = mode.into();
            // Older builds and exported settings only know this key.
            s.check_updates_on_start = mode != "off";
        }),
        Action::DismissOutcome => app.update_outcome = None,
    }
    // The click changed what this page shows.
    ui.ctx().request_repaint();
}

fn content(ui: &mut Ui, app: &MdmApp, p: &ThemePalette, action: &mut Option<Action>) {
    let lang = app.lang;
    let (mode, skipped) = {
        let s = app.manager.settings.lock();
        (s.update_check_mode.clone(), s.update_skipped_tag.clone())
    };

    if let Some(outcome) = &app.update_outcome {
        let (kind, title) = outcome_message(outcome, lang);
        let body = outcome_detail(outcome, lang);
        status_banner(ui, kind, &title, body.as_deref(), p, |ui| {
            if ui.link(crate::i18n::t(lang, "Kapat", "Dismiss")).clicked() {
                *action = Some(Action::DismissOutcome);
            }
        });
    }

    if mode.is_empty() {
        question_card(ui, lang, p, action);
    }

    status_card(ui, app, &skipped, p, action);

    if !mode.is_empty() {
        card_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(
                ui,
                crate::i18n::t(lang, "Kendiliğinden denetim", "Automatic checks"),
                p,
            );
            let mut selected = MODES.iter().position(|m| *m == mode).unwrap_or(0);
            let tabs = [
                crate::i18n::t(lang, "Kapalı", "Off"),
                crate::i18n::t(lang, "Açılışta", "On startup"),
                crate::i18n::t(lang, "Günlük", "Daily"),
            ];
            if segmented_tabs(ui, &tabs, &mut selected, p) {
                *action = Some(Action::Mode(MODES[selected]));
            }
            note(ui, never_downloads(lang), p);
        });
    }

    if let Some(release) = app.update.release.as_ref().filter(|r| !r.notes.is_empty()) {
        card_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::XS;
            let tag = &release.tag;
            let title = if lang.is_en() {
                format!("What's in {tag}")
            } else {
                format!("{tag} sürüm notları")
            };
            heading(ui, &title, p);
            release_notes::show(ui, &release_notes::parse(&release.notes), p);
            if release.notes_truncated {
                let more = crate::i18n::t(
                    lang,
                    "Notların tamamı sürüm sayfasında",
                    "Full notes on the release page",
                );
                if ui.link(more).clicked() {
                    crate::platform::open_http_url(&release.html_url);
                }
            }
        });
    }
}

fn question_card(ui: &mut Ui, lang: Lang, p: &ThemePalette, action: &mut Option<Action>) {
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        heading(
            ui,
            crate::i18n::t(
                lang,
                "Güncellemeler kendiliğinden denetlensin mi?",
                "Check for updates automatically?",
            ),
            p,
        );
        note(ui, never_downloads(lang), p);
        ui.horizontal_wrapped(|ui| {
            for (label, mode) in [
                (
                    crate::i18n::t(lang, "Açılışta denetle", "Check on startup"),
                    "startup",
                ),
                (crate::i18n::t(lang, "Günlük", "Daily"), "daily"),
                (crate::i18n::t(lang, "Hayır", "No"), "off"),
            ] {
                if secondary_button(ui, None, label, p).clicked() {
                    *action = Some(Action::Mode(mode));
                }
            }
        });
    });
}

fn status_card(
    ui: &mut Ui,
    app: &MdmApp,
    skipped: &str,
    p: &ThemePalette,
    action: &mut Option<Action>,
) {
    let lang = app.lang;
    let t = |tr, en| crate::i18n::t(lang, tr, en);
    let model = &app.update;
    let newer = model.newer_release();
    let is_skipped = model.is_skipped(skipped) && matches!(model.state, UpdateState::Available);

    let (icon, color, title) = match &model.state {
        UpdateState::Idle => (
            icons::ARROWS_CLOCKWISE,
            p.text_secondary,
            t("Güncelleme denetimi", "Update check").to_string(),
        ),
        UpdateState::Checking => (
            icons::ARROWS_CLOCKWISE,
            p.accent,
            t("Denetleniyor…", "Checking…").to_string(),
        ),
        UpdateState::UpToDate => (
            icons::CHECK_CIRCLE,
            p.success,
            t("Güncel sürümü kullanıyorsunuz", "You're up to date").to_string(),
        ),
        UpdateState::Available => match newer {
            Some(r) if is_skipped => (
                icons::MINUS_CIRCLE,
                p.text_secondary,
                if lang.is_en() {
                    format!("{} skipped", r.tag)
                } else {
                    format!("{} atlandı", r.tag)
                },
            ),
            _ => (
                icons::ARROW_CIRCLE_UP,
                p.accent,
                t("Yeni sürüm mevcut", "A new version is available").to_string(),
            ),
        },
        UpdateState::Downloading { .. } => (
            icons::DOWNLOAD_SIMPLE,
            p.accent,
            t("Güncelleme indiriliyor", "Downloading the update").to_string(),
        ),
        UpdateState::Verifying => (
            icons::SHIELD_CHECK,
            p.accent,
            t("Güncelleme doğrulanıyor", "Verifying the update").to_string(),
        ),
        UpdateState::ReadyToRestart(_) => (
            icons::CHECK_CIRCLE,
            p.success,
            t("Güncelleme kuruluma hazır", "The update is ready to install").to_string(),
        ),
        UpdateState::Failed { stage, .. } => (
            icons::WARNING_CIRCLE,
            p.danger,
            match stage {
                FailStage::Check => t("Denetlenemedi", "Could not check"),
                FailStage::Download => t("İndirilemedi", "Download failed"),
                FailStage::Verify => t("Doğrulanamadı", "Verification failed"),
                FailStage::Restart => t("Yeniden başlatılamadı", "Could not restart"),
            }
            .to_string(),
        ),
    };
    let title_color = if matches!(model.state, UpdateState::Failed { .. }) {
        p.danger
    } else {
        p.text_primary
    };

    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::SM;
        ui.horizontal_top(|ui| {
            ui.label(icon_rich(icon, 22.0, color));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(
                    egui::Label::new(
                        RichText::new(&title)
                            .font(FontId::new(text_size::SECTION, semibold_family()))
                            .color(title_color),
                    )
                    .wrap(),
                );

                let installed = env!("CARGO_PKG_VERSION");
                let mut versions = if lang.is_en() {
                    format!("Installed v{installed}")
                } else {
                    format!("Yüklü v{installed}")
                };
                if let Some(r) = newer {
                    versions.push_str(" → v");
                    versions.push_str(r.tag.trim_start_matches('v'));
                }
                note(ui, &versions, p);

                let mut facts = Vec::new();
                if let Some(r) = newer {
                    if let Some(date) = r.published_at.and_then(|at| date_text(at, lang, false)) {
                        facts.push(format!("{}: {date}", t("Yayın", "Published")));
                    }
                    if let Some(size) = r.download_size(mdm_proto::portable::is_portable()) {
                        facts.push(format!(
                            "{}: {}",
                            t("İndirme boyutu", "Download size"),
                            format_bytes(Some(size))
                        ));
                    }
                }
                let checked = model
                    .last_checked
                    .and_then(|at| date_text(at, lang, true))
                    .unwrap_or_else(|| t("henüz yok", "never").to_string());
                facts.push(format!("{}: {checked}", t("Son denetim", "Last checked")));
                note(ui, &facts.join("  ·  "), p);
            });
        });

        progress(ui, app, p);

        match &model.state {
            UpdateState::ReadyToRestart(_) => {
                let (active, _, _) = app.manager.active_summary();
                let shown = app
                    .snapshot
                    .iter()
                    .filter(|d| d.status == "downloading")
                    .count();
                let active = active.max(shown);
                if active > 0 {
                    let title = if lang.is_en() {
                        format!("Active downloads: {active}")
                    } else {
                        format!("Aktif indirme: {active}")
                    };
                    status_banner(
                        ui,
                        BannerKind::Warning,
                        &title,
                        Some(t(
                            "Yeniden başlatınca duraklatılır, Downlark açılınca kendiliğinden sürer. Sürdürmeyi desteklemeyen sunucularda baştan başlayabilir.",
                            "Restarting pauses them; they resume when Downlark reopens. Servers without resume support may start over.",
                        )),
                        p,
                        |_| {},
                    );
                }
            }
            UpdateState::Failed { stage, reason } => {
                let explain = match stage {
                    FailStage::Check => t(
                        "GitHub'a ulaşılamadı ya da yanıt okunamadı. İnternet bağlantınızı ve vekil sunucu ayarını denetleyin.",
                        "GitHub could not be reached or its answer not read. Check your connection and proxy setting.",
                    ),
                    FailStage::Download => t(
                        "Paket indirilemedi. Bağlantınızı denetleyip yeniden deneyin.",
                        "The package could not be downloaded. Check your connection and try again.",
                    ),
                    FailStage::Verify => t(
                        "İndirilen paket doğrulanamadı; kurulu dosyalar değiştirilmedi.",
                        "The downloaded package could not be verified; installed files were not changed.",
                    ),
                    FailStage::Restart => t(
                        "Kurulum betiği başlatılamadı; kurulu dosyalar değiştirilmedi.",
                        "The install script could not be started; installed files were not changed.",
                    ),
                };
                ui.add(
                    egui::Label::new(RichText::new(explain).size(text_size::LABEL).color(p.danger))
                        .wrap(),
                );
                let raw: String = reason.chars().take(300).collect();
                ui.add(
                    egui::Label::new(
                        RichText::new(raw)
                            .size(text_size::CAPTION)
                            .color(p.text_muted),
                    )
                    .wrap(),
                );
            }
            _ => {}
        }

        buttons(ui, app, is_skipped, p, action);
    });
}

/// The three steps and the download bar, once a download has been started.
fn progress(ui: &mut Ui, app: &MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    let t = |tr, en| crate::i18n::t(lang, tr, en);
    // The step in progress, and whether it failed.
    let (current, failed) = match &app.update.state {
        UpdateState::Downloading { .. } => (0, false),
        UpdateState::Verifying => (1, false),
        UpdateState::ReadyToRestart(_) => (2, false),
        UpdateState::Failed { stage, .. } => match stage {
            FailStage::Check => return,
            FailStage::Download => (0, true),
            FailStage::Verify => (1, true),
            FailStage::Restart => (2, true),
        },
        _ => return,
    };
    let steps = [
        t("İndir", "Download"),
        t("Doğrula", "Verify"),
        t("Yeniden başlat", "Restart"),
    ];
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        for (index, name) in steps.iter().enumerate() {
            let (mark, color) = if index < current {
                (icons::CHECK_CIRCLE, p.success)
            } else if index == current && failed {
                (icons::X_CIRCLE, p.danger)
            } else if index == current {
                (icons::CIRCLE_DASHED, p.accent)
            } else {
                (icons::CIRCLE, p.text_muted)
            };
            if index > 0 {
                ui.label(icon_rich(icons::CARET_RIGHT, 12.0, p.text_muted));
            }
            ui.label(icon_rich(mark, 15.0, color));
            let text = RichText::new(*name).size(text_size::LABEL);
            ui.label(if index == current {
                text.font(FontId::new(text_size::LABEL, semibold_family()))
                    .color(p.text_primary)
            } else {
                text.color(p.text_secondary)
            });
        }
    });

    if let UpdateState::Downloading {
        done,
        total,
        speed_bps,
    } = app.update.state
    {
        let ratio = if total > 0 {
            (done as f64 / total as f64) as f32
        } else {
            0.0
        };
        let width = ui.available_width();
        let id = egui::Id::unique(("mdm_update_bar", app.update.download_job));
        let shown = smooth_ratio(ui.ctx(), id, ratio, width);
        progress_bar(ui, width, f32::from(radius::MD), shown, p.accent, p);
        let mut text = format_bytes(Some(done));
        if total > 0 {
            let percent = (ratio * 100.0).floor() as u32;
            let percent = if lang.is_en() {
                format!("{percent}%")
            } else {
                format!("%{percent}")
            };
            text = format!("{text} / {}  ·  {percent}", format_bytes(Some(total)));
        }
        if speed_bps > 0 {
            text = format!("{text}  ·  {}", format_speed(speed_bps));
        }
        note(ui, &text, p);
    }
}

fn buttons(
    ui: &mut Ui,
    app: &MdmApp,
    is_skipped: bool,
    p: &ThemePalette,
    action: &mut Option<Action>,
) {
    let lang = app.lang;
    let t = |tr, en| crate::i18n::t(lang, tr, en);
    let model = &app.update;
    let page_url = model
        .release
        .as_ref()
        .map_or(RELEASES_URL, |r| r.html_url.as_str());
    let open_page = |ui: &mut Ui| {
        let label = t("Sürüm sayfasını aç", "Open release page");
        if secondary_button(ui, Some(icons::GLOBE), label, p).clicked() {
            crate::platform::open_http_url(page_url);
        }
    };
    let check = t("Denetle", "Check now");

    ui.horizontal_wrapped(|ui| match &model.state {
        UpdateState::Idle | UpdateState::UpToDate => {
            if primary_button(ui, Some(icons::ARROWS_CLOCKWISE), check, p).clicked() {
                *action = Some(Action::Check);
            }
            open_page(ui);
        }
        UpdateState::Checking => {
            ui.add_enabled_ui(false, |ui| {
                primary_button(ui, Some(icons::ARROWS_CLOCKWISE), check, p);
            });
            open_page(ui);
        }
        UpdateState::Available if is_skipped => {
            if primary_button(ui, Some(icons::ARROWS_CLOCKWISE), check, p).clicked() {
                *action = Some(Action::Check);
            }
            open_page(ui);
            if ui.link(t("Atlamayı geri al", "Undo skip")).clicked() {
                *action = Some(Action::Skip(String::new()));
            }
        }
        UpdateState::Available => {
            let download = t("İndir", "Download");
            if primary_button(ui, Some(icons::DOWNLOAD_SIMPLE), download, p).clicked() {
                *action = Some(Action::Download);
            }
            if secondary_button(ui, None, t("Yeniden denetle", "Check again"), p).clicked() {
                *action = Some(Action::Check);
            }
            open_page(ui);
            if let Some(release) = model.newer_release() {
                let skip = t("Bu sürümü atla", "Skip this version");
                if secondary_button(ui, None, skip, p).clicked() {
                    *action = Some(Action::Skip(release.tag.clone()));
                }
            }
        }
        UpdateState::Downloading { .. } | UpdateState::Verifying => {
            if secondary_button(ui, Some(icons::X), t("İptal", "Cancel"), p).clicked() {
                *action = Some(Action::Cancel);
            }
        }
        UpdateState::ReadyToRestart(_) => {
            let restart = t("Şimdi yeniden başlat", "Restart now");
            if primary_button(ui, Some(icons::ARROW_CLOCKWISE), restart, p).clicked() {
                *action = Some(Action::Restart);
            }
            if secondary_button(ui, None, t("Sonra", "Later"), p).clicked() {
                *action = Some(Action::Later);
            }
        }
        UpdateState::Failed { .. } => {
            let retry = t("Yeniden dene", "Try again");
            if primary_button(ui, Some(icons::ARROW_CLOCKWISE), retry, p).clicked() {
                *action = Some(Action::Retry);
            }
            open_page(ui);
        }
    });
}

fn heading(ui: &mut Ui, text: &str, p: &ThemePalette) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(FontId::new(text_size::BODY, semibold_family()))
                .color(p.text_primary),
        )
        .wrap(),
    );
}

fn note(ui: &mut Ui, text: &str, p: &ThemePalette) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .size(text_size::SMALL)
                .color(p.text_secondary),
        )
        .wrap(),
    );
}

fn never_downloads(lang: Lang) -> &'static str {
    crate::i18n::t(
        lang,
        "Yalnız sürüm bilgisi okunur; Downlark siz istemeden güncelleme indirmez.",
        "Only release information is read; Downlark never downloads an update unless you ask.",
    )
}

/// A local date such as "4 March 2026, 14:05".
fn date_text(unix: i64, lang: Lang, with_time: bool) -> Option<String> {
    use chrono::{Datelike, Timelike};
    const TR: [&str; 12] = [
        "Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül",
        "Ekim", "Kasım", "Aralık",
    ];
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let at = chrono::DateTime::from_timestamp(unix, 0)?.with_timezone(&chrono::Local);
    let months = if lang.is_en() { &EN } else { &TR };
    let month = months[at.month0() as usize % 12];
    let mut text = format!("{} {month} {}", at.day(), at.year());
    if with_time {
        text = format!("{text}, {:02}:{:02}", at.hour(), at.minute());
    }
    Some(text)
}

/// The one-line report of the last restart, for the page and the toast.
pub fn outcome_message(outcome: &UpdateOutcome, lang: Lang) -> (BannerKind, String) {
    let t = |tr, en| crate::i18n::t(lang, tr, en).to_string();
    let new = outcome.new.trim_start_matches('v');
    match outcome.kind {
        UpdateResultKind::Updated => (
            BannerKind::Success,
            if lang.is_en() {
                format!("Updated to v{new}")
            } else {
                format!("v{new} sürümüne güncellendi")
            },
        ),
        UpdateResultKind::RolledBack => (
            BannerKind::Warning,
            t("Güncelleme geri alındı", "The update was rolled back"),
        ),
        UpdateResultKind::NotApplied => (
            BannerKind::Warning,
            t("Güncelleme uygulanamadı", "The update was not applied"),
        ),
        UpdateResultKind::Broken => (
            BannerKind::Error,
            t("Güncelleme yarım kaldı", "The update is incomplete"),
        ),
    }
}

fn outcome_detail(outcome: &UpdateOutcome, lang: Lang) -> Option<String> {
    let old = outcome.old.trim_start_matches('v');
    let en = lang.is_en();
    match outcome.kind {
        UpdateResultKind::Updated => None,
        UpdateResultKind::RolledBack => Some(if en {
            format!("Installing failed; v{old} is still in use.")
        } else {
            format!("Kurulum başarısız oldu; v{old} kullanılmaya devam ediyor.")
        }),
        UpdateResultKind::NotApplied => Some(if en {
            format!("The old process did not close in time; v{old} is still in use.")
        } else {
            format!("Eski süreç zamanında kapanmadı; v{old} kullanılmaya devam ediyor.")
        }),
        UpdateResultKind::Broken => Some(
            crate::i18n::t(
                lang,
                "Bazı eski dosyalar geri konamadı. Kurulumu sürüm sayfasından yeniden indirin.",
                "Some old files could not be put back. Reinstall from the release page.",
            )
            .to_string(),
        ),
    }
}
