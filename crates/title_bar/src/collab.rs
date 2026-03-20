use gpui::{IntoElement, Styled};
use ui::prelude::*;

use crate::TitleBar;

impl TitleBar {
    pub(crate) fn render_collaborator_list(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div().id("collaborator-list").flex_1().w_full()
    }

    pub(crate) fn render_call_controls(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        Vec::new()
    }
}
