use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use editor::Editor;
use gpui::{AsyncApp, WindowHandle};
use settings::Settings;
use util::paths::PathWithPosition;
use workspace::{AppState, MultiWorkspace, SerializedWorkspaceLocation};

pub use settings::SshConnection;

#[derive(Clone, PartialEq)]
pub enum Connection {
    Ssh(SshConnection),
}

pub struct RemoteSettings {
    pub ssh_connections: Vec<SshConnection>,
    pub read_ssh_config: bool,
}

impl RemoteSettings {
    pub fn ssh_connections(&self) -> impl Iterator<Item = SshConnection> + use<> {
        self.ssh_connections.clone().into_iter()
    }
}

impl Settings for RemoteSettings {
    fn from_settings(content: &settings::SettingsContent) -> Self {
        let remote = &content.remote;
        Self {
            ssh_connections: remote.ssh_connections.clone().unwrap_or_default(),
            read_ssh_config: remote.read_ssh_config.unwrap_or(false),
        }
    }
}

pub async fn open_remote_project(
    _connection_options: SerializedWorkspaceLocation,
    _paths: Vec<PathBuf>,
    _app_state: Arc<AppState>,
    _open_options: workspace::OpenOptions,
    _cx: &mut AsyncApp,
) -> Result<()> {
    anyhow::bail!("Remote project support has been removed")
}

pub fn navigate_to_positions(
    window: &WindowHandle<MultiWorkspace>,
    items: impl IntoIterator<Item = Option<Box<dyn workspace::item::ItemHandle>>>,
    positions: &[PathWithPosition],
    cx: &mut AsyncApp,
) {
    for (item, path) in items.into_iter().zip(positions) {
        let Some(item) = item else {
            continue;
        };
        let Some(row) = path.row else {
            continue;
        };
        if let Some(active_editor) = item.downcast::<Editor>() {
            window
                .update(cx, |_, window, cx| {
                    active_editor.update(cx, |editor, cx| {
                        let row = row.saturating_sub(1);
                        let col = path.column.unwrap_or(0).saturating_sub(1);
                        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
                            return;
                        };
                        let buffer_snapshot = buffer.read(cx).snapshot();
                        let point = buffer_snapshot.point_from_external_input(row, col);
                        editor.go_to_singleton_buffer_point(point, window, cx);
                    });
                })
                .ok();
        }
    }
}
