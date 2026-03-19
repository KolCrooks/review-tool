use std::sync::Arc;

use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Render, WeakEntity,
    Window,
};
use project::Fs;
use ui::prelude::*;
use workspace::{ModalView, Workspace};

pub struct RemoteServerProjects {
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for RemoteServerProjects {}

impl ModalView for RemoteServerProjects {}

impl Focusable for RemoteServerProjects {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl RemoteServerProjects {
    pub fn new(
        _create_new_window: bool,
        _fs: Arc<dyn Fs>,
        _window: &mut Window,
        _workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
        }
    }

    #[cfg(target_os = "windows")]
    pub fn wsl(
        _create_new_window: bool,
        _fs: Arc<dyn Fs>,
        _window: &mut Window,
        _workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn popover(
        _fs: Arc<dyn Fs>,
        _workspace: WeakEntity<Workspace>,
        _create_new_window: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let server = Self {
                focus_handle: cx.focus_handle(),
            };
            server.focus_handle(cx).focus(window, cx);
            server
        })
    }
}

impl Render for RemoteServerProjects {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus_handle)
            .child(
                Label::new("Remote server support has been removed.")
                    .color(Color::Muted),
            )
    }
}
