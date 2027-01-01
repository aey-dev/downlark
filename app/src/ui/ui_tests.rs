//! UI tests on `egui_kittest`: the real pages over a temporary database with
//! fixed rows, and the shared widgets driven by keyboard and AccessKit.
//!
//! No window, theme watcher, registry write or network is involved. Set
//! `DOWNLARK_UI_SHOTS=<dir>` to also render every page to PNG (needs a GPU adapter).

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use egui::{Key, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;

use super::extension_host::fake::FakeHost;
use super::extension_host::BrowserHost;
use super::settings::Target;
use super::settings_model::{Field, Item, Section};
use super::widgets::{self, BannerKind, StepState};
use super::*;
use crate::engine::persist::Store;

/// Two renderers at once crash some GPU drivers.
static RENDERING: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Fixture {
    /// Stands in for the registry, the manifest files and the browsers.
    host: Arc<FakeHost>,
    manager: Arc<QueueManager>,
    _runtime: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new(theme: &str, language: &str) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let settings = Settings {
            download_dir: dir.path().to_string_lossy().into_owned(),
            theme_mode: theme.into(),
            language: language.into(),
            ui_motion: "reduced".into(),
            clipboard_watch: false,
            ..Settings::default()
        };
        let store = Store::open(&dir.path().join("mdm.sqlite")).expect("store");
        let manager = QueueManager::new(store, settings, runtime.handle().clone(), Arc::new(|| {}))
            .expect("manager");
        let host = Arc::new(FakeHost::default());
        host.registered.store(true, Ordering::SeqCst);
        Self {
            host,
            manager,
            _runtime: runtime,
            _dir: dir,
        }
    }

    fn app(&self, ctx: &egui::Context) -> MdmApp {
        let (event_tx, event_rx) = mpsc::channel();
        let bridge = Arc::new(UiBridge {
            egui_ctx: Mutex::new(None),
            hwnd: AtomicIsize::new(0),
            window_visible: AtomicBool::new(true),
            show_requested: Arc::new(AtomicBool::new(false)),
            force_quit: AtomicBool::new(false),
            needs_reveal_sync: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            snapshot_dirty: AtomicBool::new(false),
            progress_open: AtomicBool::new(false),
            event_tx: event_tx.clone(),
            tray: Mutex::new(None),
            manager: self.manager.clone(),
            last_tray_update: Mutex::new(None),
            last_tray_tooltip: Mutex::new(String::new()),
        });
        let mut app = MdmApp::from_parts(
            ctx,
            0,
            self.manager.clone(),
            bridge,
            Arc::new(AtomicBool::new(false)),
            event_tx,
            event_rx,
            false,
            HostState {
                system_light: false,
                system_animations: true,
                browsers_status: self.host.detect(),
                host_found: self.host.host_exe().is_some(),
                has_firefox: self.host.has_firefox(),
                browser_host: self.host.clone(),
            },
        );
        app.snapshot = rows();
        app
    }
}

fn rows() -> Vec<DownloadView> {
    let row = |n: u32, filename: &str, status: &str, downloaded: u64, total: Option<u64>| {
        let url = format!("https://example.test/files/{filename}");
        DownloadView {
            id: format!("row-{n}"),
            url: url.clone(),
            filename: filename.into(),
            dest_path: format!("downloads/{filename}"),
            total_size: total,
            downloaded,
            status: status.into(),
            error: (status == "error").then(|| "HTTP 404".to_string()),
            connections: 8,
            speed_bps: if status == "downloading" {
                4_500_000
            } else {
                0
            },
            eta_secs: (status == "downloading").then_some(95),
            created_at: 1_700_000_000 + i64::from(n),
            queue_id: None,
            category_id: None,
            expected_checksum: None,
            error_title: None,
            error_solution: None,
            error_action: None,
            priority: 0,
            total_speed_ready: status == "downloading",
            auto_retry: false,
            speed_limit_bps: 0,
            final_url: url,
            source_url: None,
            content_type: None,
            accept_ranges: true,
            etag: None,
            last_modified: None,
            completed_at: (status == "completed").then_some(1_700_000_100),
            media_meta_json: None,
        }
    };
    const MB: u64 = 1024 * 1024;
    vec![
        row(
            1,
            "linux-image.iso",
            "downloading",
            640 * MB,
            Some(1500 * MB),
        ),
        row(2, "holiday-video.mp4", "paused", 120 * MB, Some(480 * MB)),
        row(3, "broken-setup.exe", "error", 3 * MB, Some(90 * MB)),
        row(4, "annual-report.pdf", "completed", 12 * MB, Some(12 * MB)),
        row(5, "music-collection.zip", "queued", 0, Some(700 * MB)),
        row(6, "stream-without-size.bin", "downloading", 55 * MB, None),
    ]
}

/// The main window at `size`, on `fixture`.
fn app_harness<'a>(
    fixture: &'a Fixture,
    size: Vec2,
    theme: egui::Theme,
) -> Harness<'a, Option<MdmApp>> {
    Harness::builder()
        .with_size(size)
        .with_theme(theme)
        .with_os(egui::os::OperatingSystem::Windows)
        // The pages that still await their rewrite have unnamed controls.
        .with_accessibility_check(false)
        .with_context_setup(theme::install_fonts)
        .build_ui_state(
            move |ui, app: &mut Option<MdmApp>| {
                let app = app.get_or_insert_with(|| fixture.app(ui.ctx()));
                // The harness wraps this in a margin; the real window has none.
                let rect = ui.ctx().content_rect();
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    ui.set_clip_rect(rect);
                    app.draw_main(ui);
                });
            },
            None,
        )
}

#[test]
fn every_page_renders_in_both_themes_languages_and_sizes() {
    let shots = std::env::var_os("DOWNLARK_UI_SHOTS").map(PathBuf::from);
    if let Some(dir) = &shots {
        std::fs::create_dir_all(dir).expect("shot dir");
    }
    let mut can_render = true;
    let _one_renderer = RENDERING.lock().unwrap_or_else(|e| e.into_inner());

    for (theme_name, theme) in [("dark", egui::Theme::Dark), ("light", egui::Theme::Light)] {
        for language in ["tr", "en"] {
            let fixture = Fixture::new(theme_name, language);
            for (width, height) in [(1100.0, 700.0), (760.0, 560.0)] {
                let mut harness = app_harness(&fixture, Vec2::new(width, height), theme);
                let mut pages = vec![
                    ("downloads".to_string(), NavSection::Downloads, 0),
                    ("scheduler".to_string(), NavSection::Scheduler, 0),
                    ("extension".to_string(), NavSection::Extension, 0),
                    ("updates".to_string(), NavSection::Updates, 0),
                ];
                pages.extend(
                    (0..Section::ALL.len())
                        .map(|tab| (format!("settings-{tab}"), NavSection::Settings, tab)),
                );
                pages.extend(
                    ["empty", "inspector", "new-download", "toasts"]
                        .map(|name| (name.to_string(), NavSection::Downloads, 0)),
                );
                for (name, nav, tab) in pages {
                    let app = harness.state_mut().as_mut().expect("app");
                    app.nav = nav;
                    app.settings_page.section = Section::ALL[tab];
                    app.snapshot = rows();
                    app.selected_id = None;
                    app.selected_ids.clear();
                    app.new_dialog.open = false;
                    app.toasts.clear();
                    match name.as_str() {
                        "empty" => app.snapshot.clear(),
                        "inspector" => {
                            app.inspector_open = true;
                            app.select_single_row("row-3", false);
                        }
                        "new-download" => app.open_new_dialog(),
                        "toasts" => {
                            app.push_toast(ToastKind::Info, "Bağlantı panoya kopyalandı.");
                            app.push_toast(ToastKind::Success, "Download finished: annual-report.pdf");
                            app.push_toast(
                                ToastKind::Error,
                                "The server refused the connection while the download was running.",
                            );
                        }
                        _ => {}
                    }
                    harness.run_steps(3);
                    let Some(dir) = shots.as_ref().filter(|_| can_render) else {
                        continue;
                    };
                    // Creating the renderer panics when there is no adapter.
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        harness.render()
                    })) {
                        Ok(Ok(image)) => {
                            let file = format!("{name}-{theme_name}-{language}-{width}.png");
                            image.save(dir.join(file)).expect("save shot");
                        }
                        _ => {
                            can_render = false;
                            eprintln!("no usable GPU adapter; skipping screenshots");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn motion_choice_in_appearance_is_applied_and_saved() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = app_harness(&fixture, Vec2::new(1100.0, 700.0), egui::Theme::Dark);
    let app = harness.state_mut().as_mut().expect("app");
    app.nav = NavSection::Settings;
    app.settings_page.section = Section::Appearance;
    harness.run_steps(3);
    assert!(motion::is_reduced(&harness.ctx));

    harness.get_by_label("Full").click();
    harness.run_steps(3);
    let app = harness.state_mut().as_mut().expect("app");
    assert_eq!(app.motion_pref, MotionPref::Full);
    assert!(app.needs_chrome_apply);
    // What `logic` does on the next pass.
    app.needs_chrome_apply = false;
    let ctx = harness.ctx.clone();
    harness.state_mut().as_mut().expect("app").motion_pref = MotionPref::Reduced;
    harness
        .state_mut()
        .as_mut()
        .expect("app")
        .apply_palette(&ctx);
    assert!(motion::is_reduced(&ctx));
    assert_eq!(ctx.global_style().animation_time, 0.0);
    assert_eq!(fixture.manager.settings.lock().ui_motion, "full");
}

#[test]
fn motion_setting_round_trips_and_rejects_unknown_values() {
    let mut map = std::collections::BTreeMap::new();
    assert_eq!(Settings::from_map(&map).ui_motion, "system");
    map.insert("ui_motion".to_string(), "Reduced".to_string());
    let settings = Settings::from_map(&map);
    assert_eq!(settings.ui_motion, "reduced");
    assert!(settings
        .to_map()
        .contains(&("ui_motion", "reduced".to_string())));
    map.insert("ui_motion".to_string(), "spinning".to_string());
    assert_eq!(Settings::from_map(&map).ui_motion, "system");
}

#[derive(Default)]
struct Widgets {
    connections: u64,
    pending: Option<String>,
    enabled: bool,
    saved: u32,
}

fn widget_harness(state: Widgets) -> Harness<'static, Widgets> {
    let palette = ThemePalette::build(true, AccentPreset::parse("blue"), false);
    Harness::builder()
        .with_size(Vec2::new(760.0, 640.0))
        .with_os(egui::os::OperatingSystem::Windows)
        .with_context_setup(move |ctx| {
            theme::install_fonts(ctx);
            theme::apply_egui_style(ctx, &palette);
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique("mdm_lang_en"), true));
        })
        .build_ui_state(
            move |ui, state: &mut Widgets| {
                let p = &palette;
                widgets::page_header(ui, "Page", Some("Subtitle"), p, |ui| {
                    if widgets::primary_button(ui, None, "Save", p).clicked() {
                        state.saved += 1;
                    }
                });
                widgets::setting_row(ui, "Parallel parts", Some("Per download."), p, |ui| {
                    let (_, commit) = widgets::number_stepper(
                        ui,
                        "connections",
                        "Connections",
                        state.connections,
                        &mut state.pending,
                        1..=16,
                        1,
                        "parts",
                        p,
                    );
                    // The owner refuses what is out of range and keeps the text.
                    if let Some(n) = commit.and_then(|t| t.parse().ok()) {
                        if (1..=16).contains(&n) {
                            state.connections = n;
                            state.pending = None;
                        }
                    }
                });
                widgets::setting_row(ui, "Notifications", None, p, |ui| {
                    widgets::toggle_switch_labelled(ui, &mut state.enabled, "Notifications on", p);
                });
                widgets::status_banner(ui, BannerKind::Warning, "Careful", Some("Body"), p, |ui| {
                    widgets::secondary_button(ui, None, "Retry", p);
                    widgets::danger_button(ui, None, "Remove", p);
                });
                widgets::step_card(ui, 1, StepState::Done, "Install", "Body", p, |ui| {
                    widgets::filter_chip(ui, "All", 3, true, p);
                    widgets::segmented_tabs(ui, &["One", "Two"], &mut 0, p);
                    widgets::draw_checkbox(ui, &mut true, "Agreed", p);
                });
            },
            state,
        )
}

#[test]
fn stepper_buttons_stay_in_range_and_typing_is_left_to_the_owner() {
    let mut harness = widget_harness(Widgets {
        connections: 15,
        ..Widgets::default()
    });
    harness.run();

    harness.get_by_label("Increase Connections").click();
    harness.run();
    harness.get_by_label("Increase Connections").click();
    harness.run();
    assert_eq!(harness.state().connections, 16);
    harness.get_by_label("Decrease Connections").click();
    harness.run();
    assert_eq!(harness.state().connections, 15);

    for (typed, expected) in [("99", 15), ("0", 15), ("7", 7), ("abc", 7)] {
        harness.get_by_label("Connections").focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        harness.run();
        harness.get_by_label("Connections").type_text(typed);
        harness.run();
        harness.key_press(Key::Enter);
        harness.run();
        assert_eq!(harness.state().connections, expected, "typed {typed:?}");
    }

    // Leaving the field commits as well.
    harness.get_by_label("Connections").focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    harness.get_by_label("Connections").type_text("12");
    harness.run();
    harness.get_by_label("Save").focus();
    harness.run();
    assert_eq!(harness.state().connections, 12);
}

#[test]
fn cards_and_banners_hold_their_controls_in_the_accessibility_tree() {
    let mut harness = widget_harness(Widgets::default());
    harness.run();

    for (control, container) in [("Retry", "Careful"), ("Agreed", "Step 1: Install (done)")] {
        let mut names = Vec::new();
        let mut node = harness.get_by_label(control).accesskit_node().parent();
        while let Some(current) = node {
            names.extend(current.label());
            node = current.parent();
        }
        assert!(names.iter().any(|name| name == container), "{control}: {names:?}");
    }
}

#[test]
fn toggle_and_button_work_by_name_and_from_the_keyboard() {
    let mut harness = widget_harness(Widgets::default());
    harness.run();

    harness.get_by_label("Notifications on").click();
    harness.run();
    assert!(harness.state().enabled);
    harness.get_by_label("Notifications on").focus();
    harness.run();
    harness.key_press(Key::Space);
    harness.run();
    assert!(!harness.state().enabled);

    harness.get_by_label("Save").click();
    harness.run();
    harness.get_by_label("Save").focus();
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    assert_eq!(harness.state().saved, 2);
}

#[test]
fn tab_moves_focus_to_the_first_control() {
    let mut harness = widget_harness(Widgets::default());
    harness.run();
    harness.key_press(Key::Tab);
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    assert_eq!(harness.state().saved, 1);
}

const WIDE: Vec2 = Vec2::new(1100.0, 700.0);
const NARROW: Vec2 = Vec2::new(760.0, 560.0);

fn state<'a>(harness: &'a mut Harness<'_, Option<MdmApp>>) -> &'a mut MdmApp {
    harness.state_mut().as_mut().expect("app")
}

fn press(harness: &mut Harness<'_, Option<MdmApp>>, name: &str) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, name)
        .click();
    harness.run_steps(3);
}

fn has_button(harness: &Harness<'_, Option<MdmApp>>, name: &str) -> bool {
    harness
        .query_by_role_and_label(egui::accesskit::Role::Button, name)
        .is_some()
}

fn release(version: &str) -> crate::updater::ReleaseInfo {
    crate::updater::ReleaseInfo {
        tag: format!("v{version}"),
        version: crate::updater::SemVer::parse(version),
        html_url: "https://example.test/releases".into(),
        notes_truncated: false,
        published_at: None,
        notes: String::new(),
        sha256sums_url: None,
        app_zip: None,
        portable_zip: None,
        firefox_xpi: None,
        chromium_zip: None,
    }
}

#[test]
fn each_rail_icon_opens_its_page() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = app_harness(&fixture, WIDE, egui::Theme::Dark);
    harness.run_steps(3);
    state(&mut harness).snapshot = rows();
    harness.run_steps(1);
    for (name, nav) in [
        ("Scheduler", NavSection::Scheduler),
        ("Extension", NavSection::Extension),
        ("Updates", NavSection::Updates),
        ("Settings", NavSection::Settings),
    ] {
        press(&mut harness, name);
        assert_eq!(state(&mut harness).nav, nav);
        assert!(!has_button(&harness, "All downloads"), "panel on {name}");
    }
    // The name also carries the active-download badge.
    press(&mut harness, "Downloads, 2 active");
    assert_eq!(state(&mut harness).nav, NavSection::Downloads);
    assert!(has_button(&harness, "All downloads"));
}

#[test]
fn side_panel_can_be_hidden_and_shown() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = app_harness(&fixture, WIDE, egui::Theme::Dark);
    harness.run_steps(3);
    assert!(has_button(&harness, "All downloads"));
    press(&mut harness, "Hide side panel");
    assert!(!state(&mut harness).sidebar_open);
    assert!(!has_button(&harness, "All downloads"));
    press(&mut harness, "Show side panel");
    assert!(state(&mut harness).sidebar_open);
    assert!(has_button(&harness, "All downloads"));
}

#[test]
fn narrow_window_hides_the_panel_without_changing_the_saved_choice() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = app_harness(&fixture, NARROW, egui::Theme::Dark);
    harness.run_steps(3);
    assert!(!has_button(&harness, "All downloads"));
    assert!(state(&mut harness).sidebar_open);
    press(&mut harness, "Show side panel");
    assert!(has_button(&harness, "All downloads"));
    press(&mut harness, "Hide side panel");
    assert!(!has_button(&harness, "All downloads"));
    assert!(state(&mut harness).sidebar_open);
}

#[test]
fn window_state_without_the_panel_key_opens_the_panel() {
    for (json, open) in [
        (r#"{"w":1100,"h":700,"inspectorOpen":false}"#, true),
        (r#"{"sidebarOpen":false}"#, false),
    ] {
        let fixture = Fixture::new("dark", "en");
        fixture.manager.settings.lock().window_state_json = json.into();
        let mut harness = app_harness(&fixture, WIDE, egui::Theme::Dark);
        harness.run_steps(3);
        assert_eq!(state(&mut harness).sidebar_open, open, "{json}");
        assert_eq!(has_button(&harness, "All downloads"), open, "{json}");
    }
}

#[test]
fn a_newer_release_is_named_on_the_updates_icon() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = app_harness(&fixture, WIDE, egui::Theme::Dark);
    harness.run_steps(3);
    let marked = "Updates, new version available: v999.0.0";
    assert!(has_button(&harness, "Updates"));
    state(&mut harness).update.release = Some(release("0.0.1"));
    harness.run_steps(2);
    assert!(has_button(&harness, "Updates"));
    state(&mut harness).update.release = Some(release("999.0.0"));
    harness.run_steps(2);
    assert!(has_button(&harness, marked));
    assert!(!has_button(&harness, "Updates"));
}

#[test]
fn ctrl_f_returns_to_downloads_from_pages_without_a_list() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = app_harness(&fixture, WIDE, egui::Theme::Dark);
    for nav in [
        NavSection::Scheduler,
        NavSection::Extension,
        NavSection::Updates,
        NavSection::Settings,
    ] {
        state(&mut harness).nav = nav.clone();
        harness.run_steps(3);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, Key::F);
        harness.run_steps(3);
        assert_eq!(state(&mut harness).nav, NavSection::Downloads, "{nav:?}");
    }
    let queue = NavSection::Queue("main".into());
    state(&mut harness).nav = queue.clone();
    harness.run_steps(3);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, Key::F);
    harness.run_steps(3);
    assert_eq!(state(&mut harness).nav, queue);
}

#[test]
fn page_transition_stops_repainting_when_it_ends() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = app_harness(&fixture, WIDE, egui::Theme::Dark);
    harness.run_steps(3);
    let ctx = harness.ctx.clone();
    state(&mut harness).motion_pref = MotionPref::Full;
    state(&mut harness).apply_palette(&ctx);
    press(&mut harness, "Updates");
    harness.run_steps(120);
    assert!(!harness.ctx.has_requested_repaint());
}

#[test]
fn extension_page_fields_follow_the_same_saving_rule() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = app_harness(&fixture, TALL, egui::Theme::Dark);
    harness.run_steps(3);
    press(&mut harness, "Extension");
    assert!(!has_button(&harness, "Save"));

    type_into_box(&mut harness, "Smallest size (KB)", "321");
    assert_ne!(fixture.manager.settings.lock().min_capture_size_kb, 321);
    enter(&mut harness);
    assert_eq!(fixture.manager.settings.lock().min_capture_size_kb, 321);

    // Leaving the page keeps a finished but unconfirmed box.
    type_into_box(
        &mut harness,
        "Sites to leave alone (comma-separated)",
        "bank.example",
    );
    state(&mut harness).navigate_to(NavSection::Downloads);
    assert_eq!(fixture.manager.settings.lock().excluded_sites, ["bank.example"]);

    state(&mut harness).navigate_to(NavSection::Extension);
    state(&mut harness).ext.details_open = true;
    harness.run_steps(3);
    let ids = "Extra allowed Chromium extension IDs (comma-separated)";
    type_into_box(&mut harness, ids, "nonsense");
    enter(&mut harness);
    assert!(shows(&harness, "nonsense"));
    assert!(fixture.manager.settings.lock().extra_chromium_ids.is_empty());
    assert!(!fixture.host.calls.lock().iter().any(|c| c.starts_with("renew")));

    let id = "abcdefghijklmnopabcdefghijklmnop";
    type_into_box(&mut harness, ids, id);
    enter(&mut harness);
    assert_eq!(fixture.manager.settings.lock().extra_chromium_ids, [id]);
    assert!(fixture.host.calls.lock().contains(&format!("renew {id}")));
}

/// The main window with `rows` in the list.
fn list_harness<'a>(
    fixture: &'a Fixture,
    size: Vec2,
    rows: Vec<DownloadView>,
) -> Harness<'a, Option<MdmApp>> {
    let mut harness = app_harness(fixture, size, egui::Theme::Dark);
    harness.run_steps(3);
    state(&mut harness).snapshot = rows;
    harness.run_steps(3);
    harness
}

fn list_row<'h>(
    harness: &'h Harness<'_, Option<MdmApp>>,
    name: &'h str,
) -> egui_kittest::Node<'h> {
    harness
        .query_all_by_label_contains(name)
        .find(|node| node.accesskit_node().role() == egui::accesskit::Role::ListItem)
        .expect("row")
}

fn row_rect(harness: &Harness<'_, Option<MdmApp>>, filename: &str) -> egui::Rect {
    list_row(harness, filename).rect()
}

/// Engine operations that finished since the last call. The rows are unknown to
/// the engine, so nothing is started; each still reports back once.
fn engine_calls(fixture: &Fixture, harness: &mut Harness<'_, Option<MdmApp>>) -> usize {
    let mut done = 0;
    let until = std::time::Instant::now() + std::time::Duration::from_millis(1000);
    while std::time::Instant::now() < until {
        fixture
            ._runtime
            .block_on(async { tokio::time::sleep(std::time::Duration::from_millis(5)).await });
        while let Ok(event) = state(harness).event_rx.try_recv() {
            done += usize::from(matches!(event, UiEvent::RefreshNeeded));
        }
    }
    done
}

fn failing(error: &str) -> Vec<DownloadView> {
    let mut list = rows();
    list[2].error = Some(error.into());
    list
}

#[test]
fn error_row_shows_reason_and_solution_and_runs_its_action() {
    use crate::engine::errors::{describe_error_text_lang, ErrorAction};
    use crate::i18n::Lang;

    let fixture = Fixture::new("dark", "en");
    for (error, expected) in [
        ("HTTP 500", ErrorAction::Retry),
        ("HTTP 404", ErrorAction::RefreshLink),
        ("HTTP 407", ErrorAction::EditAuth),
        ("HTTP 401", ErrorAction::EditAuth),
    ] {
        let mut harness = list_harness(&fixture, WIDE, failing(error));
        let lang: Lang = state(&mut harness).lang;
        let guidance = describe_error_text_lang(error, lang);
        assert_eq!(guidance.action, expected, "{error}");
        row_rect(&harness, &format!("broken-setup.exe, Error, {}", guidance.title));
        harness.get_by_label(&guidance.solution);
        let (label, _) = row_error::action_button(expected, lang).expect("button");
        press(&mut harness, label);
        match expected {
            ErrorAction::Retry => {
                assert_eq!(engine_calls(&fixture, &mut harness), 1, "retry");
            }
            ErrorAction::RefreshLink => {
                let modal = &state(&mut harness).refresh_modal;
                assert!(modal.open);
                assert_eq!(modal.target_id, "row-3");
            }
            _ => {
                let modal = state(&mut harness).auth_modal.clone().expect("auth modal");
                assert_eq!(modal.0, "row-3");
                assert_eq!(modal.3, error.contains("407"), "proxy or server");
            }
        }
    }
}

#[test]
fn banner_credentials_keep_the_proxy_flag() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = list_harness(&fixture, WIDE, rows());
    for (error, proxy) in [("HTTP 407", true), ("HTTP 401", false)] {
        let app = state(&mut harness);
        app.auth_modal = None;
        app.set_error_banner_for(Some("row-3".into()), error);
        app.execute_error_banner_action(crate::engine::errors::ErrorAction::EditAuth);
        assert_eq!(app.auth_modal.as_ref().map(|m| m.3), Some(proxy));
    }
}

#[test]
fn banner_is_left_out_only_while_the_failed_row_is_listed() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = list_harness(&fixture, WIDE, rows());
    state(&mut harness).set_error_banner_for(Some("row-3".into()), "HTTP 404");
    harness.run_steps(3);
    assert!(!has_button(&harness, "Close"));
    state(&mut harness).status_filter = "completed".into();
    harness.run_steps(3);
    assert!(has_button(&harness, "Close"));
    // An error with no row of its own is always shown.
    state(&mut harness).status_filter = "all".into();
    state(&mut harness).set_error_banner_for(None, "HTTP 404");
    harness.run_steps(3);
    assert!(has_button(&harness, "Close"));
}

#[test]
fn hover_moves_nothing_in_a_row() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = list_harness(&fixture, NARROW, failing("HTTP 404"));
    let rects = |harness: &Harness<'_, Option<MdmApp>>| {
        let mut all: Vec<String> = harness
            .query_all_by_role(egui::accesskit::Role::Button)
            .chain(harness.query_all_by_role(egui::accesskit::Role::Label))
            .chain(harness.query_all_by_role(egui::accesskit::Role::ListItem))
            .map(|node| format!("{:?}", node.rect()))
            .collect();
        all.sort();
        all
    };
    let before = rects(&harness);
    for name in ["linux-image.iso", "broken-setup.exe"] {
        let center = row_rect(&harness, name).center();
        harness.hover_at(center);
        harness.run_steps(8);
        // A tooltip may be added; nothing that was there may move.
        let after = rects(&harness);
        assert!(before.iter().all(|r| after.contains(r)), "{name} moved");
    }
}

#[test]
fn long_list_draws_only_visible_rows_and_ends_on_a_whole_row() {
    let fixture = Fixture::new("dark", "en");
    let template = rows()[1].clone();
    let many: Vec<DownloadView> = (0..250)
        .map(|n| DownloadView {
            id: format!("many-{n}"),
            filename: format!("file-{n:03}.bin"),
            created_at: 1_700_000_000 + n,
            ..template.clone()
        })
        .collect();
    let mut harness = list_harness(&fixture, WIDE, many);
    let last = state(&mut harness)
        .filtered_sorted_items()
        .last()
        .expect("rows")
        .filename
        .clone();
    let point = row_rect(&harness, "file-249").center();
    harness.hover_at(point);
    harness.run_steps(2);
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, -100_000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run_steps(60);
    let drawn = harness
        .query_all_by_role(egui::accesskit::Role::ListItem)
        .count();
    assert!(drawn < 15, "{drawn} rows drawn");
    let rect = row_rect(&harness, &last);
    let content = harness.ctx.content_rect();
    assert_eq!(rect.height(), 78.0);
    assert!(rect.bottom() <= content.bottom(), "{rect:?} in {content:?}");
    let before = rect;
    harness.run_steps(5);
    assert_eq!(row_rect(&harness, &last), before, "scroll position jumps");
}

#[test]
fn same_toast_is_renewed_and_hover_stops_its_clock() {
    use std::time::{Duration, Instant};
    let age = Duration::from_secs(30);
    let fixture = Fixture::new("dark", "en");
    let mut harness = list_harness(&fixture, WIDE, rows());
    let app = state(&mut harness);
    app.push_toast(ToastKind::Info, "Copied");
    app.push_toast(ToastKind::Info, "Copied");
    assert_eq!(app.toasts.len(), 1);
    harness.run_steps(3);
    let point = harness.get_by_label("Copied").rect().center();
    harness.hover_at(point);
    harness.run_steps(3);
    let past = Instant::now().checked_sub(age).expect("uptime");
    state(&mut harness).toasts[0].created_at = past;
    harness.run_steps(3);
    assert_eq!(state(&mut harness).toasts.len(), 1, "expired under the pointer");
    harness.hover_at(egui::pos2(2.0, 2.0));
    harness.run_steps(3);
    // Only the time spent under the pointer is given back.
    assert!(state(&mut harness).toasts.is_empty());
}

#[test]
fn no_repaint_is_left_after_hover_and_selection_settle() {
    let fixture = Fixture::new("dark", "en");
    let mut list = rows();
    list.retain(|d| d.status != "downloading");
    let mut harness = list_harness(&fixture, WIDE, list);
    let ctx = harness.ctx.clone();
    state(&mut harness).motion_pref = MotionPref::Full;
    state(&mut harness).apply_palette(&ctx);
    let point = row_rect(&harness, "holiday-video.mp4").center();
    harness.hover_at(point);
    harness.run_steps(40);
    harness.hover_at(egui::pos2(2.0, 2.0));
    state(&mut harness).snapshot[0].status = "completed".into();
    harness.run_steps(120);
    assert!(!harness.ctx.has_requested_repaint());
}

#[test]
fn reduced_motion_shows_the_end_state_at_once() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = list_harness(&fixture, WIDE, rows());
    let count = |harness: &Harness<'_, Option<MdmApp>>| {
        harness.query_all_by_label_contains("broken-setup.exe").count()
    };
    let closed = count(&harness);
    let app = state(&mut harness);
    app.inspector_open = true;
    app.select_single_row("row-3", false);
    harness.run_steps(2);
    assert!(count(&harness) > closed, "inspector not open");
    let width = row_rect(&harness, "broken-setup.exe").width();
    harness.run_steps(5);
    assert_eq!(row_rect(&harness, "broken-setup.exe").width(), width);
    state(&mut harness).inspector_open = false;
    harness.run_steps(2);
    assert_eq!(count(&harness), closed);
}

#[test]
fn empty_list_has_three_forms() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = list_harness(&fixture, NARROW, Vec::new());
    harness.get_by_label("Your download list is empty");
    press(&mut harness, "Install the browser extension");
    assert_eq!(state(&mut harness).nav, NavSection::Extension);

    let app = state(&mut harness);
    app.nav = NavSection::Downloads;
    app.snapshot = rows();
    app.search = "nothing-matches".into();
    harness.run_steps(3);
    harness.get_by_label("No matching downloads");
    press(&mut harness, "Clear filters");
    assert!(state(&mut harness).search.is_empty());

    state(&mut harness).nav = NavSection::Queue("empty-queue".into());
    harness.run_steps(3);
    harness.get_by_label("This queue is empty");
    assert!(!has_button(&harness, "Install the browser extension"));
}

#[test]
fn keys_on_a_focused_row_act_once() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = list_harness(&fixture, WIDE, rows());
    list_row(&harness, "stream-without-size").focus();
    harness.run_steps(3);
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    assert_eq!(state(&mut harness).selected_id.as_deref(), Some("row-6"));
    for expected in ["row-5", "row-4", "row-3"] {
        harness.key_press(Key::ArrowDown);
        harness.run_steps(3);
        assert_eq!(state(&mut harness).selected_id.as_deref(), Some(expected));
        assert!(harness.ctx.memory(|m| m.focused()) == Some(downloads::row_id(expected)));
    }
    // Space on the selected failed row retries it once, not once more as a click.
    engine_calls(&fixture, &mut harness);
    harness.key_press(Key::Space);
    harness.run_steps(3);
    assert_eq!(engine_calls(&fixture, &mut harness), 1);
    harness.key_press(Key::Delete);
    harness.run_steps(3);
    assert_eq!(engine_calls(&fixture, &mut harness), 1);
}

const STAGES: [&str; 13] = [
    "question",
    "idle",
    "checking",
    "uptodate",
    "available",
    "skipped",
    "downloading",
    "verifying",
    "ready",
    "failed-check",
    "failed-download",
    "failed-verify",
    "failed-restart",
];

const NOTES: &str = "## Added\n- A new **Updates** page with `cancel` and a \
[full list](https://example.test/notes).\n- Restart only when you ask for it.\n\n\
## Fixed\n- Window buttons stay in the top right corner.";

fn published(version: &str) -> crate::updater::ReleaseInfo {
    let asset = || crate::updater::ReleaseAsset {
        name: "Downlark-Update-x64.zip".into(),
        download_url: "https://example.test/update.zip".into(),
        size: 18 * 1024 * 1024,
    };
    crate::updater::ReleaseInfo {
        notes: NOTES.into(),
        notes_truncated: true,
        published_at: Some(1_772_600_767),
        app_zip: Some(asset()),
        portable_zip: Some(asset()),
        ..release(version)
    }
}

/// A staged update whose script does not exist, so restarting reports an error.
fn staged(fixture: &Fixture) -> crate::updater::StagedUpdate {
    let dir = fixture._dir.path().join("staging");
    crate::updater::StagedUpdate {
        script_path: dir.join("apply-update.ps1"),
        target_dir: dir.clone(),
        staging_dir: dir,
        exe_name: "my-download-manager.exe".into(),
    }
}

fn put_stage(app: &mut MdmApp, fixture: &Fixture, stage: &str) {
    use update_state::{FailStage as F, UpdateState as S};
    let failed = |stage| S::Failed {
        stage,
        reason: "error sending request for url (https://example.test/update.zip)".into(),
    };
    {
        let mut settings = fixture.manager.settings.lock();
        settings.update_check_mode = if stage == "question" { "" } else { "daily" }.into();
        settings.update_skipped_tag = if stage == "skipped" { "v999.0.0" } else { "" }.into();
    }
    app.update.release = (!matches!(stage, "idle" | "checking")).then(|| published("999.0.0"));
    app.update.last_checked = (stage != "idle").then_some(1_772_600_767);
    app.update.state = match stage {
        "checking" => S::Checking,
        "uptodate" => {
            app.update.release = Some(published("0.0.1"));
            S::UpToDate
        }
        "available" | "skipped" => S::Available,
        "downloading" => S::Downloading {
            done: 7 * 1024 * 1024,
            total: 18 * 1024 * 1024,
            speed_bps: 3_400_000,
        },
        "verifying" => S::Verifying,
        "ready" => S::ReadyToRestart(staged(fixture)),
        "failed-check" => failed(F::Check),
        "failed-download" => failed(F::Download),
        "failed-verify" => failed(F::Verify),
        "failed-restart" => failed(F::Restart),
        _ => S::Idle,
    };
}

/// The updates page in `stage`, drawn once.
fn update_harness<'a>(fixture: &'a Fixture, stage: &str) -> Harness<'a, Option<MdmApp>> {
    let mut harness = app_harness(fixture, WIDE, egui::Theme::Dark);
    harness.run_steps(2);
    let app = state(&mut harness);
    app.nav = NavSection::Updates;
    app.snapshot = rows();
    put_stage(app, fixture, stage);
    harness.run_steps(3);
    harness
}

#[test]
fn every_update_state_renders_in_both_themes_languages_and_sizes() {
    let shots = std::env::var_os("DOWNLARK_UI_SHOTS").map(PathBuf::from);
    if let Some(dir) = &shots {
        std::fs::create_dir_all(dir).expect("shot dir");
    }
    let mut can_render = shots.is_some();
    let _one_renderer = RENDERING.lock().unwrap_or_else(|e| e.into_inner());

    for (theme_name, theme) in [("dark", egui::Theme::Dark), ("light", egui::Theme::Light)] {
        for language in ["tr", "en"] {
            let fixture = Fixture::new(theme_name, language);
            for size in [WIDE, NARROW] {
                let mut harness = app_harness(&fixture, size, theme);
                harness.run_steps(2);
                for stage in STAGES {
                    let app = state(&mut harness);
                    app.nav = NavSection::Updates;
                    app.snapshot = rows();
                    put_stage(app, &fixture, stage);
                    app.update_outcome = (stage == "uptodate").then(|| {
                        crate::updater::UpdateOutcome {
                            kind: crate::updater::UpdateResultKind::RolledBack,
                            old: "0.4.3-beta".into(),
                            new: "999.0.0".into(),
                        }
                    });
                    harness.run_steps(3);
                    let Some(dir) = shots.as_ref().filter(|_| can_render) else {
                        continue;
                    };
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        harness.render()
                    })) {
                        Ok(Ok(image)) => {
                            let width = size.x;
                            let file =
                                format!("update-{stage}-{theme_name}-{language}-{width}.png");
                            image.save(dir.join(file)).expect("save shot");
                        }
                        _ => {
                            can_render = false;
                            eprintln!("no usable GPU adapter; skipping screenshots");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_question_is_answered_once_and_kept() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = update_harness(&fixture, "question");
    press(&mut harness, "Daily");
    {
        let settings = fixture.manager.settings.lock();
        assert_eq!(settings.update_check_mode, "daily");
        assert!(settings.check_updates_on_start);
    }
    assert!(!has_button(&harness, "Check on startup"));
}

#[test]
fn download_can_be_started_and_cancelled() {
    use update_state::UpdateState as S;
    let fixture = Fixture::new("dark", "en");
    let mut harness = update_harness(&fixture, "available");
    press(&mut harness, "Download");
    assert!(matches!(state(&mut harness).update.state, S::Downloading { .. }));
    let cancel = state(&mut harness).update_cancel.clone();
    press(&mut harness, "Cancel");
    assert!(cancel.is_cancelled());
    assert!(matches!(state(&mut harness).update.state, S::Available));
    assert!(has_button(&harness, "Download"));
}

#[test]
fn try_again_repeats_the_failed_step() {
    use update_state::{FailStage, UpdateState as S};
    let fixture = Fixture::new("dark", "en");
    let mut harness = update_harness(&fixture, "failed-download");
    press(&mut harness, "Try again");
    assert!(matches!(state(&mut harness).update.state, S::Downloading { .. }));

    let mut harness = update_harness(&fixture, "failed-check");
    press(&mut harness, "Try again");
    assert!(matches!(state(&mut harness).update.state, S::Checking));

    // A restart that cannot start is reported and keeps the staged update.
    let mut harness = update_harness(&fixture, "ready");
    press(&mut harness, "Restart now");
    assert!(!state(&mut harness).quitting);
    for _ in 0..2 {
        assert!(matches!(
            state(&mut harness).update.state,
            S::Failed {
                stage: FailStage::Restart,
                ..
            }
        ));
        press(&mut harness, "Try again");
    }
}

#[test]
fn later_leaves_the_update_ready_and_the_rail_marked() {
    use update_state::UpdateState as S;
    let fixture = Fixture::new("dark", "en");
    let mut harness = update_harness(&fixture, "ready");
    press(&mut harness, "Later");
    assert_eq!(state(&mut harness).nav, NavSection::Downloads);
    assert!(!state(&mut harness).quitting);
    let marked = "Updates, new version available: v999.0.0";
    press(&mut harness, marked);
    assert!(matches!(state(&mut harness).update.state, S::ReadyToRestart(_)));
    assert!(has_button(&harness, "Restart now"));
}

#[test]
fn a_skipped_version_is_quiet_until_the_skip_is_undone() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = update_harness(&fixture, "available");
    let marked = "Updates, new version available: v999.0.0";
    assert!(has_button(&harness, marked));
    press(&mut harness, "Skip this version");
    assert_eq!(
        fixture.manager.settings.lock().update_skipped_tag,
        "v999.0.0"
    );
    assert!(has_button(&harness, "Updates"));
    assert!(harness.query_by_label("v999.0.0 skipped").is_some());
    assert!(has_button(&harness, "Check now"));
    assert!(!has_button(&harness, "Download"));

    harness.get_by_label("Undo skip").click();
    harness.run_steps(3);
    assert_eq!(fixture.manager.settings.lock().update_skipped_tag, "");
    assert!(has_button(&harness, marked));
    assert!(has_button(&harness, "Download"));
}

#[test]
fn restarting_warns_about_active_downloads_only() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = update_harness(&fixture, "ready");
    assert!(harness.query_by_role_and_label(egui::accesskit::Role::Alert, "Active downloads: 2").is_some());
    state(&mut harness).snapshot.clear();
    harness.run_steps(3);
    assert!(harness.query_by_role_and_label(egui::accesskit::Role::Alert, "Active downloads: 2").is_none());
}

#[test]
fn window_buttons_stay_in_the_corner_with_the_inspector_open() {
    let fixture = Fixture::new("dark", "en");
    for size in [WIDE, NARROW] {
        let mut harness = app_harness(&fixture, size, egui::Theme::Dark);
        harness.run_steps(2);
        let app = state(&mut harness);
        app.inspector_open = true;
        app.select_single_row("row-3", false);
        harness.run_steps(5);
        let rect = |name: &str| {
            harness
                .get_by_role_and_label(egui::accesskit::Role::Button, name)
                .rect()
        };
        let close = rect("Hide to tray");
        assert_eq!(close.right(), size.x);
        assert_eq!(close.top(), 0.0);
        assert_eq!(rect("Minimize").right(), rect("Maximize").left());
        assert_eq!(rect("Maximize").right(), close.left());
        let panel = rect("Close panel (Esc)");
        assert!(panel.top() >= close.bottom(), "{panel:?} under {close:?}");
    }
}

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Tall enough that nothing on the extension page is scrolled away.
const TALL: Vec2 = Vec2::new(1100.0, 2400.0);

fn hello(fixture: &Fixture, browser: Option<&str>, version: &str) {
    fixture.manager.extension_link.lock().note_hello(
        browser,
        Some(version),
        Instant::now(),
        chrono::Utc::now().timestamp(),
    );
}

/// A record from an earlier run: seen, but silent since this start.
fn seen_before(fixture: &Fixture) {
    let saved = format!(
        r#"{{"firefox":{{"version":"{APP_VERSION}","at":{}}}}}"#,
        chrono::Utc::now().timestamp() - 7200
    );
    let link = crate::ext_status::Link::from_saved(Some(&saved));
    fixture.manager.extension_link.lock().records = link.records;
}

fn extension_page<'a>(fixture: &'a Fixture) -> Harness<'a, Option<MdmApp>> {
    let mut harness = app_harness(fixture, TALL, egui::Theme::Dark);
    harness.run_steps(2);
    state(&mut harness).nav = NavSection::Extension;
    harness.run_steps(3);
    harness
}

/// Runs the background work until the page is no longer busy.
fn settle(fixture: &Fixture, harness: &mut Harness<'_, Option<MdmApp>>) {
    for _ in 0..200 {
        fixture
            ._runtime
            .block_on(async { tokio::time::sleep(Duration::from_millis(10)).await });
        let ctx = harness.ctx.clone();
        state(harness).drain_events(&ctx);
        harness.run_steps(3);
        let ext = &state(harness).ext;
        if !ext.busy && !ext.preparing {
            return;
        }
    }
    panic!("background work did not finish");
}

const BANNER_ACTIONS: [&str; 6] = [
    "Check again",
    "Repair",
    "Update extension",
    "Test connection",
    "Start setup",
    "Register on this computer",
];

fn assert_banner(harness: &Harness<'_, Option<MdmApp>>, title: &str, action: &str) {
    assert!(harness.query_all_by_label(title).next().is_some(), "no title {title}");
    for name in BANNER_ACTIONS {
        assert_eq!(has_button(harness, name), name == action, "{title}: {name}");
    }
}

#[test]
fn each_verdict_offers_one_action() {
    let setup = Fixture::new("dark", "en");
    assert_banner(
        &extension_page(&setup),
        "Set up the browser extension",
        "Start setup",
    );

    let connected = Fixture::new("dark", "en");
    hello(&connected, Some("firefox"), APP_VERSION);
    assert_banner(
        &extension_page(&connected),
        "The extension is connected",
        "Test connection",
    );

    let waiting = Fixture::new("dark", "en");
    seen_before(&waiting);
    assert_banner(
        &extension_page(&waiting),
        "Waiting for the browser",
        "Test connection",
    );

    let outdated = Fixture::new("dark", "en");
    hello(&outdated, Some("chrome"), "0.0.1");
    assert_banner(
        &extension_page(&outdated),
        "The extension is out of date",
        "Update extension",
    );

    let problem = Fixture::new("dark", "en");
    seen_before(&problem);
    problem.host.registered.store(false, Ordering::SeqCst);
    assert_banner(
        &extension_page(&problem),
        "Firefox / Zen / Floorp cannot reach Downlark",
        "Repair",
    );

    let missing = Fixture::new("dark", "en");
    missing.host.no_host_file.store(true, Ordering::SeqCst);
    assert_banner(
        &extension_page(&missing),
        "A connection file is missing",
        "Check again",
    );

    let none = Fixture::new("dark", "en");
    none.host.no_browsers.store(true, Ordering::SeqCst);
    assert_banner(&extension_page(&none), "No browser found", "Check again");
}

#[test]
fn setup_walks_from_prepare_to_a_passed_test() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = extension_page(&fixture);
    press(&mut harness, "Start setup");
    assert!(!has_button(&harness, "Open in Firefox"));
    press(&mut harness, "Prepare the extension");
    settle(&fixture, &mut harness);
    assert!(has_button(&harness, "Prepare again"));
    press(&mut harness, "Open in Firefox");
    settle(&fixture, &mut harness);
    press(&mut harness, "Added, now test");
    assert!(harness
        .query_by_label_contains("Waiting for the extension")
        .is_some());
    // Another browser's hello does not pass this test.
    hello(&fixture, Some("chrome"), APP_VERSION);
    harness.run_steps(3);
    assert!(harness
        .query_by_label_contains("The extension answered")
        .is_none());
    hello(&fixture, Some("firefox"), APP_VERSION);
    harness.run_steps(3);
    assert!(harness
        .query_by_label_contains("The extension answered")
        .is_some());
    let calls = fixture.host.calls.lock().clone();
    assert_eq!(calls, ["prepare gecko=true", "open firefox"]);
}

#[test]
fn a_silent_test_times_out_with_what_to_check() {
    let fixture = Fixture::new("dark", "en");
    seen_before(&fixture);
    let mut harness = extension_page(&fixture);
    press(&mut harness, "Test: Firefox / Zen / Floorp");
    settle(&fixture, &mut harness);
    assert!(harness
        .query_by_label_contains("Waiting for the extension")
        .is_some());
    let test = state(&mut harness).ext.test.as_mut().expect("test");
    test.started = Instant::now() - Duration::from_secs(61);
    harness.run_steps(3);
    assert!(harness
        .query_by_label("No answer yet. Check these:")
        .is_some());
    press(&mut harness, "Try again");
    settle(&fixture, &mut harness);
    assert!(harness
        .query_by_label_contains("Waiting for the extension")
        .is_some());
}

#[test]
fn repair_rewrites_a_lost_registration_and_lists_the_result() {
    let fixture = Fixture::new("dark", "en");
    seen_before(&fixture);
    fixture.host.registered.store(false, Ordering::SeqCst);
    let mut harness = extension_page(&fixture);
    press(&mut harness, "Repair");
    settle(&fixture, &mut harness);
    assert!(harness
        .query_by_label("Google Chrome registration: fixed")
        .is_some());
    assert_eq!(*fixture.host.calls.lock(), ["register"]);
}

#[test]
fn portable_mode_writes_only_when_asked() {
    let fixture = Fixture::new("dark", "en");
    fixture.host.portable.store(true, Ordering::SeqCst);
    seen_before(&fixture);
    let mut harness = extension_page(&fixture);
    press(&mut harness, "Test: Firefox / Zen / Floorp");
    settle(&fixture, &mut harness);
    assert!(fixture.host.calls.lock().is_empty());
    fixture.host.registered.store(false, Ordering::SeqCst);
    press(&mut harness, "Register on this computer");
    settle(&fixture, &mut harness);
    assert_eq!(*fixture.host.calls.lock(), ["register"]);
}

#[test]
fn removing_registrations_needs_a_second_yes() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = extension_page(&fixture);
    press(&mut harness, "Technical details");
    press(&mut harness, "Remove registrations");
    settle(&fixture, &mut harness);
    assert!(fixture.host.calls.lock().is_empty());
    press(&mut harness, "Cancel");
    press(&mut harness, "Remove registrations");
    press(&mut harness, "Yes, remove");
    settle(&fixture, &mut harness);
    assert_eq!(*fixture.host.calls.lock(), ["unregister"]);
    assert!(harness
        .query_by_label("Browser registrations removed.")
        .is_some());
}

#[test]
fn extension_page_states_render() {
    let shots = std::env::var_os("DOWNLARK_UI_SHOTS").map(PathBuf::from);
    if let Some(dir) = &shots {
        std::fs::create_dir_all(dir).expect("shot dir");
    }
    let mut can_render = true;
    let _one_renderer = RENDERING.lock().unwrap_or_else(|e| e.into_inner());

    let names = [
        "setup",
        "connected",
        "waiting",
        "outdated",
        "problem",
        "host-missing",
        "no-browser",
        "firefox-setup",
        "chromium-setup",
        "test-waiting",
        "test-timeout",
        "repair-result",
        "portable",
        "details",
    ];
    for (theme_name, theme) in [("dark", egui::Theme::Dark), ("light", egui::Theme::Light)] {
        for language in ["tr", "en"] {
            for (width, height) in [(1100.0, 700.0), (760.0, 560.0)] {
                for name in names {
                    let fixture = Fixture::new(theme_name, language);
                    match name {
                        "connected" => {
                            hello(&fixture, Some("firefox"), APP_VERSION);
                            hello(&fixture, None, APP_VERSION);
                        }
                        "outdated" => hello(&fixture, Some("chrome"), "0.0.1"),
                        "waiting" | "portable" => seen_before(&fixture),
                        "problem" | "repair-result" => {
                            seen_before(&fixture);
                            fixture.host.registered.store(false, Ordering::SeqCst);
                        }
                        "host-missing" => {
                            fixture.host.no_host_file.store(true, Ordering::SeqCst)
                        }
                        "no-browser" => fixture.host.no_browsers.store(true, Ordering::SeqCst),
                        _ => {}
                    }
                    if name == "portable" {
                        fixture.host.portable.store(true, Ordering::SeqCst);
                    }
                    // The details sit below the fold.
                    let height = if name == "details" { 1600.0 } else { height };
                    let mut harness = app_harness(&fixture, Vec2::new(width, height), theme);
                    harness.run_steps(2);
                    let app = state(&mut harness);
                    app.nav = NavSection::Extension;
                    let gecko = name == "firefox-setup";
                    match name {
                        "firefox-setup" | "chromium-setup" => {
                            app.ext.setup = Some(if gecko { "firefox" } else { "chrome" });
                            app.ext.prepared = Some(extension_page::Prepared {
                                gecko,
                                result: Ok(if gecko {
                                    "data/extension/downlark.xpi".into()
                                } else {
                                    "data/extension/chromium".into()
                                }),
                            });
                        }
                        "test-waiting" | "test-timeout" => app.ext.setup = Some("chrome"),
                        "details" => app.ext.details_open = true,
                        _ => {}
                    }
                    harness.run_steps(3);
                    match name {
                        "test-waiting" | "test-timeout" => press(&mut harness, if language == "en" {
                            "Start the test"
                        } else {
                            "Testi başlat"
                        }),
                        "repair-result" => {
                            press(&mut harness, if language == "en" { "Repair" } else { "Onar" });
                            settle(&fixture, &mut harness);
                        }
                        _ => {}
                    }
                    if name == "test-timeout" {
                        // Off screen at this size, the button may not have been hit.
                        let app = state(&mut harness);
                        app.ext.added = true;
                        if let Some(test) = app.ext.test.as_mut() {
                            test.started = Instant::now() - Duration::from_secs(61);
                        }
                    }
                    harness.run_steps(6);
                    let Some(dir) = shots.as_ref().filter(|_| can_render) else {
                        continue;
                    };
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        harness.render()
                    })) {
                        Ok(Ok(image)) => {
                            let file = format!("{name}-{theme_name}-{language}-{width}.png");
                            image.save(dir.join(file)).expect("save shot");
                        }
                        _ => {
                            can_render = false;
                            eprintln!("no usable GPU adapter; skipping screenshots");
                        }
                    }
                }
            }
        }
    }
}

fn settings_harness<'a>(
    fixture: &'a Fixture,
    section: Section,
) -> Harness<'a, Option<MdmApp>> {
    let mut harness = app_harness(fixture, TALL, egui::Theme::Dark);
    harness.run_steps(3);
    state(&mut harness).navigate_to(NavSection::Settings);
    state(&mut harness).settings_page.section = section;
    harness.run_steps(3);
    harness
}

/// The control named `name`, not the text beside it.
fn control<'h>(
    harness: &'h Harness<'_, Option<MdmApp>>,
    name: &'h str,
) -> egui_kittest::Node<'h> {
    harness
        .query_all_by_label(name)
        .find(|node| node.accesskit_node().role() != egui::accesskit::Role::Label)
        .unwrap_or_else(|| panic!("no control named {name}"))
}

/// Replaces the content of a box and leaves the caret in it.
fn type_into_box(harness: &mut Harness<'_, Option<MdmApp>>, name: &str, text: &str) {
    control(harness, name).focus();
    harness.run_steps(2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    if text.is_empty() {
        harness.key_press(Key::Backspace);
    } else {
        control(harness, name).type_text(text);
    }
    harness.run_steps(2);
}

fn enter(harness: &mut Harness<'_, Option<MdmApp>>) {
    harness.key_press(Key::Enter);
    harness.run_steps(3);
}

fn tab(harness: &mut Harness<'_, Option<MdmApp>>, name: &str) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::Tab, name)
        .click();
    harness.run_steps(3);
}

fn shows(harness: &Harness<'_, Option<MdmApp>>, part: &str) -> bool {
    harness.query_all_by_label_contains(part).next().is_some()
}

#[test]
fn a_settings_tab_is_laid_out_right_in_its_first_frame() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = settings_harness(&fixture, Section::Data);
    state(&mut harness).settings_page.section = Section::About;
    harness.step();
    let first = control(&harness, "Open the Updates page").rect().x_range();
    harness.run_steps(3);
    let settled = control(&harness, "Open the Updates page").rect().x_range();
    assert!(
        (first.max - settled.max).abs() < 1.0,
        "the button jumped from {first:?} to {settled:?}"
    );
}

#[test]
fn a_switch_saves_at_once_and_a_portable_copy_leaves_the_registry_alone() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = settings_harness(&fixture, Section::General);
    control(&harness, "Notify when finished").click();
    harness.run_steps(3);
    assert!(!fixture.manager.settings.lock().notify_on_complete);
    assert!(state(&mut harness).settings_page.just_saved(Target::Item(Item::Notify)));

    control(&harness, "Start with Windows").click();
    harness.run_steps(3);
    assert!(fixture.manager.settings.lock().start_with_windows);
    assert!(fixture.host.calls.lock().contains(&"autostart true".to_string()));

    fixture.host.portable.store(true, Ordering::SeqCst);
    fixture.host.calls.lock().clear();
    control(&harness, "Start with Windows").click();
    harness.run_steps(3);
    assert!(!fixture.manager.settings.lock().start_with_windows);
    assert!(fixture.host.calls.lock().is_empty());
}

#[test]
fn a_box_saves_on_leaving_it_and_a_bad_value_is_explained_not_saved() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = settings_harness(&fixture, Section::Downloads);
    let parts = fixture.manager.settings.lock().connections;

    for bad in ["99", "abc", ""] {
        type_into_box(&mut harness, "Connections per file", bad);
        enter(&mut harness);
        assert_eq!(fixture.manager.settings.lock().connections, parts, "{bad:?}");
        let page = &state(&mut harness).settings_page;
        assert!(page.edits[&Field::Connections].error.is_some(), "{bad:?}");
        assert!(!page.just_saved(Target::Field(Field::Connections)));
    }

    type_into_box(&mut harness, "Connections per file", "5");
    control(&harness, "Command when finished").focus();
    harness.run_steps(3);
    assert_eq!(fixture.manager.settings.lock().connections, 5);

    control(&harness, "Command when finished").type_text("notify %file%");
    harness.run_steps(2);
    assert_eq!(fixture.manager.settings.lock().post_complete_command, "");
    tab(&mut harness, "Network and speed");
    assert_eq!(
        fixture.manager.settings.lock().post_complete_command,
        "notify %file%"
    );
}

#[test]
fn the_proxy_waits_for_apply_and_can_be_reverted() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = settings_harness(&fixture, Section::Network);
    assert!(!has_button(&harness, "Apply"));

    type_into_box(&mut harness, "Proxy", "http://127.0.0.1:9");
    enter(&mut harness);
    tab(&mut harness, "Appearance");
    assert_eq!(fixture.manager.settings.lock().proxy_url, "");
    tab(&mut harness, "Network and speed");
    press(&mut harness, "Revert");
    assert!(!has_button(&harness, "Apply"));

    type_into_box(&mut harness, "Proxy", "http://127.0.0.1:9");
    press(&mut harness, "Apply");
    assert_eq!(fixture.manager.settings.lock().proxy_url, "http://127.0.0.1:9");
    assert!(!has_button(&harness, "Apply"));
}

#[test]
fn an_outside_change_shows_without_touching_other_fields_or_typing() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = settings_harness(&fixture, Section::Network);
    type_into_box(&mut harness, "Proxy", "http://typing");
    // A speed preset from elsewhere in the window.
    state(&mut harness).apply_speed_limit_preset(3);
    harness.run_steps(3);
    let limit = fixture.manager.settings.lock().speed_limit_bps;
    assert!(limit > 0);
    let shown = control(&harness, "Speed limit").accesskit_node().value();
    assert_eq!(shown, Some((limit / 1024).to_string()));
    assert_eq!(
        state(&mut harness).settings_page.edits[&Field::Proxy].text,
        "http://typing"
    );

    // Saving one field keeps what the others became in the meantime.
    tab(&mut harness, "General");
    control(&harness, "Keep the PC awake").click();
    harness.run_steps(3);
    assert_eq!(fixture.manager.settings.lock().speed_limit_bps, limit);
}

#[test]
fn the_folder_is_checked_in_the_background_and_a_late_answer_is_dropped() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = settings_harness(&fixture, Section::Downloads);
    let old = fixture.manager.settings.lock().download_dir.clone();
    let first = fixture._dir.path().join("first").to_string_lossy().into_owned();
    let second = fixture._dir.path().join("second").to_string_lossy().into_owned();

    let app = state(&mut harness);
    app.set_setting_text(Field::DownloadDir, first.clone());
    app.set_setting_text(Field::DownloadDir, second.clone());
    // The answer to the first choice arrives last.
    app.download_dir_checked(1, &first, Ok(()));
    app.download_dir_checked(2, &first, Ok(()));
    assert_eq!(fixture.manager.settings.lock().download_dir, old);

    let until = Instant::now() + Duration::from_secs(60);
    let ctx = harness.ctx.clone();
    while !state(&mut harness).settings_page.edits.is_empty() {
        assert!(Instant::now() < until, "no answer");
        fixture
            ._runtime
            .block_on(async { tokio::time::sleep(Duration::from_millis(10)).await });
        state(&mut harness).drain_events(&ctx);
    }
    assert_eq!(fixture.manager.settings.lock().download_dir, second);

    let blocked = fixture._dir.path().join("mdm.sqlite").join("below");
    let app = state(&mut harness);
    app.set_setting_text(Field::DownloadDir, blocked.to_string_lossy().into_owned());
    while state(&mut harness).settings_page.edits[&Field::DownloadDir]
        .error
        .is_none()
    {
        assert!(Instant::now() < until, "no answer");
        fixture
            ._runtime
            .block_on(async { tokio::time::sleep(Duration::from_millis(10)).await });
        state(&mut harness).drain_events(&ctx);
    }
    assert_eq!(fixture.manager.settings.lock().download_dir, second);
}

#[test]
fn search_finds_a_row_and_opens_the_way_to_it() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = settings_harness(&fixture, Section::General);
    type_into_box(&mut harness, "Search settings", "zaman asimi");
    press(&mut harness, "Read timeout  \u{b7}  Network and speed");
    let page = &state(&mut harness).settings_page;
    assert_eq!(page.section, Section::Network);
    assert!(page.query.is_empty());
    assert!(page.drawn.contains(&Item::Timeout));

    type_into_box(&mut harness, "Search settings", "qqqqq");
    assert!(shows(&harness, "No setting matches"));
}

#[test]
fn every_listed_setting_has_a_row_on_its_page() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = settings_harness(&fixture, Section::General);
    for &item in Item::ALL {
        state(&mut harness).settings_page.go_to(item);
        harness.run_steps(3);
        assert!(state(&mut harness).settings_page.drawn.contains(&item), "{item:?}");
    }
}

#[test]
fn resetting_a_section_asks_first_and_stays_inside_it() {
    let fixture = Fixture::new("dark", "en");
    let mut harness = settings_harness(&fixture, Section::Downloads);
    let dir = fixture.manager.settings.lock().download_dir.clone();
    state(&mut harness).save_instant_settings(|s| {
        s.connections = 3;
        s.keep_awake = false;
    });
    harness.run_steps(3);

    press(&mut harness, "Reset this section to defaults");
    assert!(shows(&harness, "Reset \"Downloads and folders\" to defaults?"));
    press(&mut harness, "Cancel");
    assert_eq!(fixture.manager.settings.lock().connections, 3);

    press(&mut harness, "Reset this section to defaults");
    press(&mut harness, "Reset");
    let s = fixture.manager.settings.lock().clone();
    assert_eq!(s.connections, Settings::default().connections);
    assert_eq!(s.download_dir, dir);
    assert!(!s.keep_awake);

    for section in [Section::Data, Section::About] {
        state(&mut harness).settings_page.section = section;
        harness.run_steps(3);
        assert!(!has_button(&harness, "Reset this section to defaults"));
    }
}

#[test]
fn settings_screenshots_of_the_states() {
    let Some(dir) = std::env::var_os("DOWNLARK_UI_SHOTS").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).expect("shot dir");
    let _one_renderer = RENDERING.lock().unwrap_or_else(|e| e.into_inner());
    for (theme_name, theme) in [("dark", egui::Theme::Dark), ("light", egui::Theme::Light)] {
        for language in ["tr", "en"] {
            let fixture = Fixture::new(theme_name, language);
            for width in [1100.0, 760.0] {
                let mut harness = app_harness(&fixture, Vec2::new(width, 900.0), theme);
                harness.run_steps(3);
                state(&mut harness).navigate_to(NavSection::Settings);
                for name in ["error", "search", "confirm", "advanced-network", "advanced-tools"] {
                    let page = &mut state(&mut harness).settings_page;
                    *page = super::settings::SettingsPage::new(&fixture.manager.settings.lock());
                    match name {
                        "error" => {
                            page.section = Section::Downloads;
                            let app = state(&mut harness);
                            app.set_setting_text(Field::Connections, "99".into());
                        }
                        "search" => page.query = "a".into(),
                        "confirm" => {
                            page.section = Section::General;
                            harness.run_steps(3);
                            let label = if language == "en" {
                                "Reset this section to defaults"
                            } else {
                                "Bu bölümü varsayılana döndür"
                            };
                            press(&mut harness, label);
                        }
                        "advanced-network" => page.go_to(Item::Timeout),
                        _ => page.go_to(Item::DenoPath),
                    }
                    harness.run_steps(4);
                    let Ok(image) = harness.render() else {
                        return;
                    };
                    let file = format!("settings-{name}-{theme_name}-{language}-{width}.png");
                    image.save(dir.join(file)).expect("save shot");
                }
            }
        }
    }
}

const MIB: f64 = 1024.0 * 1024.0;
const GIB: f64 = 1024.0 * MIB;

/// `(name, category, queue, status, total, downloaded, speed)` of the README list.
type Sample = (&'static str, &'static str, &'static str, &'static str, f64, f64, f64);

#[rustfmt::skip]
const SAMPLES: [Sample; 11] = [
    ("ubuntu-26.04-desktop-amd64.iso", "archives", "default", "downloading", 5.8 * GIB, 2.4 * GIB, 15.4 * MIB),
    ("Big-Buck-Bunny-4K.mp4", "videos", "media", "downloading", 2.0 * GIB, 1.3 * GIB, 6.2 * MIB),
    ("blender-5.0-windows-x64.zip", "archives", "default", "downloading", 416.0 * MIB, 117.8 * MIB, 1.2 * MIB),
    ("openstreetmap-europe-extract.tar.zst", "archives", "default", "downloading", 3.2 * GIB, 2.5 * GIB, 3.3 * MIB),
    ("debian-13.2-netinst.iso", "archives", "default", "paused", 670.0 * MIB, 421.9 * MIB, 0.0),
    ("LibreOffice-25.8-Writer-Guide.pdf", "documents", "default", "completed", 18.0 * MIB, 18.0 * MIB, 0.0),
    ("open-source-weekly-ep142.flac", "music", "media", "completed", 298.0 * MIB, 298.0 * MIB, 0.0),
    ("godot-4.6-stable-win64.exe", "programs", "default", "completed", 140.0 * MIB, 140.0 * MIB, 0.0),
    ("Cosmos-Laundromat-2K.mp4", "videos", "night", "completed", 734.0 * MIB, 734.0 * MIB, 0.0),
    ("fedora-workstation-44.iso", "archives", "night", "paused", 2.4 * GIB, 0.9 * GIB, 0.0),
    ("Elephants-Dream-1080p.mov", "videos", "default", "error", 815.0 * MIB, 96.0 * MIB, 0.0),
];

/// Newest first, so the list reads in the order of `SAMPLES`.
const SAMPLE_TIME: i64 = 1_798_800_000;

fn category_folder(category: &str) -> &'static str {
    match category {
        "archives" => "Archives",
        "videos" => "Videos",
        "documents" => "Documents",
        "music" => "Music",
        _ => "Programs",
    }
}

fn record(n: usize, sample: &Sample) -> crate::engine::persist::DownloadRecord {
    let &(name, category, queue, status, total, downloaded, _) = sample;
    let url = format!("https://downloads.example.com/{name}");
    let created = SAMPLE_TIME - 600 * n as i64;
    serde_json::from_value(serde_json::json!({
        "id": format!("s{n}"),
        "url": url,
        "final_url": url,
        "filename": name,
        "dest_path": format!("X:\\Downloads\\{}\\{name}", category_folder(category)),
        "total_size": total as u64,
        "downloaded": downloaded as u64,
        "status": status,
        "error": (status == "error").then_some("HTTP 404"),
        "connections": 8,
        "accept_ranges": true,
        "etag": null,
        "last_modified": null,
        "cookies": null,
        "referrer": null,
        "user_agent": null,
        "created_at": created,
        "updated_at": created,
        "category_id": category,
        "queue_id": queue,
        "completed_at": (status == "completed").then_some(created + 60),
    }))
    .expect("record")
}

/// Eight equal parts, each filled a little differently; together `downloaded`.
fn segments(id: &str, total: u64, downloaded: u64) -> Vec<crate::engine::persist::SegmentRecord> {
    let size = total / 8;
    let share = downloaded as f64 / total as f64;
    let skew = [0.16, -0.07, -0.13, 0.12, 0.02, -0.11, 0.05, -0.04];
    (0..8u32)
        .map(|idx| {
            let start = u64::from(idx) * size;
            let end = if idx == 7 { total } else { start + size };
            let part = (share + skew[idx as usize] * (1.0 - share)).clamp(0.0, 1.0);
            crate::engine::persist::SegmentRecord {
                download_id: id.into(),
                idx,
                start_byte: start,
                end_byte: end,
                downloaded: ((end - start) as f64 * part) as u64,
            }
        })
        .collect()
}

fn set_speed(fixture: &Fixture, id: &str, speed: u64, remaining: u64) {
    let eta = remaining.checked_div(speed);
    fixture.manager.speeds.lock().insert(id.into(), (speed, eta));
}

/// The engine only counts its downloads after an operation; this one finds nothing.
fn recount(fixture: &Fixture) {
    fixture
        ._runtime
        .block_on(fixture.manager.pause("none"))
        .expect("recount");
}

/// A fixture with the queues, schedules and downloads of the README images.
fn readme_fixture(theme: &str, motion: &str) -> Fixture {
    use crate::engine::persist::{QueueRecord, ScheduleRecord};
    let fixture = Fixture::new(theme, "en");
    {
        let mut settings = fixture.manager.settings.lock();
        settings.download_dir = r"X:\Downloads".into();
        settings.ui_motion = motion.into();
        settings.update_check_mode = "daily".into();
    }
    {
        let store = fixture.manager.store.lock();
        for (id, name, created_at) in [("media", "Media batch", 1), ("night", "Night queue", 2)] {
            store
                .upsert_queue(&QueueRecord {
                    id: id.into(),
                    name: name.into(),
                    max_concurrent: 3,
                    speed_limit_bps: 0,
                    enabled: true,
                    stop_on_complete: false,
                    // After the built-in queue, which was created just now.
                    created_at: chrono::Utc::now().timestamp() + created_at,
                })
                .expect("queue");
        }
        for (id, queue, start, stop, power, enabled) in [
            ("night", "night", "01:00", "07:00", Some("sleep"), true),
            ("media", "media", "22:30", "23:45", None, true),
            ("day", "default", "09:00", "18:00", None, false),
        ] {
            store
                .upsert_schedule(&ScheduleRecord {
                    id: id.into(),
                    queue_id: queue.into(),
                    kind: "weekly".into(),
                    start_hm: Some(start.into()),
                    stop_hm: Some(stop.into()),
                    days_mask: 0x7F,
                    one_time_ts: None,
                    power_action: power.map(Into::into),
                    enabled,
                    stop_pending: false,
                })
                .expect("schedule");
        }
        for (n, sample) in SAMPLES.iter().enumerate() {
            let record = record(n, sample);
            store.insert_download(&record).expect("download");
            let (total, downloaded) = (sample.4 as u64, sample.5 as u64);
            store
                .replace_segments(&record.id, &segments(&record.id, total, downloaded))
                .expect("segments");
        }
    }
    for (n, sample) in SAMPLES.iter().enumerate() {
        if sample.6 > 0.0 {
            let remaining = (sample.4 - sample.5) as u64;
            set_speed(&fixture, &format!("s{n}"), sample.6 as u64, remaining);
        }
    }
    recount(&fixture);
    fixture
}

/// A speed curve that ends at `speed`.
fn history(speed: u64, seed: f64) -> std::collections::VecDeque<u64> {
    (0..MAX_SPEED_SAMPLES)
        .map(|i| {
            let x = (MAX_SPEED_SAMPLES - 1 - i) as f64 / 7.0 + seed;
            let wave = (x.sin() - seed.sin()) * 0.09 + ((x * 2.7).sin() - (seed * 2.7).sin()) * 0.03;
            let ramp = ((i + 2) as f64 / 10.0).min(1.0);
            (speed as f64 * (1.0 + wave) * ramp) as u64
        })
        .collect()
}

/// Puts the real list and believable speed curves into the app.
fn fill(fixture: &Fixture, app: &mut MdmApp) {
    app.snapshot = fixture.manager.snapshot().expect("snapshot");
    let (_, _, total) = fixture.manager.active_summary();
    app.global_speed_samples = history(total, 1.0);
    for (n, sample) in SAMPLES.iter().enumerate() {
        if sample.6 > 0.0 {
            app.per_item_speed_samples
                .insert(format!("s{n}"), history(sample.6 as u64, 2.0 + n as f64));
        }
    }
}

fn readme_harness<'a>(
    fixture: &'a Fixture,
    size: Vec2,
    ppp: f32,
    theme: egui::Theme,
    mut draw: impl FnMut(&mut egui::Ui, &mut MdmApp) + 'a,
) -> Harness<'a, Option<MdmApp>> {
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(ppp)
        .with_step_dt(0.1)
        .with_theme(theme)
        .with_os(egui::os::OperatingSystem::Windows)
        .with_accessibility_check(false)
        .with_context_setup(theme::install_fonts)
        .build_ui_state(
            move |ui, app: &mut Option<MdmApp>| {
                let app = app.get_or_insert_with(|| fixture.app(ui.ctx()));
                let rect = ui.ctx().content_rect();
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    ui.set_clip_rect(rect);
                    draw(ui, app);
                });
            },
            None,
        );
    harness.run_steps(2);
    fill(fixture, state(&mut harness));
    harness.run_steps(3);
    harness
}

fn readme_main<'a>(
    fixture: &'a Fixture,
    ppp: f32,
    theme: egui::Theme,
) -> Harness<'a, Option<MdmApp>> {
    let size = Vec2::new(1200.0, 760.0);
    readme_harness(fixture, size, ppp, theme, |ui, app| app.draw_main(ui))
}

fn snap(harness: &mut Harness<'_, Option<MdmApp>>, path: PathBuf) {
    harness.render().expect("render").save(path).expect("save shot");
}

fn readme_stills(dir: &std::path::Path) {
    const NAMES: [&str; 10] = [
        "main-dark",
        "main-light",
        "inspector",
        "new-download",
        "scheduler",
        "settings-categories",
        "settings-appearance",
        "settings-tools",
        "updates",
        "extension",
    ];
    for name in NAMES {
        let (theme_name, theme) = if name == "main-light" {
            ("light", egui::Theme::Light)
        } else {
            ("dark", egui::Theme::Dark)
        };
        let fixture = readme_fixture(theme_name, "reduced");
        if name == "extension" {
            hello(&fixture, Some("firefox"), APP_VERSION);
            hello(&fixture, Some("chrome"), APP_VERSION);
        }
        let mut harness = readme_main(&fixture, 1.5, theme);
        let app = state(&mut harness);
        match name {
            "inspector" => app.select_single_row("s0", true),
            "new-download" => {
                app.open_new_dialog_with(Some(
                    "https://downloads.example.com/Sintel-2048p.mkv".into(),
                ));
                app.new_dialog.advanced_open = true;
            }
            "scheduler" => app.nav = NavSection::Scheduler,
            "settings-categories" => {
                app.nav = NavSection::Settings;
                app.settings_page.section = Section::Downloads;
            }
            "settings-appearance" => {
                app.nav = NavSection::Settings;
                app.settings_page.section = Section::Appearance;
                // The test window has no Mica and no motion; show the usual state.
                app.mica_active = true;
                app.motion_pref = MotionPref::System;
            }
            "settings-tools" => {
                app.nav = NavSection::Settings;
                app.settings_page.section = Section::Tools;
            }
            "extension" => app.nav = NavSection::Extension,
            "updates" => {
                let mut info = release("0.5.1");
                info.published_at = Some(1_798_848_000);
                info.notes = "## Added\n- Resume links that expire by refreshing them from the \
                    browser.\n- Speed limit per queue.\n\n## Fixed\n- Large downloads no longer \
                    pause when the network changes.\n- Sharper icons on high resolution screens."
                    .into();
                info.app_zip = Some(crate::updater::ReleaseAsset {
                    name: "Downlark-Update-x64.zip".into(),
                    download_url: "https://example.com/update.zip".into(),
                    size: 18 * 1024 * 1024,
                });
                app.nav = NavSection::Updates;
                app.update.release = Some(info);
                app.update.last_checked = Some(1_798_880_400);
                app.update.state = update_state::UpdateState::Available;
            }
            _ => {}
        }
        if name == "settings-categories" {
            harness.run_steps(5);
            let heading = harness
                .query_all_by_label("Categories")
                .last()
                .map(|n| n.rect().top())
                .expect("categories heading");
            harness.event(egui::Event::PointerMoved(egui::pos2(500.0, 500.0)));
            harness.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, 190.0 - heading),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
                source: egui::MouseWheelSource::Unknown,
            });
            harness.run_steps(20);
            // kittest paints the pointer into the image.
            harness.event(egui::Event::PointerGone);
        }
        // Long enough for scrolling and highlights to come to rest.
        harness.run_steps(40);
        snap(&mut harness, dir.join(format!("{name}.png")));
    }
}

/// The two small windows, drawn by the app into a screen of their own size.
fn readme_windows(dir: &std::path::Path) {
    egui::Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
        let id = egui::Id::unique("readme_window");
        let mut ui = egui::Ui::new(
            ctx.clone(),
            id,
            egui::UiBuilder::new()
                .layer_id(egui::LayerId::new(egui::Order::Middle, id))
                .max_rect(ctx.content_rect()),
        );
        (viewport.viewport_ui_cb)(&mut ui);
    });
    let url = "https://downloads.example.com/Tears-of-Steel-1080p.mov";
    let (total, done) = ((557.0 * MIB) as u64, (91.4 * MIB) as u64);
    let speed = (8.9 * MIB) as u64;

    let fixture = readme_fixture("dark", "reduced");
    let size = Vec2::new(500.0, 336.0);
    let mut harness = readme_harness(&fixture, size, 1.5, egui::Theme::Dark, |ui, app| {
        ui.ctx().set_embed_viewports(false);
        modals::show_capture_prompt_viewport(&ui.ctx().clone(), app);
    });
    let app = state(&mut harness);
    let videos = app.categories.iter().position(|c| c.id == "videos");
    app.capture_prompt.active = Some(CapturePromptItem {
        request: DownloadRequest {
            url: url.into(),
            ..DownloadRequest::default()
        },
        filename: "Tears-of-Steel-1080p.mov".into(),
        category_index: videos.expect("videos") + 1,
        dest_dir: r"X:\Downloads\Videos".into(),
        total_size: Some(total),
        accept_ranges: Some(true),
        probing: false,
        dont_ask_again: false,
        needs_media_tools: false,
        is_ytdlp: false,
        quality_options: Vec::new(),
        selected_quality: 0,
        quality_error: None,
        probe_id: 1,
    });
    harness.run_steps(10);
    snap(&mut harness, dir.join("capture-prompt.png"));

    let size = Vec2::new(500.0, 256.0);
    let mut harness = readme_harness(&fixture, size, 1.5, egui::Theme::Dark, |ui, app| {
        ui.ctx().set_embed_viewports(false);
        modals::show_progress_windows(&ui.ctx().clone(), app);
    });
    let app = state(&mut harness);
    let mut view = app.snapshot[0].clone();
    view.id = "tears".into();
    view.url = url.into();
    view.filename = "Tears-of-Steel-1080p.mov".into();
    view.total_size = Some(total);
    view.downloaded = done;
    view.speed_bps = speed;
    view.eta_secs = Some((total - done) / speed);
    app.capture_prompt.windows.push(ProgressWindow {
        probe_id: 2,
        download_id: Some("tears".into()),
        filename: view.filename.clone(),
        site: "downloads.example.com".into(),
        segments: segments("tears", total, done),
        view: Some(view),
        error: None,
        confirm_cancel: false,
        confirm_open: false,
    });
    harness.run_steps(10);
    snap(&mut harness, dir.join("progress-window.png"));
}

/// The frames of `demo.gif`; kittest paints the pointer into them.
struct Film<'a> {
    fixture: &'a Fixture,
    dir: PathBuf,
    frames: usize,
    cursor: egui::Pos2,
    /// Bytes of each moving download.
    done: Vec<(usize, f64)>,
}

impl Film<'_> {
    /// Moves the downloads on by one frame.
    fn advance(&mut self, app: &mut MdmApp) {
        let t = self.frames as f64 / 10.0;
        let store = self.fixture.manager.store.lock();
        for (n, done) in &mut self.done {
            let id = format!("s{n}");
            let sample = SAMPLES.get(*n);
            let total = sample.map_or(129.0 * MIB * 4.0, |s| s.4);
            let base = sample.map_or(11.8 * MIB, |s| s.6);
            let speed = base * (1.0 + 0.05 * (t * 1.3 + *n as f64).sin());
            *done = (*done + speed * 0.1).min(total);
            set_speed(self.fixture, &id, speed as u64, (total - *done) as u64);
            let parts = segments(&id, total as u64, *done as u64);
            store.replace_segments(&id, &parts).expect("segments");
            if let Some(view) = app.snapshot.iter_mut().find(|v| v.id == id) {
                view.downloaded = *done as u64;
                view.speed_bps = speed as u64;
                view.eta_secs = Some(((total - *done) / speed) as u64);
            }
            if app.selected_id.as_deref() == Some(id.as_str()) {
                app.selected_segments = parts;
            }
            if self.frames % 5 == 0 {
                if let Some(samples) = app.per_item_speed_samples.get_mut(&id) {
                    samples.pop_front();
                    samples.push_back(speed as u64);
                }
            }
        }
        drop(store);
        if self.frames % 5 == 0 {
            recount(self.fixture);
        }
    }

    fn frame(&mut self, harness: &mut Harness<'_, Option<MdmApp>>) {
        self.advance(state(harness));
        harness.step();
        let name = format!("{:03}.png", self.frames);
        snap(harness, self.dir.join(name));
        self.frames += 1;
    }

    fn hold(&mut self, harness: &mut Harness<'_, Option<MdmApp>>, frames: usize) {
        for _ in 0..frames {
            self.frame(harness);
        }
    }

    fn move_to(&mut self, harness: &mut Harness<'_, Option<MdmApp>>, to: egui::Pos2) {
        let from = self.cursor;
        for step in 1..=7 {
            let x = step as f32 / 7.0;
            let eased = x * x * (3.0 - 2.0 * x);
            self.cursor = from + (to - from) * eased;
            harness.event(egui::Event::PointerMoved(self.cursor));
            self.frame(harness);
        }
    }
}

fn button_center(harness: &Harness<'_, Option<MdmApp>>, name: &str) -> egui::Pos2 {
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, name)
        .rect()
        .center()
}

fn readme_demo(dir: &std::path::Path) {
    let dir = dir.join("demo");
    std::fs::create_dir_all(&dir).expect("demo dir");
    let fixture = readme_fixture("dark", "full");
    let mut harness = readme_main(&fixture, 1.0, egui::Theme::Dark);
    harness.run_steps(20);
    let mut film = Film {
        fixture: &fixture,
        dir,
        frames: 0,
        cursor: egui::pos2(700.0, 480.0),
        done: SAMPLES
            .iter()
            .enumerate()
            .filter(|(_, s)| s.6 > 0.0)
            .map(|(n, s)| (n, s.5))
            .collect(),
    };
    film.hold(&mut harness, 18);

    let button = button_center(&harness, "New Download");
    film.move_to(&mut harness, button);
    film.hold(&mut harness, 2);
    // Not a click: the real button would read the clipboard of this computer.
    state(&mut harness).open_new_dialog_with(None);
    film.hold(&mut harness, 10);

    let url = "https://downloads.example.com/Sintel-2048p.mkv";
    for end in (1..=url.len()).filter(|n| n % 3 == 0 || *n == url.len()) {
        state(&mut harness).new_dialog.url_text = url[..end].into();
        film.frame(&mut harness);
    }
    film.hold(&mut harness, 8);

    let start = button_center(&harness, "Start");
    film.move_to(&mut harness, start);
    film.hold(&mut harness, 2);
    // Not a click either: the real button would go to the network.
    let total = 129.0 * MIB * 4.0;
    let new: Sample = ("Sintel-2048p.mkv", "videos", "default", "downloading", total, 0.0, 0.0);
    {
        let mut record = record(11, &new);
        record.created_at = SAMPLE_TIME + 60;
        record.id = "s11".into();
        fixture.manager.store.lock().insert_download(&record).expect("new");
    }
    film.done.push((11, 6.0 * MIB));
    set_speed(&fixture, "s11", (11.8 * MIB) as u64, total as u64);
    recount(&fixture);
    let app = state(&mut harness);
    app.new_dialog.open = false;
    app.snapshot = fixture.manager.snapshot().expect("snapshot");
    app.per_item_speed_samples
        .insert("s11".into(), history((11.8 * MIB) as u64, 5.0));
    app.push_toast(ToastKind::Success, "Download added.");
    film.hold(&mut harness, 24);

    let row = row_rect(&harness, "Sintel-2048p.mkv");
    let point = egui::pos2(row.left() + 250.0, row.center().y);
    film.move_to(&mut harness, point);
    film.hold(&mut harness, 3);
    state(&mut harness).select_single_row("s11", true);
    film.hold(&mut harness, 34);

    for (mode, tip) in [(ThemeMode::Light, "Theme"), (ThemeMode::Dark, "Theme")] {
        let toggle = harness
            .query_all_by_label_contains(tip)
            .next()
            .map(|n| n.rect().center())
            .expect("theme button");
        film.move_to(&mut harness, toggle);
        let ctx = harness.ctx.clone();
        let app = state(&mut harness);
        app.set_theme_mode(mode);
        app.apply_palette(&ctx);
        film.hold(&mut harness, 16);
    }
}

/// Renders the images of `docs/images` from made-up downloads.
#[test]
fn readme_screenshots() {
    let Some(dir) = std::env::var_os("DOWNLARK_README_SHOTS").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).expect("shot dir");
    let _one_renderer = RENDERING.lock().unwrap_or_else(|e| e.into_inner());
    readme_stills(&dir);
    readme_demo(&dir);
    readme_windows(&dir);
}
