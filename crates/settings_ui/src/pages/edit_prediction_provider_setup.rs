use gpui::{AnyElement, Entity, ScrollHandle, Task, Window, prelude::*};
use ui::{
    prelude::*, ConfiguredApiCard, Divider, Icon, IconName, Label, LabelCommon, LabelSize,
    h_flex, v_flex,
};

use crate::SettingsWindow;
use crate::components::SettingsInputField;

const ANTHROPIC_CREDENTIALS_URL: &str = "https://api.anthropic.com";

// ── Credential status tracker ────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum KeyStatus {
    Loading,
    Configured,
    FromEnvVar,
    NotConfigured,
}

struct ApiKeyTracker {
    status: KeyStatus,
    _load_task: Option<Task<()>>,
}

impl ApiKeyTracker {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let env_key = std::env::var("ANTHROPIC_API_KEY").ok().filter(|k| !k.is_empty());
        if env_key.is_some() {
            return Self {
                status: KeyStatus::FromEnvVar,
                _load_task: None,
            };
        }

        let read_task = cx.read_credentials(ANTHROPIC_CREDENTIALS_URL);
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = read_task.await;
            let has_key = result
                .ok()
                .flatten()
                .map(|(_, bytes)| !bytes.is_empty())
                .unwrap_or(false);

            this.update(cx, |this, cx| {
                this.status = if has_key {
                    KeyStatus::Configured
                } else {
                    KeyStatus::NotConfigured
                };
                cx.notify();
            })
            .ok();
        });

        Self {
            status: KeyStatus::Loading,
            _load_task: Some(task),
        }
    }
}

// ── Page render ──────────────────────────────────────────────────────

pub(crate) fn render_edit_prediction_setup_page(
    _settings_window: &SettingsWindow,
    scroll_handle: &ScrollHandle,
    window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let tracker: Entity<ApiKeyTracker> =
        window.use_keyed_state("api-key-tracker", cx, ApiKeyTracker::new);

    let status = tracker.read(cx).status;

    v_flex()
        .id("provider-setup-page")
        .min_w_0()
        .size_full()
        .pt_2p5()
        .px_8()
        .pb_16()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .child(render_anthropic_section(status, tracker, window, cx))
        .into_any_element()
}

fn render_anthropic_section(
    status: KeyStatus,
    tracker: Entity<ApiKeyTracker>,
    _window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> impl IntoElement {
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(Icon::new(IconName::ZedAssistant).size(IconSize::Medium))
                .child(
                    Label::new("Anthropic")
                        .size(LabelSize::Large)
                        .weight(gpui::FontWeight::SEMIBOLD),
                ),
        )
        .child(
            Label::new("Used for the AI Review Tour. Enter your API key from console.anthropic.com.")
                .size(LabelSize::Small)
                .color(Color::Muted),
        )
        .child(Divider::horizontal())
        .child(render_anthropic_key_field(status, tracker, cx))
}

fn render_anthropic_key_field(
    status: KeyStatus,
    tracker: Entity<ApiKeyTracker>,
    _cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    match status {
        KeyStatus::Loading => {
            Label::new("Checking for API key...")
                .size(LabelSize::Small)
                .color(Color::Muted)
                .into_any_element()
        }
        KeyStatus::FromEnvVar => {
            ConfiguredApiCard::new("API key set via ANTHROPIC_API_KEY")
                .disabled(true)
                .tooltip_label("Key is provided by environment variable")
                .into_any_element()
        }
        KeyStatus::Configured => {
            let tracker_for_reset = tracker.clone();
            ConfiguredApiCard::new("Anthropic API key configured")
                .tooltip_label("Remove the stored API key")
                .on_click(move |_, _window, cx| {
                    let delete_task =
                        cx.delete_credentials(ANTHROPIC_CREDENTIALS_URL);
                    let tracker = tracker_for_reset.clone();
                    cx.spawn(async move |cx| {
                        delete_task.await.ok();
                        tracker.update(cx, |tracker, cx| {
                            tracker.status = KeyStatus::NotConfigured;
                            cx.notify();
                        });
                    })
                    .detach();
                })
                .into_any_element()
        }
        KeyStatus::NotConfigured => {
            let tracker_for_save = tracker.clone();
            v_flex()
                .gap_1()
                .child(
                    Label::new("Enter your Anthropic API key")
                        .size(LabelSize::Small),
                )
                .child(
                    SettingsInputField::new()
                        .with_id("anthropic-api-key-input")
                        .with_placeholder("sk-ant-...")
                        .display_confirm_button()
                        .clear_on_confirm()
                        .tab_index(1)
                        .on_confirm(move |value, _window, cx| {
                            if let Some(key) = value {
                                let write_task = cx.write_credentials(
                                    ANTHROPIC_CREDENTIALS_URL,
                                    "Bearer",
                                    key.as_bytes(),
                                );
                                let tracker = tracker_for_save.clone();
                                cx.spawn(async move |cx| {
                                    write_task.await.ok();
                                    tracker.update(cx, |tracker, cx| {
                                        tracker.status = KeyStatus::Configured;
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }
                        }),
                )
                .into_any_element()
        }
    }
}
