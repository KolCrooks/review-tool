use anyhow::Result;
use editor::Editor;
use gpui::{
    actions, Action, AnyElement, App, AsyncWindowContext, Context, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, Pixels, Render, SharedString, Subscription, Task, WeakEntity, Window,
};
use http_client::HttpClient;
use markdown::{Markdown, MarkdownElement, MarkdownStyle};
use review_llm::{LlmClient, TourRequest, TourStep};
use review_session::ActiveReview;
use sem_diff::SemDiffResult;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use theme::ActiveTheme;
use ui::{prelude::*, Icon, IconName, IconSize, Label, LabelCommon, LabelSize, h_flex, v_flex};
use util::ResultExt;
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

const REVIEW_TOUR_PANEL_KEY: &str = "ReviewTourPanel";

/// The URL used as the keychain key for Anthropic API credentials.
/// This matches the URL used by Zed's settings UI when storing API keys.
const ANTHROPIC_CREDENTIALS_URL: &str = "https://api.anthropic.com";

actions!(
    review_tour,
    [
        /// Toggles focus on the review tour panel.
        ToggleFocus,
        /// Navigate to the next tour step.
        NextStep,
        /// Navigate to the previous tour step.
        PreviousStep,
    ]
);

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(|workspace, _: &ToggleFocus, window, cx| {
            workspace.toggle_panel_focus::<ReviewTourPanel>(window, cx);
        });
    })
    .detach();
}

// ── Tour generation state ────────────────────────────────────────────

enum TourState {
    /// No active review, nothing to show.
    Idle,
    /// Computing semantic diff before calling LLM.
    ComputingSemDiff,
    /// Waiting for LLM response.
    GeneratingTour,
    /// Tour generated successfully.
    Ready {
        steps: Vec<TourStepEntry>,
        current_step: usize,
    },
    /// Tour generation failed.
    Error(String),
    /// No API key configured.
    NeedsApiKey,
}

struct TourStepEntry {
    step: TourStep,
    markdown: Entity<Markdown>,
}

// ── Panel ────────────────────────────────────────────────────────────

pub struct ReviewTourPanel {
    workspace: WeakEntity<Workspace>,
    focus_handle: FocusHandle,
    state: TourState,
    width: Option<Pixels>,
    http_client: Arc<dyn HttpClient>,
    generation_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ReviewTourPanel {
    pub fn new(
        workspace: &mut Workspace,
        _window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let weak_workspace = workspace.weak_handle();
        let http_client: Arc<dyn HttpClient> = workspace.app_state().client.http_client();

        cx.new(|cx| {
            let focus_handle = cx.focus_handle();
            let mut subscriptions = Vec::new();

            subscriptions.push(cx.observe_global::<ActiveReview>(|this: &mut Self, cx| {
                if ActiveReview::is_active(cx) {
                    this.start_tour_generation(cx);
                } else {
                    this.state = TourState::Idle;
                    this.generation_task = None;
                    cx.notify();
                }
            }));

            let mut panel = Self {
                workspace: weak_workspace,
                focus_handle,
                state: TourState::Idle,
                width: None,
                http_client,
                generation_task: None,
                _subscriptions: subscriptions,
            };

            if ActiveReview::is_active(cx) {
                panel.start_tour_generation(cx);
            }

            panel
        })
    }

    pub async fn load(
        workspace: WeakEntity<Workspace>,
        mut cx: AsyncWindowContext,
    ) -> Result<Entity<Self>> {
        workspace.update_in(&mut cx, |workspace, window, cx| {
            Self::new(workspace, window, cx)
        })
    }

    fn start_tour_generation(&mut self, cx: &mut Context<Self>) {
        let review = match ActiveReview::get(cx) {
            Some(review) => review,
            None => return,
        };

        let pr_title = review.pr_title.clone();
        let working_dir = review.working_dir.clone();
        let base_ref = review.base_ref.clone();
        let http_client = self.http_client.clone();

        // Try reading the API key from the OS keychain (where Zed's settings UI stores it),
        // then fall back to the ANTHROPIC_API_KEY environment variable.
        let keychain_task = cx.read_credentials(ANTHROPIC_CREDENTIALS_URL);

        self.state = TourState::ComputingSemDiff;
        cx.notify();

        self.generation_task = Some(cx.spawn(async move |this, cx| {
            let keychain_key = keychain_task
                .await
                .ok()
                .flatten()
                .and_then(|(_, bytes)| String::from_utf8(bytes).ok());

            let env_key = std::env::var("ANTHROPIC_API_KEY").ok();

            let api_key = match keychain_key.or(env_key) {
                Some(key) if !key.is_empty() => key,
                _ => {
                    this.update(cx, |this, cx| {
                        this.state = TourState::NeedsApiKey;
                        cx.notify();
                    })
                    .log_err();
                    return;
                }
            };

            let llm_client = Arc::new(LlmClient::with_api_key(http_client, api_key));

            let working_dir_clone = working_dir.clone();
            let base_ref_clone = base_ref.clone();
            let diff_data_result = cx
                .background_spawn(async move {
                    compute_diff_data_from_git(&working_dir_clone, &base_ref_clone)
                })
                .await;

            let diff_data = match diff_data_result {
                Ok(data) => data,
                Err(err) => {
                    this.update(cx, |this, cx| {
                        this.state =
                            TourState::Error(format!("Failed to compute diff: {}", err));
                        cx.notify();
                    })
                    .log_err();
                    return;
                }
            };

            this.update(cx, |this, cx| {
                this.state = TourState::GeneratingTour;
                cx.notify();
            })
            .log_err();

            let tour_request = TourRequest {
                pr_title,
                pr_body: None,
                sem_diff: diff_data.sem_diff,
                git_diff: diff_data.git_diff,
                changed_files: diff_data.changed_files,
            };

            let tour_result = llm_client.generate_tour(tour_request).await;

            this.update(cx, |this, cx| {
                match tour_result {
                    Ok(steps) => {
                        let entries: Vec<TourStepEntry> = steps
                            .into_iter()
                            .map(|step| {
                                let markdown = cx.new(|cx| {
                                    Markdown::new(step.explanation.clone().into(), None, None, cx)
                                });
                                TourStepEntry { step, markdown }
                            })
                            .collect();
                        this.state = TourState::Ready {
                            steps: entries,
                            current_step: 0,
                        };
                    }
                    Err(err) => {
                        this.state =
                            TourState::Error(format!("Tour generation failed: {}", err));
                    }
                }
                cx.notify();
            })
            .log_err();
        }));
    }

    fn navigate_to_step(&self, step_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (file_path, start_line) = match &self.state {
            TourState::Ready { steps, .. } => {
                if let Some(entry) = steps.get(step_index) {
                    (entry.step.file_path.clone(), entry.step.start_line)
                } else {
                    return;
                }
            }
            _ => return,
        };

        let working_dir = ActiveReview::get(cx)
            .map(|r| r.working_dir.clone());
        let Some(working_dir) = working_dir else {
            return;
        };

        let abs_path = working_dir.join(&file_path);
        let workspace = self.workspace.clone();

        cx.spawn_in(window, async move |_, cx| {
            let opened = workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.open_abs_path(
                        abs_path.to_path_buf(),
                        workspace::OpenOptions::default(),
                        window,
                        cx,
                    )
                })
                .ok();

            if let Some(opened) = opened {
                if let Some(item) = opened.await.log_err() {
                    if let Some(line) = start_line {
                        workspace
                            .update_in(cx, |_, window, cx| {
                                if let Some(editor) = item.act_as::<Editor>(cx) {
                                    editor.update(cx, |editor, cx| {
                                        let point = language::Point::new(
                                            line.saturating_sub(1),
                                            0,
                                        );
                                        editor.go_to_singleton_buffer_point(
                                            point, window, cx,
                                        );
                                    });
                                }
                            })
                            .log_err();
                    }
                }
            }
        })
        .detach();
    }

    fn go_to_next_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let TourState::Ready {
            steps,
            current_step,
        } = &mut self.state
        {
            if *current_step + 1 < steps.len() {
                *current_step += 1;
                let step_index = *current_step;
                cx.notify();
                self.navigate_to_step(step_index, window, cx);
            }
        }
    }

    fn go_to_previous_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let TourState::Ready { current_step, .. } = &mut self.state {
            if *current_step > 0 {
                *current_step -= 1;
                let step_index = *current_step;
                cx.notify();
                self.navigate_to_step(step_index, window, cx);
            }
        }
    }

    fn regenerate_tour(&mut self, cx: &mut Context<Self>) {
        self.generation_task = None;
        self.start_tour_generation(cx);
    }

    // ── Rendering ────────────────────────────────────────────────────

    fn render_idle(&self, _cx: &App) -> impl IntoElement {
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .child(
                Label::new("No active review")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
    }

    fn render_needs_api_key(&self, _cx: &App) -> impl IntoElement {
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                Label::new("Anthropic API Key Required")
                    .size(LabelSize::Default)
                    .color(Color::Warning),
            )
            .child(
                Label::new("Configure your Anthropic API key in\nZed settings or set ANTHROPIC_API_KEY")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
    }

    fn render_loading(&self, message: SharedString, _cx: &App) -> impl IntoElement {
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_2()
            .child(Label::new(message).size(LabelSize::Small).color(Color::Muted))
    }

    fn render_error(&self, error: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                Label::new("Tour Generation Failed")
                    .size(LabelSize::Default)
                    .color(Color::Error),
            )
            .child(Label::new(error).size(LabelSize::Small).color(Color::Muted))
            .child(
                Button::new("retry", "Retry")
                    .style(ButtonStyle::Filled)
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.regenerate_tour(cx);
                    })),
            )
    }

    fn render_tour_content(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (steps, current_step) = match &self.state {
            TourState::Ready {
                steps,
                current_step,
            } => (steps, *current_step),
            _ => return v_flex().into_any_element(),
        };

        let total = steps.len();
        let theme = cx.theme();

        let mut list = v_flex()
            .id("tour-step-list")
            .flex_1()
            .overflow_y_scroll();

        // Navigation header
        let nav = h_flex()
            .w_full()
            .px_2()
            .py_1()
            .gap_1()
            .items_center()
            .justify_between()
            .child(
                Button::new("prev", "Previous")
                    .style(ButtonStyle::Subtle)
                    .start_icon(Icon::new(IconName::ArrowLeft).size(IconSize::Small))
                    .disabled(current_step == 0)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.go_to_previous_step(window, cx);
                    })),
            )
            .child(
                Label::new(format!("{} / {}", current_step + 1, total))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                Button::new("next", "Next")
                    .style(ButtonStyle::Subtle)
                    .end_icon(Icon::new(IconName::ArrowRight).size(IconSize::Small))
                    .disabled(current_step + 1 >= total)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.go_to_next_step(window, cx);
                    })),
            );

        list = list.child(nav);

        // Render each step
        for (index, entry) in steps.iter().enumerate() {
            let is_current = index == current_step;
            let step_number = index + 1;

            let bg = if is_current {
                theme.colors().ghost_element_selected
            } else {
                theme.colors().ghost_element_background
            };

            let border_color = if is_current {
                theme.colors().border_focused
            } else {
                theme.colors().border_transparent
            };

            let markdown_style = MarkdownStyle {
                base_text_style: window.text_style(),
                ..Default::default()
            };

            let step_element = v_flex()
                .id(ElementId::Name(format!("tour-step-{}", index).into()))
                .w_full()
                .px_2()
                .py_1()
                .mb_1()
                .bg(bg)
                .border_l_2()
                .border_color(border_color)
                .rounded_md()
                .cursor_pointer()
                .on_click({
                    let step_index = index;
                    cx.listener(move |this, _, window, cx| {
                        if let TourState::Ready { current_step, .. } = &mut this.state {
                            *current_step = step_index;
                            cx.notify();
                        }
                        this.navigate_to_step(step_index, window, cx);
                    })
                })
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(20.))
                                .h(px(20.))
                                .rounded_full()
                                .bg(if is_current {
                                    theme.colors().text_accent
                                } else {
                                    theme.colors().text_muted
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Label::new(format!("{}", step_number))
                                        .size(LabelSize::XSmall)
                                        .color(Color::Default),
                                ),
                        )
                        .child(
                            Label::new(entry.step.title.clone())
                                .size(LabelSize::Small)
                                .weight(gpui::FontWeight::SEMIBOLD),
                        ),
                )
                .child(
                    h_flex().pl(px(28.)).child(
                        Label::new(entry.step.file_path.clone())
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    ),
                )
                .when(is_current, |el| {
                    el.child(
                        div()
                            .pl(px(28.))
                            .pt_1()
                            .child(MarkdownElement::new(
                                entry.markdown.clone(),
                                markdown_style,
                            )),
                    )
                });

            list = list.child(step_element);
        }

        // Regenerate button at the bottom
        list = list.child(
            h_flex().w_full().px_2().py_2().justify_center().child(
                Button::new("regenerate", "Regenerate Tour")
                    .style(ButtonStyle::Subtle)
                    .start_icon(Icon::new(IconName::ArrowCircle).size(IconSize::Small))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.regenerate_tour(cx);
                    })),
            ),
        );

        list.into_any_element()
    }
}

impl panel::PanelHeader for ReviewTourPanel {}

impl Focusable for ReviewTourPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for ReviewTourPanel {}

impl Render for ReviewTourPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content: AnyElement = match &self.state {
            TourState::Idle => self.render_idle(cx).into_any_element(),
            TourState::NeedsApiKey => self.render_needs_api_key(cx).into_any_element(),
            TourState::ComputingSemDiff => self
                .render_loading("Computing semantic diff...".into(), cx)
                .into_any_element(),
            TourState::GeneratingTour => self
                .render_loading("Generating tour...".into(), cx)
                .into_any_element(),
            TourState::Error(err) => {
                let err: SharedString = err.clone().into();
                self.render_error(err, cx).into_any_element()
            }
            TourState::Ready { .. } => self.render_tour_content(window, cx).into_any_element(),
        };

        v_flex()
            .key_context("ReviewTourPanel")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(cx.theme().colors().panel_background)
            .on_action(cx.listener(|this, _: &NextStep, window, cx| {
                this.go_to_next_step(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousStep, window, cx| {
                this.go_to_previous_step(window, cx);
            }))
            .child(
                h_flex()
                    .h(px(29.))
                    .w_full()
                    .px_2()
                    .flex_none()
                    .items_center()
                    .child(
                        Label::new("AI Review Tour")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
            )
            .child(content)
    }
}

impl Panel for ReviewTourPanel {
    fn persistent_name() -> &'static str {
        "ReviewTourPanel"
    }
    fn panel_key() -> &'static str {
        REVIEW_TOUR_PANEL_KEY
    }
    fn position(&self, _: &Window, _cx: &App) -> DockPosition {
        DockPosition::Right
    }
    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Left | DockPosition::Right)
    }
    fn set_position(&mut self, _: DockPosition, _: &mut Window, _: &mut Context<Self>) {}
    fn size(&self, _: &Window, _cx: &App) -> Pixels {
        self.width.unwrap_or(px(320.))
    }
    fn set_size(&mut self, size: Option<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        self.width = size;
        cx.notify();
    }
    fn icon(&self, _: &Window, cx: &App) -> Option<IconName> {
        if ActiveReview::is_active(cx) {
            Some(IconName::Sparkle)
        } else {
            None
        }
    }
    fn icon_tooltip(&self, _: &Window, _cx: &App) -> Option<&'static str> {
        Some("AI Review Tour")
    }
    fn icon_label(&self, _: &Window, cx: &App) -> Option<String> {
        if !ActiveReview::is_active(cx) {
            return None;
        }
        match &self.state {
            TourState::Ready {
                steps,
                current_step,
            } => Some(format!("{}/{}", current_step + 1, steps.len())),
            TourState::GeneratingTour | TourState::ComputingSemDiff => Some("...".to_string()),
            _ => None,
        }
    }
    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleFocus)
    }
    fn starts_open(&self, _: &Window, cx: &App) -> bool {
        ActiveReview::is_active(cx)
    }
    fn activation_priority(&self) -> u32 {
        2
    }
}

// ── Compute sem diff from git ─────────────────────────────────────────

struct DiffData {
    sem_diff: SemDiffResult,
    git_diff: String,
    changed_files: Vec<String>,
}

fn compute_diff_data_from_git(working_dir: &Path, base_ref: &str) -> Result<DiffData> {
    let merge_base_output = Command::new("git")
        .args(["merge-base", "HEAD", &format!("origin/{}", base_ref)])
        .current_dir(working_dir)
        .output()
        .map_err(|e| anyhow::anyhow!("failed to run git merge-base: {}", e))?;

    let merge_base = if merge_base_output.status.success() {
        String::from_utf8_lossy(&merge_base_output.stdout)
            .trim()
            .to_string()
    } else {
        "HEAD~1".to_string()
    };

    let diff_output = Command::new("git")
        .args([
            "diff",
            "--name-status",
            &format!("{}...HEAD", merge_base),
        ])
        .current_dir(working_dir)
        .output()
        .map_err(|e| anyhow::anyhow!("failed to run git diff: {}", e))?;

    if !diff_output.status.success() {
        let stderr = String::from_utf8_lossy(&diff_output.stderr);
        anyhow::bail!("git diff failed: {}", stderr);
    }

    let diff_text = String::from_utf8_lossy(&diff_output.stdout);
    let mut file_changes = Vec::new();
    let mut changed_files = Vec::new();

    for line in diff_text.lines() {
        let parts: Vec<&str> = line.splitn(2, '\t').collect();
        if parts.len() < 2 {
            continue;
        }
        let status = parts[0];
        let path = parts[1];
        changed_files.push(path.to_string());

        let file_change = match status.chars().next() {
            Some('A') => {
                let content = git_show(working_dir, "HEAD", path).unwrap_or_default();
                sem_diff::file_change_added(path, content)
            }
            Some('D') => {
                let content =
                    git_show(working_dir, &merge_base, path).unwrap_or_default();
                sem_diff::file_change_deleted(path, content)
            }
            Some('M') => {
                let before =
                    git_show(working_dir, &merge_base, path).unwrap_or_default();
                let after = git_show(working_dir, "HEAD", path).unwrap_or_default();
                sem_diff::file_change_modified(path, before, after)
            }
            _ => continue,
        };
        file_changes.push(file_change);
    }

    // Get the actual unified diff for the LLM prompt
    let unified_diff_output = Command::new("git")
        .args(["diff", &format!("{}...HEAD", merge_base)])
        .current_dir(working_dir)
        .output()
        .map_err(|e| anyhow::anyhow!("failed to run git diff: {}", e))?;

    let git_diff = if unified_diff_output.status.success() {
        String::from_utf8_lossy(&unified_diff_output.stdout).to_string()
    } else {
        String::new()
    };

    Ok(DiffData {
        sem_diff: sem_diff::compute_diff(&file_changes),
        git_diff,
        changed_files,
    })
}

fn git_show(working_dir: &Path, revision: &str, path: &str) -> Option<String> {
    let output = Command::new("git")
        .args(["show", &format!("{}:{}", revision, path)])
        .current_dir(working_dir)
        .output()
        .ok()?;

    if output.status.success() {
        String::from_utf8(output.stdout).ok()
    } else {
        None
    }
}
