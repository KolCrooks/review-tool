use gpui::Pixels;
use settings::RegisterSetting;
pub use settings::{DockSide, Settings};

#[derive(Debug, Clone, Copy, PartialEq, RegisterSetting)]
pub struct PrPanelSettings {
    pub button: bool,
    pub default_width: Pixels,
    pub dock: DockSide,
    pub auto_refresh_interval_secs: u64,
}

impl Settings for PrPanelSettings {
    fn from_settings(content: &settings::SettingsContent) -> Self {
        let panel = content.pr_panel.as_ref().unwrap();
        Self {
            button: panel.button.unwrap(),
            default_width: panel.default_width.map(gpui::px).unwrap(),
            dock: panel.dock.unwrap(),
            auto_refresh_interval_secs: panel.auto_refresh_interval_secs.unwrap(),
        }
    }
}
