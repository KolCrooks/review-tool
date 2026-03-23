use anyhow::Context as _;
use chrono::Utc;
use github_api::{
    CheckRun, CheckRunConclusion, CheckRunStatus, CheckRunsResponse, GitHubApiClient, IssueComment,
    PullRequest, PullRequestState, RepoInfo, Review, ReviewComment, ReviewState,
    ReviewStatusSummary,
};
use gpui::{
    actions, Action as _, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, IntoElement, ParentElement, Render, SharedString, Styled, Task,
    TextStyleRefinement, WeakEntity, Window,
};
use language::LanguageRegistry;
use markdown::{Markdown, MarkdownElement, MarkdownFont, MarkdownStyle};
use project::Project;
use review_session::ActiveReview;
use std::path::Path;
use std::sync::Arc;
use ui::{prelude::*, Avatar, Button, ButtonStyle, Color, Icon, IconName, IconSize,
    Label, LabelCommon, LabelSize, Tooltip};
use util::ResultExt;
use workspace::item::ItemEvent;
use workspace::{Item, Workspace};

actions!(pr_detail, [OpenPrDetail, EndReview]);

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(|workspace, _: &EndReview, window, cx| {
            let project = workspace.project().clone();
            end_review(&project, window, cx);
        });
    })
    .detach();
}

fn end_review(project: &Entity<Project>, window: &mut Window, cx: &mut App) {
    let Some(review) = cx.try_global::<ActiveReview>() else {
        return;
    };
    let previous_branch = review.previous_branch.clone();
    let working_dir = review.working_dir.clone();

    cx.remove_global::<ActiveReview>();

    // Clear the review diff base so buffers revert to normal HEAD diffs
    project.update(cx, |project, cx| {
        project.git_store().update(cx, |git_store, cx| {
            git_store.set_review_diff_base_ref(None);
            cx.notify();
        });
    });

    if let Some(branch) = previous_branch {
        window
            .spawn(cx, {
                async move |_cx| {
                    let output = util::command::Command::new("git")
                        .arg("checkout")
                        .arg(&branch)
                        .current_dir(&*working_dir)
                        .output()
                        .await;

                    if let Err(error) = output {
                        log::error!("Failed to switch back to {}: {}", branch, error);
                    }

                    anyhow::Ok(())
                }
            })
            .detach();
    }
}

pub struct PrDetailView {
    pull_request: PullRequest,
    repo_info: RepoInfo,
    github_client: Arc<GitHubApiClient>,
    language_registry: Arc<LanguageRegistry>,
    workspace: WeakEntity<Workspace>,
    project: Entity<Project>,
    focus_handle: FocusHandle,

    reviews: Vec<Review>,
    review_comments: Vec<ReviewComment>,
    issue_comments: Vec<IssueComment>,
    check_runs: Option<CheckRunsResponse>,
    review_status: ReviewStatusSummary,

    body_markdown: Entity<Markdown>,
    comment_markdowns: Vec<CommentMarkdown>,

    loading_details: bool,
    error_message: Option<String>,
    checkout_state: CheckoutState,

    _fetch_task: Option<Task<()>>,
    _checkout_task: Option<Task<()>>,
}

#[derive(Debug, Clone, PartialEq)]
enum CheckoutState {
    Idle,
    Fetching,
    CheckingOut,
    ReviewActive,
    Error(String),
}

struct CommentMarkdown {
    #[allow(dead_code)]
    comment_id: u64,
    author: String,
    avatar_url: String,
    created_at: chrono::DateTime<Utc>,
    markdown: Entity<Markdown>,
}

impl PrDetailView {
    pub fn open(
        pull_request: PullRequest,
        repo_info: RepoInfo,
        github_client: Arc<GitHubApiClient>,
        workspace_handle: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let pr_number = pull_request.number;

        window
            .spawn(cx, async move |cx| {
                workspace_handle
                    .update_in(cx, |workspace, window, cx| {
                        let project = workspace.project().clone();
                        let language_registry = project.read(cx).languages().clone();
                        let view = cx.new(|cx| {
                            PrDetailView::new(
                                pull_request,
                                repo_info,
                                github_client,
                                language_registry,
                                project,
                                workspace_handle.clone(),
                                window,
                                cx,
                            )
                        });

                        let pane = workspace.active_pane().clone();
                        pane.update(cx, |pane, cx| {
                            let existing = pane.items().position(|item| {
                                item.downcast::<PrDetailView>().is_some_and(|detail| {
                                    detail.read(cx).pull_request.number == pr_number
                                })
                            });
                            if let Some(index) = existing {
                                pane.activate_item(index, true, true, window, cx);
                            } else {
                                pane.add_item(
                                    Box::new(view),
                                    true,
                                    true,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        });
                    })
                    .log_err();
            })
            .detach();
    }

    fn new(
        pull_request: PullRequest,
        repo_info: RepoInfo,
        github_client: Arc<GitHubApiClient>,
        language_registry: Arc<LanguageRegistry>,
        project: Entity<Project>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let body_text = replace_emoji_shortcodes(
            &pull_request.body.clone().unwrap_or_default(),
        );
        let body_markdown = cx.new(|cx| {
            Markdown::new(body_text.into(), Some(language_registry.clone()), None, cx)
        });

        let focus_handle = cx.focus_handle();

        let mut view = Self {
            pull_request,
            repo_info,
            github_client,
            language_registry,
            workspace,
            project,
            focus_handle,
            reviews: Vec::new(),
            review_comments: Vec::new(),
            issue_comments: Vec::new(),
            check_runs: None,
            review_status: ReviewStatusSummary::Pending,
            body_markdown,
            comment_markdowns: Vec::new(),
            loading_details: true,
            error_message: None,
            checkout_state: CheckoutState::Idle,
            _fetch_task: None,
            _checkout_task: None,
        };

        view.fetch_details(window, cx);
        view
    }

    fn fetch_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let client = self.github_client.clone();
        let repo_info = self.repo_info.clone();
        let pr_number = self.pull_request.number;
        let head_sha = self.pull_request.head.sha.clone();

        self.loading_details = true;
        cx.notify();

        let task = cx.spawn_in(window, async move |this, cx| {
            let full_pr_future = client.get_pull_request(&repo_info, pr_number);
            let reviews_future = client.list_reviews(&repo_info, pr_number);
            let issue_comments_future = client.list_issue_comments(&repo_info, pr_number);
            let review_comments_future = client.list_review_comments(&repo_info, pr_number);
            let check_runs_future = client.get_check_runs(&repo_info, &head_sha);

            let (full_pr, reviews, issue_comments, review_comments, check_runs) = futures::join!(
                full_pr_future,
                reviews_future,
                issue_comments_future,
                review_comments_future,
                check_runs_future,
            );

            let reviews = reviews.unwrap_or_default();
            let issue_comments = issue_comments.unwrap_or_default();
            let review_comments = review_comments.unwrap_or_default();
            let check_runs = check_runs.ok();

            this.update_in(cx, |view, _window, cx| {
                if let Ok(full_pr) = full_pr {
                    view.pull_request = full_pr;
                }
                view.review_status = view.pull_request.review_status(&reviews);
                view.reviews = reviews;

                view.comment_markdowns = issue_comments
                    .iter()
                    .map(|comment| CommentMarkdown {
                        comment_id: comment.id,
                        author: comment.user.login.clone(),
                        avatar_url: comment.user.avatar_url.clone(),
                        created_at: comment.created_at,
                        markdown: cx.new(|cx| {
                            let body = replace_emoji_shortcodes(&comment.body);
                            Markdown::new(
                                body.into(),
                                Some(view.language_registry.clone()),
                                None,
                                cx,
                            )
                        }),
                    })
                    .collect();

                view.issue_comments = issue_comments;
                view.review_comments = review_comments;
                view.check_runs = check_runs;
                view.loading_details = false;
                view.error_message = None;
                cx.notify();
            })
            .ok();
        });

        self._fetch_task = Some(task);
    }

    fn render_header(&self, _cx: &Context<Self>) -> impl IntoElement {
        let pr = &self.pull_request;
        let state_color = match pr.state {
            PullRequestState::Open => Color::Success,
            PullRequestState::Closed => {
                if pr.merged_at.is_some() {
                    Color::Accent
                } else {
                    Color::Error
                }
            }
        };
        let state_label = if pr.merged_at.is_some() {
            "Merged"
        } else {
            match pr.state {
                PullRequestState::Open => "Open",
                PullRequestState::Closed => "Closed",
            }
        };

        let review_label = match self.review_status {
            ReviewStatusSummary::Approved => Some(("Approved", Color::Success, IconName::Check)),
            ReviewStatusSummary::ChangesRequested => {
                Some(("Changes Requested", Color::Error, IconName::XCircle))
            }
            ReviewStatusSummary::Pending => None,
        };

        v_flex()
            .p_4()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Label::new(format!("#{}", pr.number))
                            .size(LabelSize::Large)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(state_label)
                            .size(LabelSize::Small)
                            .color(state_color),
                    )
                    .when(pr.draft, |el| {
                        el.child(
                            Label::new("Draft")
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        )
                    })
                    .when_some(review_label, |el, (text, color, icon)| {
                        el.child(
                            h_flex()
                                .gap_0p5()
                                .child(Icon::new(icon).size(IconSize::Small).color(color))
                                .child(Label::new(text).size(LabelSize::Small).color(color)),
                        )
                    }),
            )
            .child(
                Label::new(pr.title.clone())
                    .size(LabelSize::Large)
                    .color(Color::Default),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(Avatar::new(pr.user.avatar_url.clone()).size(px(20.)))
                    .child(
                        Label::new(pr.user.login.clone())
                            .size(LabelSize::Small)
                            .color(Color::Default),
                    )
                    .child(
                        Label::new(format!("opened {}", format_relative_time(pr.created_at)))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(format!(
                            "{} → {}",
                            pr.head.ref_name, pr.base.ref_name
                        ))
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                    ),
            )
    }

    fn render_diff_stats(&self) -> impl IntoElement {
        let pr = &self.pull_request;
        let additions = pr.additions.unwrap_or(0);
        let deletions = pr.deletions.unwrap_or(0);
        let changed_files = pr.changed_files.unwrap_or(0);

        h_flex()
            .px_4()
            .py_2()
            .gap_2()
            .child(
                Label::new(format!("{} files changed", changed_files))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                Label::new(format!("+{}", additions))
                    .size(LabelSize::Small)
                    .color(Color::Success),
            )
            .child(
                Label::new(format!("-{}", deletions))
                    .size(LabelSize::Small)
                    .color(Color::Error),
            )
    }

    fn render_labels(&self) -> impl IntoElement {
        let labels = &self.pull_request.labels;
        if labels.is_empty() {
            return h_flex().into_any_element();
        }

        h_flex()
            .px_4()
            .py_1()
            .gap_1()
            .children(labels.iter().map(|label| {
                Label::new(label.name.clone())
                    .size(LabelSize::Small)
                    .color(Color::Muted)
                    .into_any_element()
            }))
            .into_any_element()
    }

    fn render_reviewers(&self) -> impl IntoElement {
        let reviewers = &self.pull_request.requested_reviewers;
        if reviewers.is_empty() && self.reviews.is_empty() {
            return v_flex().into_any_element();
        }

        let mut reviewer_elements: Vec<AnyElement> = Vec::new();
        let mut seen_user_ids: collections::HashSet<u64> = collections::HashSet::default();

        // Show the latest review per user, deduplicated
        let mut latest_by_user: collections::HashMap<u64, &Review> =
            collections::HashMap::default();
        for review in &self.reviews {
            let entry = latest_by_user.entry(review.user.id);
            entry
                .and_modify(|existing| {
                    if review.submitted_at > existing.submitted_at {
                        *existing = review;
                    }
                })
                .or_insert(review);
        }

        for review in latest_by_user.values() {
            seen_user_ids.insert(review.user.id);
            let (icon, color) = match review.state {
                ReviewState::Approved => (IconName::Check, Color::Success),
                ReviewState::ChangesRequested => (IconName::XCircle, Color::Error),
                ReviewState::Commented => (IconName::Chat, Color::Muted),
                ReviewState::Dismissed => (IconName::Dash, Color::Muted),
                ReviewState::Pending => (IconName::Dash, Color::Muted),
            };

            reviewer_elements.push(
                h_flex()
                    .gap_1()
                    .child(Avatar::new(review.user.avatar_url.clone()).size(px(16.)))
                    .child(
                        Label::new(review.user.login.clone())
                            .size(LabelSize::Small)
                            .color(Color::Default),
                    )
                    .child(Icon::new(icon).size(IconSize::XSmall).color(color))
                    .into_any_element(),
            );
        }

        for reviewer in reviewers {
            if seen_user_ids.contains(&reviewer.id) {
                continue;
            }
            reviewer_elements.push(
                h_flex()
                    .gap_1()
                    .child(Avatar::new(reviewer.avatar_url.clone()).size(px(16.)))
                    .child(
                        Label::new(reviewer.login.clone())
                            .size(LabelSize::Small)
                            .color(Color::Default),
                    )
                    .child(
                        Label::new("Pending")
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .into_any_element(),
            );
        }

        v_flex()
            .px_4()
            .py_2()
            .gap_1()
            .child(
                Label::new("Reviewers")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .children(reviewer_elements)
            .into_any_element()
    }

    fn render_checks(&self, cx: &App) -> impl IntoElement {
        let Some(check_runs_response) = &self.check_runs else {
            return v_flex().into_any_element();
        };

        if check_runs_response.check_runs.is_empty() {
            return v_flex().into_any_element();
        }

        let border_color = cx.theme().colors().border_variant;
        let surface_bg = cx.theme().colors().surface_background;

        let check_elements: Vec<AnyElement> = check_runs_response
            .check_runs
            .iter()
            .map(|check| self.render_check_run(check))
            .collect();

        let total = check_runs_response.check_runs.len();
        let passed = check_runs_response
            .check_runs
            .iter()
            .filter(|c| c.conclusion == Some(CheckRunConclusion::Success))
            .count();
        let failed = check_runs_response
            .check_runs
            .iter()
            .filter(|c| {
                matches!(
                    c.conclusion,
                    Some(CheckRunConclusion::Failure) | Some(CheckRunConclusion::TimedOut)
                )
            })
            .count();
        let pending = check_runs_response
            .check_runs
            .iter()
            .filter(|c| {
                matches!(
                    c.status,
                    CheckRunStatus::Queued
                        | CheckRunStatus::InProgress
                        | CheckRunStatus::Waiting
                        | CheckRunStatus::Requested
                        | CheckRunStatus::Pending
                )
            })
            .count();

        let summary = if failed > 0 {
            format!("{}/{} checks passed, {} failed", passed, total, failed)
        } else if pending > 0 {
            format!("{}/{} checks passed, {} pending", passed, total, pending)
        } else {
            format!("{}/{} checks passed", passed, total)
        };

        let summary_color = if failed > 0 {
            Color::Error
        } else if pending > 0 {
            Color::Warning
        } else {
            Color::Success
        };

        v_flex()
            .px_4()
            .py_2()
            .gap_1()
            .child(
                Label::new("Checks")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                v_flex()
                    .rounded_md()
                    .border_1()
                    .border_color(border_color)
                    .bg(surface_bg)
                    .px_3()
                    .py_2()
                    .gap_0p5()
                    .child(
                        Label::new(summary)
                            .size(LabelSize::Small)
                            .color(summary_color),
                    )
                    .children(check_elements),
            )
            .into_any_element()
    }

    fn render_check_run(&self, check: &CheckRun) -> AnyElement {
        let (icon, color) = match (&check.status, &check.conclusion) {
            (CheckRunStatus::Completed, Some(CheckRunConclusion::Success)) => {
                (IconName::Check, Color::Success)
            }
            (CheckRunStatus::Completed, Some(CheckRunConclusion::Failure))
            | (CheckRunStatus::Completed, Some(CheckRunConclusion::TimedOut)) => {
                (IconName::XCircle, Color::Error)
            }
            (CheckRunStatus::Completed, Some(CheckRunConclusion::Skipped))
            | (CheckRunStatus::Completed, Some(CheckRunConclusion::Neutral)) => {
                (IconName::Dash, Color::Muted)
            }
            _ => (IconName::ArrowCircle, Color::Warning),
        };

        h_flex()
            .gap_1()
            .child(Icon::new(icon).size(IconSize::XSmall).color(color))
            .child(
                Label::new(check.name.clone())
                    .size(LabelSize::XSmall)
                    .color(Color::Default),
            )
            .into_any_element()
    }

    fn markdown_style(window: &Window, cx: &App) -> MarkdownStyle {
        let mut style = MarkdownStyle::themed(MarkdownFont::Editor, window, cx);

        style.heading = gpui::StyleRefinement {
            text: TextStyleRefinement {
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            },
            ..Default::default()
        };

        style
    }

    fn render_body(&self, window: &Window, cx: &App) -> impl IntoElement {
        let style = Self::markdown_style(window, cx);
        let border_color = cx.theme().colors().border_variant;
        let surface_bg = cx.theme().colors().surface_background;

        v_flex()
            .px_4()
            .py_2()
            .child(
                div()
                    .rounded_md()
                    .border_1()
                    .border_color(border_color)
                    .bg(surface_bg)
                    .px_3()
                    .py_2()
                    .text_ui(cx)
                    .child(MarkdownElement::new(self.body_markdown.clone(), style)),
            )
    }

    fn render_comments(&self, window: &Window, cx: &App) -> impl IntoElement {
        if self.comment_markdowns.is_empty() {
            return v_flex().into_any_element();
        }

        let border_color = cx.theme().colors().border_variant;
        let surface_bg = cx.theme().colors().surface_background;

        let comment_elements: Vec<AnyElement> = self
            .comment_markdowns
            .iter()
            .map(|comment_md| {
                let style = Self::markdown_style(window, cx);

                v_flex()
                    .rounded_md()
                    .border_1()
                    .border_color(border_color)
                    .bg(surface_bg)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .gap_1()
                            .px_3()
                            .py_1p5()
                            .border_b_1()
                            .border_color(border_color)
                            .child(Avatar::new(comment_md.avatar_url.clone()).size(px(16.)))
                            .child(
                                Label::new(comment_md.author.clone())
                                    .size(LabelSize::Small)
                                    .color(Color::Default),
                            )
                            .child(
                                Label::new(format_relative_time(comment_md.created_at))
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            ),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .text_ui(cx)
                            .child(MarkdownElement::new(comment_md.markdown.clone(), style)),
                    )
                    .into_any_element()
            })
            .collect();

        v_flex()
            .px_4()
            .py_2()
            .gap_2()
            .child(
                Label::new(format!("Comments ({})", self.comment_markdowns.len()))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .children(comment_elements)
            .into_any_element()
    }

    fn render_loading(&self) -> impl IntoElement {
        v_flex()
            .px_4()
            .py_4()
            .items_center()
            .child(
                Label::new("Loading details…")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
    }

    fn effective_checkout_state(&self, cx: &App) -> &CheckoutState {
        // If this view thinks it's ReviewActive but the global says a different PR
        // is being reviewed (or no review is active), reset to Idle visually.
        if matches!(self.checkout_state, CheckoutState::ReviewActive) {
            let dominated = match ActiveReview::get(cx) {
                Some(review) => review.pr_number != self.pull_request.number,
                None => true,
            };
            if dominated {
                return &CheckoutState::Idle;
            }
        }
        &self.checkout_state
    }

    fn render_review_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.effective_checkout_state(cx);
        let is_busy = matches!(
            state,
            CheckoutState::Fetching | CheckoutState::CheckingOut
        );
        let is_active = matches!(state, CheckoutState::ReviewActive);

        let button_label = match state {
            CheckoutState::Idle => "Review this PR",
            CheckoutState::Fetching => "Fetching…",
            CheckoutState::CheckingOut => "Checking out…",
            CheckoutState::ReviewActive => "Reviewing",
            CheckoutState::Error(_) => "Retry Review",
        };

        let error_element = if let CheckoutState::Error(message) = state {
            Some(
                Label::new(message.clone())
                    .size(LabelSize::XSmall)
                    .color(Color::Error)
                    .into_any_element(),
            )
        } else {
            None
        };

        v_flex()
            .px_4()
            .py_2()
            .gap_1()
            .child(
                Button::new("review-pr", button_label)
                    .style(if is_active {
                        ButtonStyle::Tinted(ui::TintColor::Accent)
                    } else {
                        ButtonStyle::Filled
                    })
                    .full_width()
                    .start_icon(Icon::new(IconName::PullRequest).size(IconSize::Small))
                    .disabled(is_busy || is_active)
                    .tooltip(Tooltip::text(
                        "Fetch and check out this PR branch, then open the branch diff",
                    ))
                    .on_click(cx.listener(|this, _event, window, cx| {
                        this.start_checkout(window, cx);
                    })),
            )
            .children(error_element)
    }

    fn start_checkout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // End any existing review for a different PR first
        if let Some(existing) = ActiveReview::get(cx) {
            if existing.pr_number != self.pull_request.number {
                end_review(&self.project, window, cx);
            }
        }

        let pr_number = self.pull_request.number;
        let head_ref = self.pull_request.head.ref_name.clone();
        let base_ref = self.pull_request.base.ref_name.clone();

        let working_dir = self.working_directory(cx);
        let Some(working_dir) = working_dir else {
            self.checkout_state =
                CheckoutState::Error("Could not determine working directory".into());
            cx.notify();
            return;
        };

        self.checkout_state = CheckoutState::Fetching;
        cx.notify();

        let workspace = self.workspace.clone();

        let task = cx.spawn_in(window, async move |this, cx| {
            let current_branch = get_current_branch(&working_dir).await.ok();
            let expected_branch = format!("pr-{}", pr_number);
            let already_on_pr_branch = current_branch
                .as_deref()
                .is_some_and(|b| b == expected_branch);

            // If we're already on the PR branch (e.g. after app restart),
            // skip the fetch+checkout and go straight to setting up the review.
            if !already_on_pr_branch {
                if let Err(error) = check_worktree_clean(&working_dir).await {
                    this.update(cx, |view, cx| {
                        view.checkout_state = CheckoutState::Error(error.to_string());
                        cx.notify();
                    })
                    .ok();
                    return;
                }

                let fetch_result =
                    fetch_pr_branch(&working_dir, pr_number, &head_ref, &base_ref).await;

                if let Err(error) = fetch_result {
                    this.update(cx, |view, cx| {
                        view.checkout_state =
                            CheckoutState::Error(format!("Fetch failed: {}", error));
                        cx.notify();
                    })
                    .ok();
                    return;
                }

                this.update(cx, |view, cx| {
                    view.checkout_state = CheckoutState::CheckingOut;
                    cx.notify();
                })
                .ok();

                let checkout_result = checkout_branch(&working_dir, &expected_branch).await;

                if let Err(error) = checkout_result {
                    this.update(cx, |view, cx| {
                        view.checkout_state =
                            CheckoutState::Error(format!("Checkout failed: {}", error));
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            }

            let previous_branch = if already_on_pr_branch {
                None
            } else {
                current_branch
            };

            // Set up review session immediately so the UI updates right away.
            // Comments are fetched in the background and injected when ready.
            let comment_fetch_params = this
                .update(cx, |view, cx| {
                    view.checkout_state = CheckoutState::ReviewActive;

                    let review_base = format!(
                        "origin/{}",
                        view.pull_request.base.ref_name
                    );

                    cx.set_global(ActiveReview {
                        pr_number: view.pull_request.number,
                        pr_title: view.pull_request.title.clone(),
                        repo_name: format!("{}/{}", view.repo_info.owner, view.repo_info.repo),
                        head_sha: view.pull_request.head.sha.clone(),
                        base_ref: view.pull_request.base.ref_name.clone(),
                        previous_branch: previous_branch.clone(),
                        working_dir: working_dir.clone(),
                        review_comments: Vec::new(),
                        repo_info: view.repo_info.clone(),
                        github_client: view.github_client.clone(),
                    });

                    // Set the diff base so individual file buffers show the PR
                    // diff (against merge-base) instead of the HEAD diff.
                    let workspace_handle = view.workspace.upgrade();
                    if let Some(workspace) = workspace_handle {
                        let project = workspace.read(cx).project().clone();
                        project.update(cx, |project, cx| {
                            project.git_store().update(cx, |git_store, cx| {
                                git_store.set_review_diff_base_ref(Some(review_base));
                                cx.notify();
                            });
                        });
                    }

                    cx.notify();

                    (
                        view.github_client.clone(),
                        view.repo_info.clone(),
                        view.pull_request.number,
                    )
                })
                .ok();

            // Start fetching review comments on a background thread while
            // we wait for the worktree scan to finish (runs concurrently).
            let comment_task = comment_fetch_params.map(|(client, repo, pr_num)| {
                let task = cx.background_spawn(async move {
                    client.list_review_comments(&repo, pr_num).await
                });
                (task, pr_num)
            });

            // Wait for the worktree to finish processing file changes from
            // the checkout before opening the diff view. Without this, the
            // diff view triggers buffer loads that compete with the hundreds
            // of buffer reloads/reparses already in flight, causing multi-
            // second UI hangs on large repos.
            let scan_complete = this
                .update(cx, |view, cx| {
                    let project = view.project.read(cx);
                    project
                        .visible_worktrees(cx)
                        .next()
                        .map(|wt| wt.read(cx).as_local().map(|local| local.scan_complete()))
                        .flatten()
                })
                .ok()
                .flatten();

            if let Some(scan_future) = scan_complete {
                scan_future.await;
            }

            if let Some(workspace) = workspace.upgrade() {
                workspace
                    .update_in(cx, |_workspace, window, cx| {
                        window.dispatch_action(
                            git_ui::project_diff::BranchDiff.boxed_clone(),
                            cx,
                        );
                    })
                    .ok();
            }

            // Wait for comment fetch to complete and inject into the review.
            if let Some((task, pr_num)) = comment_task {
                match task.await {
                    Ok(comments) => {
                        log::info!(
                            "Fetched {} review comments for PR #{}",
                            comments.len(),
                            pr_num
                        );
                        cx.update(|_window, cx| {
                            if ActiveReview::is_active(cx) {
                                cx.global_mut::<ActiveReview>().review_comments = comments;
                            }
                        })
                        .ok();
                    }
                    Err(error) => {
                        log::warn!("Failed to fetch review comments: {}", error);
                    }
                }
            }
        });

        self._checkout_task = Some(task);
    }

    fn working_directory(&self, cx: &App) -> Option<Arc<Path>> {
        let project = self.project.read(cx);
        let worktree = project.visible_worktrees(cx).next()?;
        Some(worktree.read(cx).abs_path())
    }
}

async fn get_current_branch(working_dir: &Path) -> anyhow::Result<String> {
    let output = util::command::Command::new("git")
        .arg("rev-parse")
        .arg("--abbrev-ref")
        .arg("HEAD")
        .current_dir(working_dir)
        .output()
        .await
        .context("Failed to get current branch")?;

    if !output.status.success() {
        anyhow::bail!("Could not determine current branch");
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

async fn check_worktree_clean(working_dir: &Path) -> anyhow::Result<()> {
    let output = util::command::Command::new("git")
        .arg("status")
        .arg("--porcelain")
        .current_dir(working_dir)
        .output()
        .await
        .context("Failed to check git status")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("git status failed: {}", stderr.trim());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.trim().is_empty() {
        anyhow::bail!(
            "Working tree has uncommitted changes. Commit or stash them before checking out a PR."
        );
    }

    Ok(())
}

async fn fetch_pr_branch(
    working_dir: &Path,
    pr_number: u64,
    head_ref: &str,
    base_ref: &str,
) -> anyhow::Result<()> {
    let local_branch = format!("pr-{}", pr_number);
    let pr_refspec = format!("+pull/{}/head:{}", pr_number, local_branch);

    log::info!(
        "Fetching base branch ({}) and PR #{} ({}) into branch {}",
        base_ref,
        pr_number,
        head_ref,
        local_branch
    );

    let output = util::command::Command::new("git")
        .arg("fetch")
        .arg("origin")
        .arg(&pr_refspec)
        .arg(base_ref)
        .current_dir(working_dir)
        .output()
        .await
        .context("Failed to spawn git fetch")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("git fetch failed: {}", stderr.trim());
    }

    Ok(())
}

async fn checkout_branch(working_dir: &Path, branch: &str) -> anyhow::Result<()> {
    log::info!("Checking out branch {}", branch);

    let output = util::command::Command::new("git")
        .arg("checkout")
        .arg(branch)
        .current_dir(working_dir)
        .output()
        .await
        .context("Failed to spawn git checkout")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("git checkout failed: {}", stderr.trim());
    }

    Ok(())
}

impl Item for PrDetailView {
    type Event = ItemEvent;

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        format!("#{} {}", self.pull_request.number, self.pull_request.title).into()
    }

    fn tab_content(
        &self,
        params: workspace::item::TabContentParams,
        _window: &Window,
        _cx: &App,
    ) -> AnyElement {
        let color = if params.selected {
            Color::Default
        } else {
            Color::Muted
        };

        Label::new(format!(
            "#{} {}",
            self.pull_request.number, self.pull_request.title
        ))
        .size(LabelSize::Default)
        .color(color)
        .into_any_element()
    }

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<ui::Icon> {
        Some(Icon::new(IconName::PullRequest).color(Color::Muted))
    }

    fn tab_tooltip_text(&self, _cx: &App) -> Option<SharedString> {
        Some(
            format!(
                "PR #{}: {}",
                self.pull_request.number, self.pull_request.title
            )
            .into(),
        )
    }

    fn to_item_events(event: &Self::Event, f: &mut dyn FnMut(ItemEvent)) {
        f(*event)
    }

    fn show_toolbar(&self) -> bool {
        false
    }
}

impl EventEmitter<ItemEvent> for PrDetailView {}

impl Focusable for PrDetailView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PrDetailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border_color = cx.theme().colors().border_variant;

        let details_section = if self.loading_details {
            self.render_loading().into_any_element()
        } else {
            v_flex()
                .gap_3()
                .child(self.render_checks(cx))
                .child(self.render_comments(window, cx))
                .into_any_element()
        };

        div()
            .id("pr-detail-view")
            .key_context("PrDetailView")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .child(self.render_header(cx))
            .child(self.render_review_button(cx))
            .child(
                div()
                    .mx_4()
                    .h(px(1.))
                    .bg(border_color),
            )
            .child(self.render_diff_stats())
            .child(self.render_labels())
            .child(self.render_reviewers())
            .child(self.render_body(window, cx))
            .child(details_section)
    }
}

fn replace_emoji_shortcodes(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;

    while let Some(colon_pos) = rest.find(':') {
        result.push_str(&rest[..colon_pos]);
        let after_colon = &rest[colon_pos + 1..];

        if let Some(end_pos) = after_colon.find(':') {
            let shortcode = &after_colon[..end_pos];
            let is_valid_shortcode = !shortcode.is_empty()
                && !shortcode.contains(char::is_whitespace)
                && !shortcode.contains('<')
                && !shortcode.contains('>');

            if is_valid_shortcode {
                if let Some(emoji) = emojis::get_by_shortcode(shortcode) {
                    result.push_str(emoji.as_str());
                    rest = &after_colon[end_pos + 1..];
                    continue;
                }
            }
        }

        result.push(':');
        rest = after_colon;
    }

    result.push_str(rest);
    result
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
