// Stub - will be deleted in Phase 2/3
use std::sync::Arc;

use gpui::{App, Context, Div, Empty, IntoElement, ParentElement, Render, Window, div};

pub struct EditPredictionOnboarding;

impl EditPredictionOnboarding {
    pub fn new(
        _user_store: gpui::Entity<client::UserStore>,
        _client: Arc<client::Client>,
        _copilot_configured: bool,
        _on_zed_predict: Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>,
        _on_copilot: Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self
    }
}

impl Render for EditPredictionOnboarding {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub struct AgentPanelOnboarding;

impl AgentPanelOnboarding {
    pub fn new(
        _user_store: gpui::Entity<client::UserStore>,
        _client: Arc<client::Client>,
        _on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self
    }
}

impl Render for AgentPanelOnboarding {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

#[derive(Clone, gpui::IntoElement)]
pub struct YoungAccountBanner;

impl gpui::RenderOnce for YoungAccountBanner {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        Empty
    }
}

pub struct PlanDefinitions;

impl PlanDefinitions {
    pub fn pro_plan(&self) -> Div {
        div()
    }

    pub fn free_plan(&self) -> Div {
        div()
    }
}

#[derive(gpui::IntoElement)]
pub struct AgentPanelOnboardingCard {
    children: Vec<gpui::AnyElement>,
}

impl AgentPanelOnboardingCard {
    pub fn new() -> Self {
        Self {
            children: Vec::new(),
        }
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl gpui::RenderOnce for AgentPanelOnboardingCard {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        div().children(self.children)
    }
}
