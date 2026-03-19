// Stub - will be deleted in Phase 2/3
use std::path::PathBuf;

use anyhow::Result;
use gpui::AsyncApp;

pub struct AutoUpdater;

impl AutoUpdater {
    pub async fn download_remote_server_release(
        _release_channel: release_channel::ReleaseChannel,
        _version: Option<semver::Version>,
        _os: &str,
        _arch: &str,
        _status_callback: impl FnMut(&str, &mut AsyncApp) + Send + 'static,
        _cx: &mut AsyncApp,
    ) -> Result<PathBuf> {
        anyhow::bail!("auto_update stub: download not available")
    }

    pub async fn get_remote_server_release_url(
        _release_channel: release_channel::ReleaseChannel,
        _version: Option<semver::Version>,
        _os: &str,
        _arch: &str,
        _cx: &mut AsyncApp,
    ) -> Result<Option<String>> {
        Ok(None)
    }
}
