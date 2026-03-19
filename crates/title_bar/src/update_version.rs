use gpui::{Empty, Render};
use ui::prelude::*;

pub struct UpdateVersion {
    dismissed: bool,
}

impl UpdateVersion {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self { dismissed: false }
    }

    pub fn update_simulation(&mut self, cx: &mut Context<Self>) {
        cx.notify()
    }

    pub fn show_update_in_menu_bar(&self) -> bool {
        false
    }
}

impl Render for UpdateVersion {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}
