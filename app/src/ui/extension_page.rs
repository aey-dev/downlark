//! The browser extension page: one verdict, the installed browsers, a three-step
//! setup with a live test, and the capture settings.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align, Frame, Layout, Margin, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icons;
use mdm_proto::registration::BrowserRegistrationStatus;

use super::extension_host::{check_and_repair, BrowserHost, Item, Outcome, Report};
use super::settings::{number_field, row_divider, section_label, text_field, toggle_row};
use super::settings_model::Field;
use super::theme::{space, text_size, ThemePalette};
use super::widgets::{
    card_frame, danger_button, page_header, primary_button, secondary_button, status_banner,
    step_card, BannerKind, StepState,
};
use super::{MdmApp, UiEvent};
use crate::ext_status::{
    browser_state, id_for_name, is_outdated, verdict, Record, State, Verdict, FRESH_WINDOW, UNKNOWN,
};
use crate::i18n::{t, Lang};

/// How long the test waits before saying what to check.
const TEST_TIMEOUT: Duration = Duration::from_secs(60);
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct Test {
    pub browser: &'static str,
    /// Hellos counted when the test began.
    mark: u64,
    pub started: Instant,
}

#[derive(Debug, Clone)]
pub struct Prepared {
    pub gecko: bool,
    pub result: Result<PathBuf, String>,
}

pub struct ExtensionPage {
    pub host: Arc<dyn BrowserHost>,
    /// Whether the helper program is next to the app.
    pub host_found: bool,
    /// A repair or removal is running.
    pub busy: bool,
    pub preparing: bool,
    /// Browser the setup steps are open for.
    pub setup: Option<&'static str>,
    pub prepared: Option<Prepared>,
    /// The user said the extension is in the browser.
    pub added: bool,
    pub test: Option<Test>,
    pub report: Option<Report>,
    pub removed: Option<Result<(), String>>,
    pub confirm_remove: bool,
    pub details_open: bool,
    has_firefox: bool,
    scroll_to_flow: bool,
}

impl ExtensionPage {
    pub fn new(host: Arc<dyn BrowserHost>, host_found: bool, has_firefox: bool) -> Self {
        Self {
            host,
            host_found,
            has_firefox,
            busy: false,
            preparing: false,
            setup: None,
            prepared: None,
            added: false,
            test: None,
            report: None,
            removed: None,
            confirm_remove: false,
            details_open: false,
            scroll_to_flow: false,
        }
    }

    fn open_setup(&mut self, browser: &'static str) {
        if self.setup != Some(browser) {
            self.prepared = None;
            self.added = false;
        }
        self.setup = Some(browser);
        self.test = None;
        self.report = None;
        self.scroll_to_flow = true;
    }
}

/// An installed browser and what is known about it.
struct Browser {
    id: &'static str,
    name: &'static str,
    gecko: bool,
    state: State,
    record: Option<Record>,
}

struct Seen {
    browsers: Vec<Browser>,
    /// The record of a browser that does not name itself.
    unknown: Option<Record>,
    verdict: Verdict,
    hellos: u64,
    now: Instant,
}

fn look(app: &MdmApp) -> Seen {
    let now = Instant::now();
    let link = app.manager.extension_link.lock();
    let browsers: Vec<Browser> = app
        .browsers_status
        .iter()
        .filter(|b| b.installed)
        .map(|b| {
            let id = id_for_name(b.name);
            let record = link.records.get(id).cloned();
            let registration_ok = b.registered && b.host_exists;
            Browser {
                id,
                name: b.name,
                gecko: b.family == "gecko",
                state: browser_state(registration_ok, record.as_ref(), APP_VERSION, now),
                record,
            }
        })
        .collect();
    let unknown = link.records.get(UNKNOWN).cloned();
    let states: Vec<State> = browsers.iter().map(|b| b.state).collect();
    let verdict = verdict(
        app.ext.host_found,
        &states,
        browser_state(true, unknown.as_ref(), APP_VERSION, now),
    );
    Seen {
        browsers,
        unknown,
        verdict,
        hellos: link.hellos,
        now,
    }
}

pub fn show_extension(ui: &mut Ui, app: &mut MdmApp) {
    let p = app.palette;
    Frame::new()
        .fill(p.canvas)
        .inner_margin(Margin::symmetric(24, 14))
        .show(ui, |ui| {
            page_header(
                ui,
                t(app.lang, "Eklenti", "Extension"),
                Some(t(
                    app.lang,
                    "Tarayıcınızdaki indirmeleri Downlark'a yönlendirin.",
                    "Send the downloads of your browser to Downlark.",
                )),
                &p,
                |_| {},
            );
            ui.add_space(space::MD);

            ScrollArea::vertical()
                .id_salt("mdm_extension_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(780.0));
                    ui.spacing_mut().item_spacing.y = space::MD;
                    content(ui, app, &p);
                    ui.add_space(space::MD);
                });
        });
}

fn content(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let seen = look(app);
    // A "connected" verdict expires on its own; draw once when it does.
    if seen.verdict == Verdict::Connected {
        let youngest = seen
            .browsers
            .iter()
            .filter_map(|b| b.record.as_ref())
            .chain(seen.unknown.as_ref())
            .filter_map(|r| r.live_age(seen.now))
            .min()
            .unwrap_or_default();
        ui.ctx().request_repaint_after(
            FRESH_WINDOW.saturating_sub(youngest) + Duration::from_secs(1),
        );
    }

    verdict_banner(ui, app, &seen, p);
    if app.ext.host.portable() {
        portable_card(ui, app, p);
    }
    let flow_top = ui.cursor().min;
    if app.ext.setup.is_some() {
        setup_steps(ui, app, &seen, p);
    } else if app.ext.report.is_some() || app.ext.test.is_some() {
        test_card(ui, app, &seen, p);
    }
    if std::mem::take(&mut app.ext.scroll_to_flow) {
        let rect = egui::Rect::from_min_size(flow_top, egui::vec2(1.0, ui.clip_rect().height()));
        ui.scroll_to_rect(rect, Some(Align::Min));
    }
    browser_cards(ui, app, &seen, p);
    capture_settings(ui, app, p);
    technical_details(ui, app, &seen, p);
}

#[derive(Clone, Copy)]
enum Action {
    Setup(&'static str),
    Update(&'static str),
    Test(&'static str),
    Rescan,
}

fn run(app: &mut MdmApp, action: Action) {
    match action {
        Action::Setup(id) => app.ext.open_setup(id),
        Action::Update(id) => {
            app.ext.open_setup(id);
            app.ext.added = false;
            prepare(app, is_gecko(id));
        }
        Action::Test(id) => {
            app.ext.setup = None;
            app.ext.scroll_to_flow = true;
            start_test(app, id);
            repair(app, !app.ext.host.portable());
        }
        Action::Rescan => app.refresh_diagnostics_async(),
    }
}

fn is_gecko(id: &str) -> bool {
    matches!(id, "firefox" | "librewolf" | "waterfox")
}

fn verdict_banner(ui: &mut Ui, app: &mut MdmApp, seen: &Seen, p: &ThemePalette) {
    let lang = app.lang;
    let en = lang.is_en();
    let portable = app.ext.host.portable();
    // The browser a general action is about: a connected one, else one seen, else the first.
    let target = [State::Connected, State::Waiting]
        .iter()
        .find_map(|state| seen.browsers.iter().find(|b| b.state == *state))
        .or(seen.browsers.first())
        .map_or(UNKNOWN, |b| b.id);
    let repair_label = if portable {
        t(lang, "Bu bilgisayara kaydet", "Register on this computer")
    } else {
        t(lang, "Onar", "Repair")
    };
    let (kind, title, body, label, icon, action): (_, String, String, _, _, _) = match seen.verdict {
        Verdict::HostMissing => (
            BannerKind::Error,
            t(lang, "Bağlantı dosyası eksik", "A connection file is missing").into(),
            t(
                lang,
                "Downlark'ın yanındaki yardımcı program bulunamadı. Tüm dosyaları yeniden kurun veya arşivden çıkarın.",
                "The helper program next to Downlark was not found. Reinstall or unpack all of its files again.",
            )
            .into(),
            t(lang, "Yeniden denetle", "Check again"),
            icons::ARROWS_CLOCKWISE,
            Action::Test(target),
        ),
        Verdict::Problem(index) => {
            let b = &seen.browsers[index];
            let action = if portable {
                // In portable mode only this explicit button writes.
                Action::Rescan
            } else {
                Action::Test(b.id)
            };
            (
                BannerKind::Warning,
                if en {
                    format!("{} cannot reach Downlark", b.name)
                } else {
                    format!("{} Downlark'a ulaşamıyor", b.name)
                },
                t(
                    lang,
                    "Tarayıcı kaydı eksik veya yanlış yeri gösteriyor.",
                    "Its registration is missing or points to the wrong place.",
                )
                .into(),
                repair_label,
                icons::WRENCH,
                action,
            )
        }
        Verdict::Outdated(index) => {
            let b = index.map(|i| &seen.browsers[i]);
            let version = b
                .and_then(|b| b.record.as_ref())
                .or(seen.unknown.as_ref())
                .map_or("?", |r| r.version.as_str());
            (
                BannerKind::Warning,
                t(lang, "Eklenti eski", "The extension is out of date").into(),
                if en {
                    format!("Version {version} is older than the app ({APP_VERSION}).")
                } else {
                    format!("{version} sürümü uygulamadan ({APP_VERSION}) eski.")
                },
                t(lang, "Eklentiyi güncelle", "Update extension"),
                icons::DOWNLOAD_SIMPLE,
                Action::Update(b.map_or(target, |b| b.id)),
            )
        }
        Verdict::Connected => (
            BannerKind::Success,
            t(lang, "Eklenti bağlı", "The extension is connected").into(),
            if app.manager.settings.lock().capture_enabled {
                t(
                    lang,
                    "Tarayıcınızdaki indirmeler Downlark'a gelebilir.",
                    "Downloads from your browser can come to Downlark.",
                )
            } else {
                t(
                    lang,
                    "İndirme yakalama aşağıda kapalı.",
                    "Download capture is switched off below.",
                )
            }
            .into(),
            t(lang, "Bağlantıyı test et", "Test connection"),
            icons::PLUGS_CONNECTED,
            Action::Test(target),
        ),
        Verdict::Waiting => (
            BannerKind::Info,
            t(lang, "Tarayıcı bekleniyor", "Waiting for the browser").into(),
            t(
                lang,
                "Tarayıcınızı açın veya oradaki Downlark simgesine tıklayın.",
                "Open your browser, or click the Downlark icon there.",
            )
            .into(),
            t(lang, "Bağlantıyı test et", "Test connection"),
            icons::PLUGS_CONNECTED,
            Action::Test(target),
        ),
        Verdict::Setup if seen.browsers.is_empty() => (
            BannerKind::Info,
            t(lang, "Tarayıcı bulunamadı", "No browser found").into(),
            t(
                lang,
                "Firefox, Chrome, Edge, Brave veya Vivaldi kurun, ardından yeniden denetleyin.",
                "Install Firefox, Chrome, Edge, Brave or Vivaldi, then check again.",
            )
            .into(),
            t(lang, "Yeniden denetle", "Check again"),
            icons::ARROWS_CLOCKWISE,
            Action::Rescan,
        ),
        Verdict::Setup => (
            BannerKind::Info,
            t(lang, "Tarayıcı eklentisini kurun", "Set up the browser extension").into(),
            t(
                lang,
                "Üç kısa adım: hazırla, tarayıcıya ekle, test et.",
                "Three short steps: prepare, add to the browser, test.",
            )
            .into(),
            t(lang, "Kuruluma başla", "Start setup"),
            icons::PUZZLE_PIECE,
            Action::Setup(target),
        ),
    };
    // A portable problem is the one case where the banner itself registers.
    let registers = portable && matches!(seen.verdict, Verdict::Problem(_));
    let busy = app.ext.busy || app.ext.preparing;
    // The open steps below carry on from here.
    let in_steps =
        app.ext.setup.is_some() && matches!(action, Action::Setup(_) | Action::Update(_));
    let mut clicked = false;
    status_banner(ui, kind, &title, Some(&body), p, |ui| {
        if in_steps {
            return;
        }
        ui.add_enabled_ui(!busy, |ui| {
            clicked = primary_button(ui, Some(icon), label, p).clicked();
        });
    });
    if clicked {
        if registers {
            repair(app, true);
        } else {
            run(app, action);
        }
    }
}

fn text(ui: &mut Ui, value: impl Into<String>, color: egui::Color32) {
    ui.add(egui::Label::new(RichText::new(value).size(text_size::SMALL).color(color)).wrap());
}

fn title(ui: &mut Ui, value: &str, p: &ThemePalette) {
    ui.add(
        egui::Label::new(
            RichText::new(value)
                .font(egui::FontId::new(
                    text_size::BODY,
                    super::theme::semibold_family(),
                ))
                .color(p.text_primary),
        )
        .wrap(),
    );
}

fn portable_card(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        title(ui, t(lang, "Taşınabilir mod", "Portable mode"), p);
        text(
            ui,
            t(
                lang,
                "Downlark bu bilgisayarda kendiliğinden iz bırakmaz. Tarayıcıyı bağlamak için kaydedin, ayrılmadan önce kayıtları kaldırın.",
                "Downlark leaves no trace on this computer by itself. Register to connect a browser, and remove the registrations before you leave.",
            ),
            p.text_secondary,
        );
        ui.add_space(space::XS);
        ui.add_enabled_ui(!app.ext.busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                // The banner already offers it when a registration is the problem.
                if !matches!(look(app).verdict, Verdict::Problem(_))
                    && secondary_button(
                        ui,
                        Some(icons::PLUGS_CONNECTED),
                        t(lang, "Bu bilgisayara kaydet", "Register on this computer"),
                        p,
                    )
                    .clicked()
                {
                    repair(app, true);
                }
                remove_control(ui, app, p);
            });
        });
        if !app.ext.details_open {
            removed_note(ui, app, p);
        }
    });
}

/// "Remove registrations", asking once more before it happens.
fn remove_control(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    if !app.ext.confirm_remove {
        if secondary_button(
            ui,
            Some(icons::TRASH),
            t(lang, "Kayıtları kaldır", "Remove registrations"),
            p,
        )
        .clicked()
        {
            app.ext.confirm_remove = true;
        }
        return;
    }
    text(
        ui,
        t(
            lang,
            "Tarayıcılar yeniden kaydedilene kadar Downlark'a ulaşamaz.",
            "Browsers cannot reach Downlark until they are registered again.",
        ),
        p.warning,
    );
    if danger_button(
        ui,
        Some(icons::TRASH),
        t(lang, "Evet, kaldır", "Yes, remove"),
        p,
    )
    .clicked()
    {
        app.ext.confirm_remove = false;
        unregister(app);
    }
    if secondary_button(ui, None, t(lang, "Vazgeç", "Cancel"), p).clicked() {
        app.ext.confirm_remove = false;
    }
}

fn removed_note(ui: &mut Ui, app: &MdmApp, p: &ThemePalette) {
    match &app.ext.removed {
        Some(Ok(())) => text(
            ui,
            t(
                app.lang,
                "Tarayıcı kayıtları kaldırıldı.",
                "Browser registrations removed.",
            ),
            p.success,
        ),
        Some(Err(err)) => text(
            ui,
            if app.lang.is_en() {
                format!("Could not remove everything: {err}. Close the browsers and try again.")
            } else {
                format!("Tümü kaldırılamadı: {err}. Tarayıcıları kapatıp yeniden deneyin.")
            },
            p.danger,
        ),
        None => {}
    }
}

fn setup_steps(ui: &mut Ui, app: &mut MdmApp, seen: &Seen, p: &ThemePalette) {
    let lang = app.lang;
    let en = lang.is_en();
    let Some(chosen) = app.ext.setup else { return };
    let Some(browser) = seen.browsers.iter().find(|b| b.id == chosen) else {
        app.ext.setup = None;
        return;
    };
    let (name, gecko, known) = (browser.name, browser.gecko, browser.record.is_some());

    ui.horizontal(|ui| {
        title(
            ui,
            &if en {
                format!("Set up {name}")
            } else {
                format!("{name} kurulumu")
            },
            p,
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if secondary_button(ui, Some(icons::X), t(lang, "Kapat", "Close"), p).clicked() {
                app.ext.setup = None;
                app.ext.test = None;
            }
        });
    });
    if seen.browsers.len() > 1 {
        ui.horizontal_wrapped(|ui| {
            for other in &seen.browsers {
                if ui
                    .selectable_label(other.id == chosen, other.name)
                    .clicked()
                {
                    app.ext.open_setup(other.id);
                }
            }
        });
    }

    let prepared = app.ext.prepared.as_ref().filter(|r| r.gecko == gecko);
    let path = prepared.and_then(|r| r.result.as_ref().ok()).cloned();
    let failure = prepared.and_then(|r| r.result.as_ref().err()).cloned();
    let outcome = test_outcome(app, seen.now);

    let state = match (&path, &failure) {
        (Some(_), _) => StepState::Done,
        (None, Some(_)) => StepState::Error,
        (None, None) => StepState::Active,
    };
    step_card(
        ui,
        1,
        state,
        t(lang, "Hazırla", "Prepare"),
        if gecko {
            t(
                lang,
                "İmzalı eklenti dosyası (.xpi) hazırlanır.",
                "The signed extension file (.xpi) is put in place.",
            )
        } else {
            t(
                lang,
                "Eklenti klasörü hazırlanır.",
                "The extension folder is put in place.",
            )
        },
        p,
        |ui| {
            if let Some(err) = &failure {
                text(
                    ui,
                    if en {
                        format!("Failed: {err}. Check your connection and try again.")
                    } else {
                        format!("Başarısız: {err}. Bağlantınızı denetleyip yeniden deneyin.")
                    },
                    p.danger,
                );
            }
            let label = if app.ext.preparing {
                t(lang, "Hazırlanıyor…", "Preparing…")
            } else if path.is_some() {
                t(lang, "Yeniden hazırla", "Prepare again")
            } else {
                t(lang, "Eklentiyi hazırla", "Prepare the extension")
            };
            ui.add_enabled_ui(!app.ext.preparing, |ui| {
                // The step to do next has the main button.
                let button = if path.is_some() { secondary_button } else { primary_button };
                if button(ui, Some(icons::DOWNLOAD_SIMPLE), label, p).clicked() {
                    prepare(app, gecko);
                }
            });
        },
    );

    let state = match (&path, app.ext.added) {
        (None, _) => StepState::Todo,
        (Some(_), false) => StepState::Active,
        (Some(_), true) => StepState::Done,
    };
    let body = if gecko {
        t(
            lang,
            "Dosyayı Firefox'ta açın ve orada onaylayın.",
            "Open the file in Firefox and confirm there.",
        )
    } else if known {
        t(
            lang,
            "Eklentiler sayfasında Downlark kartındaki Yeniden yükle düğmesine basın.",
            "On the extensions page, press Reload on the Downlark card.",
        )
    } else {
        t(
            lang,
            "Tarayıcı klasörden yükler; adımları sırayla izleyin.",
            "The browser loads it from a folder; follow the steps in order.",
        )
    };
    step_card(
        ui,
        2,
        state,
        t(lang, "Tarayıcıya ekle", "Add to the browser"),
        body,
        p,
        |ui| {
            let Some(path) = &path else { return };
            if gecko {
                firefox_add(ui, app, chosen, path, p);
            } else {
                chromium_add(ui, app, chosen, known, path, p);
            }
            if !app.ext.added
                && primary_button(
                    ui,
                    Some(icons::CHECK),
                    t(lang, "Eklendi, test et", "Added, now test"),
                    p,
                )
                .clicked()
            {
                app.ext.added = true;
                start_test(app, chosen);
            }
        },
    );

    let state = match &outcome {
        Some(TestOutcome::Success(_)) => StepState::Done,
        Some(TestOutcome::TimedOut) => StepState::Error,
        Some(TestOutcome::Waiting(_)) => StepState::Active,
        None if app.ext.added => StepState::Active,
        None => StepState::Todo,
    };
    step_card(
        ui,
        3,
        state,
        t(lang, "Test et", "Test"),
        t(
            lang,
            "Tarayıcıda Downlark simgesine tıklayın.",
            "Click the Downlark icon in the browser.",
        ),
        p,
        |ui| match outcome {
            Some(outcome) => {
                let timed_out = matches!(outcome, TestOutcome::TimedOut);
                test_status(ui, lang, outcome, p);
                if timed_out && retry_button(ui, lang, p) {
                    start_test(app, chosen);
                }
            }
            None => {
                if secondary_button(
                    ui,
                    Some(icons::PLUGS_CONNECTED),
                    t(lang, "Testi başlat", "Start the test"),
                    p,
                )
                .clicked()
                {
                    app.ext.added = true;
                    start_test(app, chosen);
                }
            }
        },
    );
}

fn firefox_add(
    ui: &mut Ui,
    app: &mut MdmApp,
    browser: &str,
    path: &std::path::Path,
    p: &ThemePalette,
) {
    let lang = app.lang;
    let direct = browser == "firefox" && app.ext.has_firefox;
    text(
        ui,
        if direct {
            t(
                lang,
                "Zen veya Floorp için: Eklentiler sayfasında dişli menüsünden “Dosyadan eklenti kur” ile bu dosyayı seçin.",
                "For Zen or Floorp: on the add-ons page, choose “Install Add-on From File” in the gear menu and pick this file.",
            )
        } else {
            t(
                lang,
                "Eklentiler sayfasını (about:addons) açın, dişli menüsünden “Dosyadan eklenti kur” ile bu dosyayı seçin.",
                "Open the add-ons page (about:addons), choose “Install Add-on From File” in the gear menu and pick this file.",
            )
        },
        p.text_secondary,
    );
    ui.horizontal_wrapped(|ui| {
        if direct
            && secondary_button(
                ui,
                Some(icons::FIRE),
                t(lang, "Firefox'ta aç", "Open in Firefox"),
                p,
            )
            .clicked()
        {
            open_in_firefox(app, path.to_path_buf());
        }
        if let Some(dir) = path.parent() {
            if secondary_button(
                ui,
                Some(icons::FOLDER_OPEN),
                t(lang, "Klasörü aç", "Open folder"),
                p,
            )
            .clicked()
            {
                app.ext.host.open_folder(dir);
            }
        }
    });
}

fn extensions_address(browser: &str) -> &'static str {
    match browser {
        "edge" => "edge://extensions",
        "brave" => "brave://extensions",
        "vivaldi" => "vivaldi://extensions",
        _ => "chrome://extensions",
    }
}

fn chromium_add(
    ui: &mut Ui,
    app: &mut MdmApp,
    browser: &str,
    update: bool,
    path: &std::path::Path,
    p: &ThemePalette,
) {
    let lang = app.lang;
    let address = extensions_address(browser);
    let folder = path.display().to_string();
    let lines: Vec<String> = match (lang.is_en(), update) {
        (true, true) => vec![format!("1. Open {address}."), "2. Press Reload on Downlark.".into(),
            format!("No Downlark there? Switch on Developer mode, press “Load unpacked” and choose: {folder}")],
        (false, true) => vec![
            format!("1. {address} adresini açın."),
            "2. Downlark kartında Yeniden yükle'ye basın.".into(),
            format!("Kart yoksa geliştirici modunu açın, “Paketlenmemiş öğe yükle”ye basıp şunu seçin: {folder}"),
        ],
        (true, false) => vec![
            format!("1. Open {address}."),
            "2. Switch on Developer mode.".into(),
            "3. Press “Load unpacked”.".into(),
            format!("4. Choose this folder: {folder}"),
        ],
        (false, false) => vec![
            format!("1. {address} adresini açın."),
            "2. Geliştirici modunu açın.".into(),
            "3. “Paketlenmemiş öğe yükle”ye basın.".into(),
            format!("4. Şu klasörü seçin: {folder}"),
        ],
    };
    for line in lines {
        text(ui, line, p.text_primary);
    }
    ui.horizontal_wrapped(|ui| {
        if secondary_button(
            ui,
            Some(icons::COPY),
            t(lang, "Adresi kopyala", "Copy address"),
            p,
        )
        .clicked()
        {
            ui.ctx().copy_text(address.to_string());
        }
        if secondary_button(
            ui,
            Some(icons::FOLDER_OPEN),
            t(lang, "Klasörü aç", "Open folder"),
            p,
        )
        .clicked()
        {
            app.ext.host.open_folder(path);
        }
    });
}

#[derive(Clone)]
enum TestOutcome {
    Waiting(Duration),
    Success(String),
    TimedOut,
}

fn test_outcome(app: &MdmApp, now: Instant) -> Option<TestOutcome> {
    let test = app.ext.test.as_ref()?;
    let answered = app
        .manager
        .extension_link
        .lock()
        .hello_after(test.browser, test.mark)
        .map(|record| record.version.clone());
    let waited = now.saturating_duration_since(test.started);
    Some(match answered {
        Some(version) => TestOutcome::Success(version),
        None if waited >= TEST_TIMEOUT => TestOutcome::TimedOut,
        None => TestOutcome::Waiting(TEST_TIMEOUT - waited),
    })
}

fn test_status(ui: &mut Ui, lang: Lang, outcome: TestOutcome, p: &ThemePalette) {
    match outcome {
        TestOutcome::Waiting(left) => {
            // One wake for the timeout; a hello wakes the window by itself.
            ui.ctx().request_repaint_after(left);
            text(
                ui,
                t(
                    lang,
                    "Eklenti bekleniyor… Tarayıcıdaki Downlark simgesine tıklayın.",
                    "Waiting for the extension… Click the Downlark icon in the browser.",
                ),
                p.accent,
            );
        }
        TestOutcome::Success(version) => {
            let old = is_outdated(&version, APP_VERSION);
            let message = match (lang.is_en(), old) {
                (true, false) => format!("The extension answered (version {version})."),
                (false, false) => format!("Eklenti yanıt verdi (sürüm {version})."),
                (true, true) => format!(
                    "The extension answered, but version {version} is older than the app ({APP_VERSION})."
                ),
                (false, true) => format!(
                    "Eklenti yanıt verdi, ancak {version} sürümü uygulamadan ({APP_VERSION}) eski."
                ),
            };
            text(ui, message, if old { p.warning } else { p.success });
        }
        TestOutcome::TimedOut => {
            text(
                ui,
                t(
                    lang,
                    "Henüz yanıt yok. Şunları denetleyin:",
                    "No answer yet. Check these:",
                ),
                p.danger,
            );
            for line in [
                t(
                    lang,
                    "• Eklenti tarayıcıda yüklü ve açık mı?",
                    "• Is the extension installed and switched on in the browser?",
                ),
                t(
                    lang,
                    "• Downlark simgesine tıkladınız mı? Tarayıcıyı yeniden başlatıp deneyin.",
                    "• Did you click the Downlark icon? Restart the browser and try again.",
                ),
                t(
                    lang,
                    "• Gizli pencerede eklentiye ayrıca izin vermeniz gerekir.",
                    "• A private window needs its own permission for the extension.",
                ),
            ] {
                text(ui, line, p.text_primary);
            }
        }
    }
}

fn retry_button(ui: &mut Ui, lang: Lang, p: &ThemePalette) -> bool {
    secondary_button(
        ui,
        Some(icons::ARROWS_CLOCKWISE),
        t(lang, "Yeniden dene", "Try again"),
        p,
    )
    .clicked()
}

fn item_name(lang: Lang, item: Item) -> String {
    match item {
        Item::HostFile => t(lang, "Yardımcı program", "Helper program").into(),
        Item::FirefoxManifest => t(lang, "Firefox bağlantı dosyası", "Firefox connection file").into(),
        Item::ChromiumManifest => {
            t(lang, "Chromium bağlantı dosyası", "Chromium connection file").into()
        }
        Item::Registry(name) => {
            if lang.is_en() {
                format!("{name} registration")
            } else {
                format!("{name} kaydı")
            }
        }
    }
}

fn test_card(ui: &mut Ui, app: &mut MdmApp, seen: &Seen, p: &ThemePalette) {
    let lang = app.lang;
    let portable = app.ext.host.portable();
    let outcome = test_outcome(app, seen.now);
    let mut retry = None;
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::XS;
        title(ui, t(lang, "Bağlantı testi", "Connection test"), p);
        if app.ext.busy {
            text(ui, t(lang, "Denetleniyor…", "Checking…"), p.text_secondary);
        }
        if let Some(report) = &app.ext.report {
            for &(item, result) in &report.items {
                let (icon, word, color) = match result {
                    Outcome::Ok => (icons::CHECK, t(lang, "tamam", "fine"), p.success),
                    Outcome::Fixed => (icons::WRENCH, t(lang, "onarıldı", "fixed"), p.success),
                    Outcome::Broken => (icons::X, t(lang, "sorunlu", "not working"), p.danger),
                };
                ui.scope(|ui| {
                    // A text row, not a control row.
                    ui.spacing_mut().interact_size.y = 0.0;
                    ui.horizontal(|ui| {
                        ui.label(super::theme::icon_rich(icon, 13.0, color));
                        text(ui, format!("{}: {word}", item_name(lang, item)), color);
                    });
                });
            }
            if !report.all_good() {
                let next = if report.items.contains(&(Item::HostFile, Outcome::Broken)) {
                    t(
                        lang,
                        "Downlark'ı yeniden kurun veya arşivdeki tüm dosyaları çıkarın.",
                        "Reinstall Downlark, or unpack every file of the archive.",
                    )
                } else if portable {
                    t(
                        lang,
                        "Taşınabilir modda test bir şey yazmaz. “Bu bilgisayara kaydet”i kullanın.",
                        "In portable mode the test writes nothing. Use “Register on this computer”.",
                    )
                } else {
                    t(
                        lang,
                        "Tarayıcıları kapatıp yeniden deneyin. Ayrıntı aşağıdaki teknik bölümde.",
                        "Close the browsers and try again. Details are in the technical section below.",
                    )
                };
                text(ui, next, p.danger);
            }
        }
        let timed_out = matches!(outcome, Some(TestOutcome::TimedOut));
        if let Some(outcome) = outcome {
            test_status(ui, lang, outcome, p);
        }
        ui.horizontal(|ui| {
            if timed_out && !app.ext.busy && retry_button(ui, lang, p) {
                retry = app.ext.test.as_ref().map(|test| test.browser);
            }
            if secondary_button(ui, Some(icons::X), t(lang, "Kapat", "Close"), p).clicked() {
                app.ext.report = None;
                app.ext.test = None;
            }
        });
    });
    if let Some(browser) = retry {
        run(app, Action::Test(browser));
    }
}

fn ago(lang: Lang, seconds: u64) -> String {
    let (number, tr, en) = match seconds {
        0..=59 => return t(lang, "az önce", "just now").into(),
        60..=3599 => (seconds / 60, "dakika", "minute"),
        3600..=86_399 => (seconds / 3600, "saat", "hour"),
        _ => (seconds / 86_400, "gün", "day"),
    };
    if lang.is_en() {
        let plural = if number == 1 { "" } else { "s" };
        format!("{number} {en}{plural} ago")
    } else {
        format!("{number} {tr} önce")
    }
}

fn record_line(lang: Lang, record: &Record, now: Instant) -> String {
    let seconds = record.live_age(now).map_or_else(
        || u64::try_from(chrono::Utc::now().timestamp() - record.last_seen).unwrap_or(0),
        |age| age.as_secs(),
    );
    let when = ago(lang, seconds);
    let version = if record.version.is_empty() {
        "?"
    } else {
        &record.version
    };
    if lang.is_en() {
        format!("Version {version} · last seen {when}")
    } else {
        format!("Sürüm {version} · son görülme {when}")
    }
}

fn browser_cards(ui: &mut Ui, app: &mut MdmApp, seen: &Seen, p: &ThemePalette) {
    let lang = app.lang;
    let mut action = None;
    for b in &seen.browsers {
        let (state, color) = match b.state {
            State::Connected => (t(lang, "Bağlı", "Connected"), p.success),
            State::Outdated => (t(lang, "Güncelleme gerekli", "Update needed"), p.warning),
            State::Problem => (t(lang, "Bağlantı sorunu", "Connection problem"), p.warning),
            State::Waiting => (t(lang, "Bekleniyor", "Waiting"), p.text_secondary),
            State::Setup => (t(lang, "Henüz görülmedi", "Not seen yet"), p.text_muted),
        };
        let (label, next) = match b.state {
            State::Setup => (t(lang, "Kur", "Set up"), Action::Setup(b.id)),
            State::Outdated => (t(lang, "Güncelle", "Update"), Action::Update(b.id)),
            State::Problem => (t(lang, "Düzelt", "Fix"), Action::Test(b.id)),
            State::Connected | State::Waiting => (t(lang, "Test et", "Test"), Action::Test(b.id)),
        };
        card_frame(p)
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 120.0).max(160.0));
                        ui.spacing_mut().item_spacing.y = 1.0;
                        title(ui, b.name, p);
                        text(ui, state, color);
                        if let Some(record) = &b.record {
                            text(ui, record_line(lang, record, seen.now), p.text_secondary);
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(!app.ext.busy && !app.ext.preparing, |ui| {
                            let response = secondary_button(ui, None, label, p);
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::Button,
                                    true,
                                    format!("{label}: {}", b.name),
                                )
                            });
                            if response.clicked() {
                                // Fixing in portable mode is the explicit registration.
                                action = Some((next, b.state == State::Problem));
                            }
                        });
                    });
                });
            });
    }
    if let Some(record) = &seen.unknown {
        text(
            ui,
            format!(
                "{} · {}",
                t(
                    lang,
                    "Adını bildirmeyen bir tarayıcı",
                    "A browser that does not give its name"
                ),
                record_line(lang, record, seen.now)
            ),
            p.text_secondary,
        );
    }
    let missing: Vec<&str> = app
        .browsers_status
        .iter()
        .filter(|b| !b.installed)
        .map(|b| b.name)
        .collect();
    if !missing.is_empty() {
        let head = t(lang, "Kurulu olmayanlar", "Not installed");
        text(ui, format!("{head}: {}", missing.join(", ")), p.text_muted);
    }
    if let Some((next, problem)) = action {
        if problem && app.ext.host.portable() {
            repair(app, true);
            app.ext.setup = None;
            app.ext.scroll_to_flow = true;
        } else {
            run(app, next);
        }
    }
}

fn capture_settings(ui: &mut Ui, app: &mut MdmApp, p: &ThemePalette) {
    let lang = app.lang;
    let s = app.manager.settings.lock().clone();
    card_frame(p).show(ui, |ui| {
        section_label(ui, t(lang, "İNDİRME YAKALAMA", "DOWNLOAD CAPTURE"), p);
        ui.add_space(4.0);

        let mut on = s.capture_enabled;
        if toggle_row(
            ui,
            t(
                lang,
                "Tarayıcı indirmelerini yakala",
                "Capture browser downloads",
            ),
            t(
                lang,
                "Eklentinin gördüğü indirmeler tarayıcı yerine Downlark'ta iner.",
                "Downloads the extension sees run in Downlark instead of the browser.",
            ),
            &mut on,
            p,
        ) {
            app.save_instant_settings(|s| s.capture_enabled = on);
        }
        row_divider(ui, p);
        let mut on = s.confirm_browser_capture;
        if toggle_row(
            ui,
            t(
                lang,
                "Önce küçük bir pencerede sor",
                "Ask first in a small window",
            ),
            t(
                lang,
                "Ana pencere açılmadan küçük bir onay penceresi gösterilir.",
                "A small confirmation window appears without opening the main window.",
            ),
            &mut on,
            p,
        ) {
            app.save_instant_settings(|s| s.confirm_browser_capture = on);
        }
        row_divider(ui, p);
        let mut on = s.hold_to_capture;
        if toggle_row(
            ui,
            t(
                lang,
                "Yalnız Alt basılıyken yakala",
                "Capture only while holding Alt",
            ),
            t(
                lang,
                "Bu kapalıyken tam tersi geçerlidir: Alt basılı tutmak indirmeyi tarayıcıda bırakır.",
                "When this is off it works the other way: holding Alt keeps the download in the browser.",
            ),
            &mut on,
            p,
        ) {
            app.save_instant_settings(|s| s.hold_to_capture = on);
        }
        row_divider(ui, p);
        let mut on = s.allow_incognito_capture;
        if toggle_row(
            ui,
            t(
                lang,
                "Gizli sekmelerden de yakala",
                "Also capture from private tabs",
            ),
            t(
                lang,
                "Bu sekmelerin çerezleri diske yazılmaz.",
                "Their cookies are never written to disk.",
            ),
            &mut on,
            p,
        ) {
            app.save_instant_settings(|s| s.allow_incognito_capture = on);
        }

        ui.add_space(10.0);
        row_divider(ui, p);
        ui.add_space(6.0);
        number_field(
            ui,
            app,
            Field::MinCapture,
            t(lang, "En küçük boyut (KB)", "Smallest size (KB)"),
            None,
            (64, "KB"),
            p,
        );
        ui.add_space(4.0);
        let sites = t(
            lang,
            "Yakalanmayacak siteler (virgülle)",
            "Sites to leave alone (comma-separated)",
        );
        field_label(ui, sites, p);
        let hint = "example.com, bank.com";
        text_field(ui, app, Field::ExcludedSites, sites, hint, None, p);
    });
}

fn field_label(ui: &mut Ui, label: &str, p: &ThemePalette) {
    ui.label(
        RichText::new(label)
            .size(text_size::SMALL)
            .color(p.text_secondary),
    );
}

fn technical_details(ui: &mut Ui, app: &mut MdmApp, seen: &Seen, p: &ThemePalette) {
    let lang = app.lang;
    let open = app.ext.details_open;
    let caret = if open {
        icons::CARET_DOWN
    } else {
        icons::CARET_RIGHT
    };
    if secondary_button(
        ui,
        Some(caret),
        t(lang, "Teknik ayrıntılar", "Technical details"),
        p,
    )
    .clicked()
    {
        app.ext.details_open = !open;
    }
    if !app.ext.details_open {
        return;
    }
    let yes_no = |v: bool| {
        if v {
            t(lang, "evet", "yes")
        } else {
            t(lang, "hayır", "no")
        }
    };
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        section_label(
            ui,
            t(lang, "NATIVE HOST KAYITLARI", "NATIVE HOST REGISTRATION"),
            p,
        );
        for b in app.browsers_status.iter().filter(|b| b.installed) {
            let BrowserRegistrationStatus {
                name,
                registered,
                host_exists,
                manifest_path,
                ..
            } = b;
            let path = manifest_path.as_deref().unwrap_or("-");
            text(
                ui,
                if lang.is_en() {
                    format!(
                        "{name}: registered {}, host file {} · {path}",
                        yes_no(*registered),
                        yes_no(*host_exists)
                    )
                } else {
                    format!(
                        "{name}: kayıtlı {}, host dosyası {} · {path}",
                        yes_no(*registered),
                        yes_no(*host_exists)
                    )
                },
                p.text_primary,
            );
        }
        let manifest_dir = app.ext.host.manifest_dir();
        let extension_dir = app.ext.host.extension_dir();
        for (label, dir, button) in [
            (
                t(lang, "Manifest klasörü", "Manifest folder"),
                manifest_dir,
                t(lang, "Manifest klasörünü aç", "Open manifest folder"),
            ),
            (
                t(lang, "Eklenti klasörü", "Extension folder"),
                extension_dir,
                t(lang, "Eklenti klasörünü aç", "Open extension folder"),
            ),
        ] {
            text(ui, format!("{label}: {}", dir.display()), p.text_secondary);
            if secondary_button(ui, Some(icons::FOLDER_OPEN), button, p).clicked() {
                app.ext.host.open_folder(&dir);
            }
        }
        let hellos = seen.hellos;
        text(
            ui,
            if lang.is_en() {
                format!("Hello messages since start: {hellos}")
            } else {
                format!("Açılıştan beri hello iletisi: {hellos}")
            },
            p.text_secondary,
        );
        let error = app
            .ext
            .report
            .as_ref()
            .and_then(|r| r.error.as_deref())
            .or_else(|| {
                let prepared = app.ext.prepared.as_ref()?;
                prepared.result.as_ref().err().map(String::as_str)
            });
        if let Some(error) = error {
            let head = t(lang, "Son hata", "Last error");
            text(ui, format!("{head}: {error}"), p.danger);
        }
        row_divider(ui, p);
        let ids = t(
            lang,
            "Ek izinli Chromium eklenti kimlikleri (virgülle)",
            "Extra allowed Chromium extension IDs (comma-separated)",
        );
        field_label(ui, ids, p);
        text_field(ui, app, Field::ExtraIds, ids, "32 chars (a-p)", None, p);
        // The portable card above has its own.
        if !app.ext.host.portable() {
            row_divider(ui, p);
            ui.add_enabled_ui(!app.ext.busy, |ui| {
                ui.horizontal_wrapped(|ui| remove_control(ui, app, p));
            });
        }
        removed_note(ui, app, p);
    });
}

fn start_test(app: &mut MdmApp, browser: &'static str) {
    let mark = app.manager.extension_link.lock().hellos;
    app.ext.test = Some(Test {
        browser,
        mark,
        started: Instant::now(),
    });
}

/// Checks the connection in the background; `write` also fixes it.
fn repair(app: &mut MdmApp, write: bool) {
    if app.ext.busy {
        return;
    }
    app.ext.busy = true;
    app.ext.report = None;
    app.ext.removed = None;
    let host = app.ext.host.clone();
    let extra = app.manager.settings.lock().extra_chromium_ids.clone();
    app.spawn_blocking_event(move || {
        let report = check_and_repair(host.as_ref(), &extra, write);
        UiEvent::ExtensionRepaired {
            report,
            browsers: host.detect(),
        }
    });
}

fn unregister(app: &mut MdmApp) {
    app.ext.busy = true;
    app.ext.removed = None;
    app.ext.report = None;
    app.ext.test = None;
    let host = app.ext.host.clone();
    app.spawn_blocking_event(move || UiEvent::ExtensionRemoved {
        result: host.unregister(),
        browsers: host.detect(),
    });
}

/// Puts the extension files in place, registering first unless portable.
fn prepare(app: &mut MdmApp, gecko: bool) {
    if app.ext.preparing {
        return;
    }
    app.ext.preparing = true;
    app.ext.prepared = None;
    let host = app.ext.host.clone();
    let release = app.update.release.clone();
    let proxy = app.manager.resolve_settings_proxy();
    let extra = app.manager.settings.lock().extra_chromium_ids.clone();
    let register = !host.portable();
    app.spawn_event(async move {
        let machine = host.clone();
        let browsers = tokio::task::spawn_blocking(move || {
            if register {
                check_and_repair(machine.as_ref(), &extra, true);
            }
            machine.detect()
        })
        .await
        .ok();
        let result = host.prepare(gecko, release, proxy).await;
        UiEvent::ExtensionPrepared {
            prepared: Prepared { gecko, result },
            browsers,
        }
    });
}

fn open_in_firefox(app: &mut MdmApp, xpi: PathBuf) {
    let host = app.ext.host.clone();
    app.spawn_blocking_event(move || UiEvent::ExtensionOpened(host.open_in_firefox(&xpi)));
}
