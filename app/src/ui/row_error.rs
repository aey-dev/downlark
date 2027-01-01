//! What an error asks the user to do, shared by the list row, inspector and banner.

use egui_phosphor::regular as icons;

use super::{MdmApp, RowAction};
use crate::engine::errors::{describe_error_text_lang, ErrorAction, ErrorGuidance};
use crate::engine::DownloadView;
use crate::i18n::Lang;
use crate::platform;

pub(super) struct RowError {
    pub guidance: ErrorGuidance,
    /// The engine's own `error_action` wins over the guidance text.
    pub action: ErrorAction,
    pub is_proxy: bool,
}

pub(super) fn row_error(item: &DownloadView, lang: Lang) -> RowError {
    let raw = item.error.as_deref().unwrap_or("");
    let guidance = describe_error_text_lang(raw, lang);
    let action = match item.error_action.as_deref() {
        Some("editAuth") => ErrorAction::EditAuth,
        Some("refreshLink") => ErrorAction::RefreshLink,
        Some("openSettings") => ErrorAction::OpenSettings,
        Some("checkDisk") => ErrorAction::CheckDisk,
        Some("openInBrowser") => ErrorAction::OpenInBrowser,
        _ => guidance.action,
    };
    RowError {
        guidance,
        action,
        is_proxy: is_proxy_auth(raw),
    }
}

/// 407 is the proxy asking for credentials, 401 the server.
pub(super) fn is_proxy_auth(raw: &str) -> bool {
    raw.contains("407")
}

/// Label and icon of the button for `action`.
pub(super) fn action_button(action: ErrorAction, lang: Lang) -> Option<(&'static str, &'static str)> {
    let (key, icon) = match action {
        ErrorAction::Retry => ("retry", icons::ARROW_CLOCKWISE),
        ErrorAction::RefreshLink => ("refreshLink", icons::ARROWS_CLOCKWISE),
        ErrorAction::OpenSettings => ("openSettings", icons::GEAR),
        ErrorAction::CheckDisk => ("checkDisk", icons::GEAR),
        ErrorAction::OpenInBrowser => ("openInBrowser", icons::GLOBE),
        ErrorAction::EditAuth => ("editAuth", icons::LOCK_KEY),
        ErrorAction::None => return None,
    };
    Some((crate::i18n::error_action_label(lang, key), icon))
}

impl MdmApp {
    pub(super) fn run_error_action(&mut self, id: Option<&str>, action: ErrorAction, is_proxy: bool) {
        match action {
            ErrorAction::Retry => {
                if let Some(id) = id {
                    self.perform_row_action(id, RowAction::Retry);
                }
            }
            ErrorAction::RefreshLink => {
                if let Some(id) = id {
                    self.perform_row_action(id, RowAction::Refresh);
                }
            }
            ErrorAction::EditAuth => {
                if let Some(id) = id {
                    self.auth_modal = Some((id.to_string(), String::new(), String::new(), is_proxy));
                }
            }
            ErrorAction::OpenSettings | ErrorAction::CheckDisk => {
                self.navigate_to(super::NavSection::Settings);
            }
            ErrorAction::OpenInBrowser => {
                if let Some(item) = id.and_then(|id| self.snapshot.iter().find(|d| d.id == id)) {
                    platform::open_http_url(item.source_url.as_deref().unwrap_or(&item.url));
                }
            }
            ErrorAction::None => {}
        }
    }
}
