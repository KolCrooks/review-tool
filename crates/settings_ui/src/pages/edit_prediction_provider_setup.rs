use gpui::{AnyElement, ScrollHandle, Window, prelude::*};

use crate::SettingsWindow;

pub(crate) fn render_edit_prediction_setup_page(
    _settings_window: &SettingsWindow,
    _scroll_handle: &ScrollHandle,
    _window: &mut Window,
    _cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    gpui::Empty.into_any_element()
}
