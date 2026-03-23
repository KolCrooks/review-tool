mod pr_panel_settings;

use anyhow::Context as _;
use chrono::Utc;
use db::kvp::KeyValueStore;
use editor::Editor;
use fs::Fs;
use github_api::{GitHubApiClient, PullRequest, RepoInfo, ReviewStatusSummary};
use gpui::{
    actions, px, Action, App, AsyncWindowContext, Context, Entity, EventEmitter, FocusHandle,
    Focusable, IntoElement, KeyDownEvent, Pixels, Render, SharedString, Styled, Subscription,
    Task, WeakEntity, Window,
};
use panel::PanelHeader;
use pr_detail::PrDetailView;
use pr_panel_settings::PrPanelSettings;
use project::Project;
use serde::{Deserialize, Serialize};
use settings::{DockSide, Settings};
use std::sync::Arc;
use std::time::Duration;
use ui::{
    prelude::*, Avatar, Color, Icon, IconName, IconSize, Label, LabelCommon, LabelSize, ListItem,
    ListItemSpacing, Tooltip, h_flex, v_flex,
};
use util::{ResultExt, TryFutureExt};
use workspace::{
    Workspace,
    dock::{DockPosition, PanelEvent},
};

const PR_PANEL_KEY: &str = "PrPanel";

actions!(pr_panel, [ToggleFocus, Toggle, Refresh]);

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(|workspace, _: &ToggleFocus, window, cx| {
            workspace.toggle_panel_focus::<PrPanel>(window, cx);
        });
        workspace.register_action(|workspace, _: &Toggle, window, cx| {
            if !workspace.toggle_panel_focus::<PrPanel>(window, cx) {
                workspace.close_panel::<PrPanel>(window, cx);
            }
        });
    })
    .detach();
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SerializedPrPanel {
    width: Option<Pixels>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrFilter {
    All,
    AuthorMe,
    ReviewRequested,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrSort {
    Newest,
    Oldest,
    RecentlyUpdated,
}

struct PrWithReviewStatus {
    pull_request: PullRequest,
    review_status: ReviewStatusSummary,
    reviews_fetched: bool,
}

pub struct PrPanel {
    width: Option<Pixels>,
    focus_handle: FocusHandle,
    fs: Arc<dyn Fs>,
    project: Entity<Project>,
    workspace: WeakEntity<Workspace>,

    github_client: Arc<GitHubApiClient>,
    repo_info: Option<RepoInfo>,
    pull_requests: Vec<PrWithReviewStatus>,
    selected_index: Option<usize>,
    loading: bool,
    error_message: Option<String>,
    filter: PrFilter,
    sort: PrSort,
    filter_editor: Entity<Editor>,

    refresh_task: Option<Task<()>>,
    auto_refresh_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl PrPanel {
    pub async fn load(
        workspace: WeakEntity<Workspace>,
        mut cx: AsyncWindowContext,
    ) -> anyhow::Result<Entity<Self>> {
        let serialized_panel = match workspace
            .read_with(&cx, |workspace, _| Self::serialization_key(workspace))
            .ok()
            .flatten()
        {
            Some(serialization_key) => {
                let kvp = cx.update(|_, cx| KeyValueStore::global(cx))?;
                cx.background_spawn(async move { kvp.read_kvp(&serialization_key) })
                    .await
                    .context("loading pr panel")
                    .log_err()
                    .flatten()
                    .and_then(|panel| serde_json::from_str::<SerializedPrPanel>(&panel).log_err())
            }
            None => None,
        };

        workspace.update_in(&mut cx, |workspace, window, cx| {
            let panel = Self::new(workspace, window, cx);
            if let Some(serialized) = serialized_panel {
                panel.update(cx, |panel, cx| {
                    panel.width = serialized.width.map(|w| w.round());
                    cx.notify();
                });
            }
            panel
        })
    }

    fn new(
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let project = workspace.project().clone();
        let workspace_handle = cx.entity().downgrade();
        let fs = workspace.app_state().fs.clone();
        let http_client = workspace.app_state().client.http_client().clone();

        cx.new(|cx| {
            let focus_handle = cx.focus_handle();
            let github_client = Arc::new(GitHubApiClient::new(http_client));

            let filter_editor = cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder_text("Filter PRs…", window, cx);
                editor
            });

            let filter_subscription = cx.subscribe_in(
                &filter_editor,
                window,
                |_this: &mut Self, _, event, _, cx| {
                    if let editor::EditorEvent::BufferEdited = event {
                        cx.notify();
                    }
                },
            );

            Self {
                width: None,
                focus_handle,
                fs,
                project,
                workspace: workspace_handle,
                github_client,
                repo_info: None,
                pull_requests: Vec::new(),
                selected_index: None,
                loading: false,
                error_message: None,
                filter: PrFilter::All,
                sort: PrSort::RecentlyUpdated,
                filter_editor,
                refresh_task: None,
                auto_refresh_task: None,
                _subscriptions: vec![filter_subscription],
            }
        })
    }

    fn serialization_key(workspace: &Workspace) -> Option<String> {
        workspace
            .database_id()
            .map(|id| i64::from(id).to_string())
            .or(workspace.session_id())
            .map(|id| format!("{PR_PANEL_KEY}-{id:?}"))
    }

    fn ensure_repo_info(&mut self, cx: &Context<Self>) {
        if self.repo_info.is_some() {
            return;
        }
        self.repo_info = detect_repo_info_sync(&self.project, cx);
    }

    fn fetch_pull_requests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_repo_info(cx);

        let client = self.github_client.clone();
        let Some(repo_info) = self.repo_info.clone() else {
            self.error_message =
                Some("Could not detect GitHub repository from git remote".into());
            cx.notify();
            return;
        };

        if !client.has_token() {
            self.error_message = Some("GITHUB_TOKEN not set. Set it to fetch PRs.".into());
            cx.notify();
            return;
        }

        self.loading = true;
        self.error_message = None;
        cx.notify();

        let task = cx.spawn_in(window, async move |this, cx| {
            let result = client
                .list_pull_requests(&repo_info, "open", 30, 1)
                .await;

            match result {
                Ok(prs) => {
                    let pr_with_status: Vec<PrWithReviewStatus> = prs
                        .into_iter()
                        .map(|pull_request| PrWithReviewStatus {
                            pull_request,
                            review_status: ReviewStatusSummary::Pending,
                            reviews_fetched: false,
                        })
                        .collect();

                    this.update_in(cx, |panel, _window, cx| {
                        panel.pull_requests = pr_with_status;
                        panel.loading = false;
                        panel.error_message = None;
                        cx.notify();
                    })
                    .ok();
                }
                Err(error) => {
                    log::error!("Failed to fetch PRs: {:?}", error);
                    this.update_in(cx, |panel, _window, cx| {
                        panel.loading = false;
                        panel.error_message = Some(format!("Failed to fetch PRs: {}", error));
                        cx.notify();
                    })
                    .ok();
                }
            }
        });

        self.refresh_task = Some(task);
    }

    fn fetch_reviews_for_pr(
        &mut self,
        pr_number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_fetched = self
            .pull_requests
            .iter()
            .any(|pr| pr.pull_request.number == pr_number && pr.reviews_fetched);
        if already_fetched {
            return;
        }

        let client = self.github_client.clone();
        let Some(repo_info) = self.repo_info.clone() else {
            return;
        };

        cx.spawn_in(window, async move |this, cx| {
            let reviews = client
                .list_reviews(&repo_info, pr_number)
                .await
                .unwrap_or_default();

            this.update(cx, |panel, cx| {
                if let Some(entry) = panel
                    .pull_requests
                    .iter_mut()
                    .find(|pr| pr.pull_request.number == pr_number)
                {
                    entry.review_status = entry.pull_request.review_status(&reviews);
                    entry.reviews_fetched = true;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_auto_refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let interval_secs = PrPanelSettings::get_global(cx).auto_refresh_interval_secs;
        if interval_secs == 0 {
            return;
        }

        let task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(interval_secs))
                    .await;

                let should_continue = this
                    .update_in(cx, |panel, window, cx| {
                        panel.fetch_pull_requests(window, cx);
                    })
                    .is_ok();

                if !should_continue {
                    break;
                }
            }
        });

        self.auto_refresh_task = Some(task);
    }

    fn search_query(&self, cx: &App) -> String {
        self.filter_editor.read(cx).text(cx)
    }

    fn filtered_pull_requests(&self, cx: &App) -> Vec<&PrWithReviewStatus> {
        let search_query = self.search_query(cx);
        let mut result: Vec<&PrWithReviewStatus> = self
            .pull_requests
            .iter()
            .filter(|pr_status| {
                if !search_query.is_empty() {
                    let query = search_query.to_lowercase();
                    let title_match =
                        pr_status.pull_request.title.to_lowercase().contains(&query);
                    let number_match =
                        pr_status.pull_request.number.to_string().contains(&query);
                    let author_match = pr_status
                        .pull_request
                        .user
                        .login
                        .to_lowercase()
                        .contains(&query);
                    if !(title_match || number_match || author_match) {
                        return false;
                    }
                }

                match self.filter {
                    PrFilter::All => true,
                    PrFilter::AuthorMe => false,
                    PrFilter::ReviewRequested => false,
                }
            })
            .collect();

        match self.sort {
            PrSort::Newest => {
                result.sort_by(|a, b| {
                    b.pull_request
                        .created_at
                        .cmp(&a.pull_request.created_at)
                });
            }
            PrSort::Oldest => {
                result.sort_by(|a, b| {
                    a.pull_request
                        .created_at
                        .cmp(&b.pull_request.created_at)
                });
            }
            PrSort::RecentlyUpdated => {
                result.sort_by(|a, b| {
                    b.pull_request
                        .updated_at
                        .cmp(&a.pull_request.updated_at)
                });
            }
        }

        result
    }

    fn serialize(&self, cx: &Context<Self>) {
        let Some(serialization_key) = self
            .workspace
            .upgrade()
            .and_then(|workspace| {
                workspace.read_with(cx, |workspace, _| Self::serialization_key(workspace))
            })
        else {
            return;
        };

        let serialized = SerializedPrPanel {
            width: self.width,
        };

        if let Some(serialized_json) = serde_json::to_string(&serialized).log_err() {
            let kvp = KeyValueStore::global(cx);
            cx.background_spawn(
                async move {
                    kvp.write_kvp(serialization_key, serialized_json).await?;
                    anyhow::Ok(())
                }
                .log_err(),
            )
            .detach();
        }
    }

    fn open_pr_detail(
        &self,
        pr_number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pr_status) = self
            .pull_requests
            .iter()
            .find(|pr| pr.pull_request.number == pr_number)
        else {
            return;
        };

        let Some(repo_info) = self.repo_info.clone() else {
            return;
        };

        PrDetailView::open(
            pr_status.pull_request.clone(),
            repo_info,
            self.github_client.clone(),
            self.workspace.clone(),
            window,
            cx,
        );
    }

    fn render_pr_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let filtered = self.filtered_pull_requests(cx);

        if filtered.is_empty() && !self.loading {
            return v_flex()
                .px_2()
                .py_4()
                .child(
                    Label::new("No pull requests found")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .into_any_element();
        }

        let items: Vec<_> = filtered
            .iter()
            .enumerate()
            .map(|(index, pr_status)| self.render_pr_item(pr_status, index, cx))
            .collect();

        v_flex().children(items).into_any_element()
    }

    fn render_pr_item(
        &self,
        pr_status: &PrWithReviewStatus,
        index: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let pr = &pr_status.pull_request;
        let is_selected = self.selected_index == Some(index);

        let review_icon = match pr_status.review_status {
            ReviewStatusSummary::Approved => Some((IconName::Check, Color::Success)),
            ReviewStatusSummary::ChangesRequested => Some((IconName::XCircle, Color::Error)),
            ReviewStatusSummary::Pending => Some((IconName::Dash, Color::Muted)),
        };

        let age = format_relative_time(pr.created_at);
        let pr_number = pr.number;
        let title: SharedString = pr.title.clone().into();
        let author: SharedString = pr.user.login.clone().into();
        let avatar_url: SharedString = pr.user.avatar_url.clone().into();

        let label_elements: Vec<_> = pr
            .labels
            .iter()
            .take(3)
            .map(|label| {
                Label::new(label.name.clone())
                    .size(LabelSize::XSmall)
                    .color(Color::Muted)
                    .into_any_element()
            })
            .collect();

        ListItem::new(SharedString::from(format!("pr-{}", pr_number)))
            .spacing(ListItemSpacing::Sparse)
            .toggle_state(is_selected)
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.selected_index = Some(index);
                this.fetch_reviews_for_pr(pr_number, window, cx);
                this.open_pr_detail(pr_number, window, cx);
                cx.notify();
            }))
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Label::new(format!("#{}", pr_number))
                                    .size(LabelSize::Small)
                                    .color(Color::Muted),
                            )
                            .child(
                                Label::new(title)
                                    .size(LabelSize::Small)
                                    .color(Color::Default),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(Avatar::new(avatar_url).size(px(14.)))
                            .child(
                                Label::new(author)
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .when_some(review_icon, |flex, (icon, color)| {
                                flex.child(
                                    Icon::new(icon).size(IconSize::XSmall).color(color),
                                )
                            })
                            .child(
                                Label::new(age)
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .children(label_elements),
                    ),
            )
    }

    fn render_header(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pr_count = self.pull_requests.len();

        let sort_label = match self.sort {
            PrSort::Newest => "Newest",
            PrSort::Oldest => "Oldest",
            PrSort::RecentlyUpdated => "Updated",
        };

        v_flex()
            .gap_0p5()
            .child(
                self.panel_header_container(window, cx)
                    .px_2()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Icon::new(IconName::PullRequest)
                                    .size(IconSize::Small)
                                    .color(Color::Muted),
                            )
                            .child(
                                Label::new(format!("PRs ({})", pr_count))
                                    .size(LabelSize::Small)
                                    .color(Color::Default),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_0p5()
                            .child(
                                ui::IconButton::new("cycle-sort", IconName::ArrowDown)
                                    .icon_size(IconSize::Small)
                                    .tooltip(Tooltip::text(format!(
                                        "Sort: {} (click to change)",
                                        sort_label
                                    )))
                                    .on_click(cx.listener(|this, _event, _window, cx| {
                                        this.sort = match this.sort {
                                            PrSort::RecentlyUpdated => PrSort::Newest,
                                            PrSort::Newest => PrSort::Oldest,
                                            PrSort::Oldest => PrSort::RecentlyUpdated,
                                        };
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::IconButton::new("refresh", IconName::ArrowCircle)
                                    .icon_size(IconSize::Small)
                                    .tooltip(Tooltip::text("Refresh"))
                                    .on_click(cx.listener(|this, _event, window, cx| {
                                        this.fetch_pull_requests(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(self.render_search_bar(cx))
    }

    fn render_search_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_query = !self.search_query(cx).is_empty();

        h_flex()
            .px_2()
            .pb_1()
            .gap_1()
            .child(
                h_flex()
                    .flex_1()
                    .px_1p5()
                    .py_0p5()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().colors().border)
                    .bg(cx.theme().colors().editor_background)
                    .gap_1()
                    .child(
                        Icon::new(IconName::MagnifyingGlass)
                            .size(IconSize::Small)
                            .color(Color::Muted),
                    )
                    .child(self.filter_editor.clone()),
            )
            .when(has_query, |el| {
                el.child(
                    ui::IconButton::new("clear-search", IconName::Close)
                        .icon_size(IconSize::XSmall)
                        .tooltip(Tooltip::text("Clear search"))
                        .on_click(cx.listener(|this, _event, window, cx| {
                            this.filter_editor.update(cx, |editor, cx| {
                                editor.clear(window, cx);
                            });
                            cx.notify();
                        })),
                )
            })
    }

    fn render_loading(&self) -> impl IntoElement {
        v_flex()
            .px_2()
            .py_4()
            .items_center()
            .child(
                Label::new("Loading pull requests…")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
    }

    fn render_error(&self, message: &str) -> impl IntoElement {
        v_flex().px_2().py_4().child(
            Label::new(message.to_string())
                .size(LabelSize::Small)
                .color(Color::Error),
        )
    }
}

fn detect_repo_info_sync(project: &Entity<Project>, cx: &App) -> Option<RepoInfo> {
    let project = project.read(cx);
    let git_store = project.git_store().read(cx);

    for repository in git_store.repositories().values() {
        let repository = repository.read(cx);
        if let Some(remote_url) = repository.default_remote_url() {
            if let Some(info) = RepoInfo::from_remote_url(&remote_url) {
                return Some(info);
            }
        }
    }
    None
}

fn format_relative_time(time: chrono::DateTime<Utc>) -> String {
    let now = Utc::now();
    let duration = now.signed_duration_since(time);

    if duration.num_days() > 30 {
        let months = duration.num_days() / 30;
        format!("{}mo ago", months)
    } else if duration.num_days() > 0 {
        format!("{}d ago", duration.num_days())
    } else if duration.num_hours() > 0 {
        format!("{}h ago", duration.num_hours())
    } else if duration.num_minutes() > 0 {
        format!("{}m ago", duration.num_minutes())
    } else {
        "just now".into()
    }
}

impl workspace::Panel for PrPanel {
    fn persistent_name() -> &'static str {
        "PR Panel"
    }

    fn panel_key() -> &'static str {
        PR_PANEL_KEY
    }

    fn position(&self, _: &Window, cx: &App) -> DockPosition {
        match PrPanelSettings::get_global(cx).dock {
            DockSide::Left => DockPosition::Left,
            DockSide::Right => DockPosition::Right,
        }
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Left | DockPosition::Right)
    }

    fn set_position(&mut self, position: DockPosition, _: &mut Window, cx: &mut Context<Self>) {
        settings::update_settings_file(self.fs.clone(), cx, move |settings, _| {
            let dock = match position {
                DockPosition::Left | DockPosition::Bottom => DockSide::Left,
                DockPosition::Right => DockSide::Right,
            };
            settings.pr_panel.get_or_insert_default().dock = Some(dock);
        });
    }

    fn size(&self, _: &Window, cx: &App) -> Pixels {
        self.width
            .unwrap_or_else(|| PrPanelSettings::get_global(cx).default_width)
    }

    fn set_size(&mut self, size: Option<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.width = size;
        cx.notify();
        cx.defer_in(window, |this, _, cx| {
            this.serialize(cx);
        });
    }

    fn icon(&self, _: &Window, cx: &App) -> Option<IconName> {
        PrPanelSettings::get_global(cx)
            .button
            .then_some(IconName::PullRequest)
    }

    fn icon_tooltip(&self, _: &Window, _: &App) -> Option<&'static str> {
        Some("PR Panel")
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleFocus)
    }

    fn starts_open(&self, _: &Window, _: &App) -> bool {
        false
    }

    fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        if active && self.pull_requests.is_empty() && !self.loading {
            self.fetch_pull_requests(window, cx);
            self.start_auto_refresh(window, cx);
        }
    }

    fn activation_priority(&self) -> u32 {
        1
    }
}

impl Focusable for PrPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PanelHeader for PrPanel {}

impl EventEmitter<PanelEvent> for PrPanel {}

impl Render for PrPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.render_header(window, cx).into_any_element();

        let body = if self.loading && self.pull_requests.is_empty() {
            self.render_loading().into_any_element()
        } else if let Some(error) = &self.error_message.clone() {
            self.render_error(&error).into_any_element()
        } else {
            self.render_pr_list(cx).into_any_element()
        };

        div()
            .id("pr-panel")
            .key_context("PrPanel")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                if keystroke.key == "up" {
                    let count = this.filtered_pull_requests(cx).len();
                    if count > 0 {
                        let current = this.selected_index.unwrap_or(0);
                        this.selected_index =
                            Some(if current > 0 { current - 1 } else { count - 1 });
                        cx.notify();
                    }
                } else if keystroke.key == "down" {
                    let count = this.filtered_pull_requests(cx).len();
                    if count > 0 {
                        let current = this.selected_index.unwrap_or(0);
                        this.selected_index = Some((current + 1) % count);
                        cx.notify();
                    }
                } else if keystroke.key == "enter" {
                    if let Some(index) = this.selected_index {
                        let filtered = this.filtered_pull_requests(cx);
                        if let Some(pr_status) = filtered.get(index) {
                            let pr_number = pr_status.pull_request.number;
                            this.fetch_reviews_for_pr(pr_number, window, cx);
                            this.open_pr_detail(pr_number, window, cx);
                        }
                    }
                } else if keystroke.key == "escape" && !this.search_query(cx).is_empty() {
                    this.filter_editor.update(cx, |editor, cx| {
                        editor.clear(window, cx);
                    });
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .child(header)
            .child(body)
    }
}
