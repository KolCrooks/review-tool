use commit_modal::CommitModal;
use editor::{Editor, actions::DiffClipboardWithSelectionData};

use project::ProjectPath;
use ui::{
    Icon, IconName, IntoElement, ParentElement, Styled,
    v_flex,
};

mod blame_ui;
pub mod clone;

use git::{
    status::{FileStatus, StatusCode, UnmergedStatus, UnmergedStatusCode},
};
use gpui::{
    App, Entity, Window,
};
use project::git_store::Repository;
use project_diff::ProjectDiff;
use ui::prelude::*;
use workspace::Workspace;

use crate::text_diff_view::TextDiffView;

mod askpass_modal;
pub mod branch_picker;
mod commit_modal;
pub mod commit_tooltip;
pub mod commit_view;
mod conflict_view;
pub mod file_diff_view;
pub mod file_history_view;
pub mod git_panel;
mod git_panel_settings;
pub mod git_picker;
pub mod inline_comments;
pub mod multi_diff_view;
pub mod picker_prompt;
pub mod project_diff;
pub(crate) mod remote_output;
pub mod repository_selector;
pub mod review_status_panel;
pub mod stash_picker;
pub mod text_diff_view;
pub mod worktree_picker;

pub fn init(cx: &mut App) {
    editor::set_blame_renderer(blame_ui::GitBlameRenderer, cx);
    commit_view::init(cx);

    cx.observe_new(|editor: &mut Editor, window, cx| {
        conflict_view::register_editor(editor, editor.buffer().clone(), cx);

        // During an active review, inject inline comments into individual
        // file editors once their diff is loaded.
        if review_session::ActiveReview::is_active(cx) {
            editor.set_show_diff_review_button(true, cx);
        }

        let Some(window) = window else { return };
        let buffer = editor.buffer().clone();
        cx.subscribe_in(&buffer, window, |editor, _buffer, event, window, cx| {
            if let multi_buffer::Event::BufferDiffChanged = event {
                if review_session::ActiveReview::is_active(cx) {
                    inject_comments_into_editor(editor, window, cx);
                }
            }
        })
        .detach();
    })
    .detach();

    cx.observe_new(|workspace: &mut Workspace, _, cx| {
        ProjectDiff::register(workspace, cx);
        CommitModal::register(workspace);
        review_status_panel::register(workspace);
        repository_selector::register(workspace);
        git_picker::register(workspace);
        conflict_view::register_conflict_notification(workspace, cx);

        workspace.register_action(
            |workspace, action: &DiffClipboardWithSelectionData, window, cx| {
                if let Some(task) = TextDiffView::open(action, workspace, window, cx) {
                    task.detach();
                };
            },
        );
        workspace.register_action(|workspace, _: &git::FileHistory, window, cx| {
            let Some(active_item) = workspace.active_item(cx) else {
                return;
            };
            let Some(editor) = active_item.downcast::<Editor>() else {
                return;
            };
            let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                return;
            };
            let Some(file) = buffer.read(cx).file() else {
                return;
            };
            let worktree_id = file.worktree_id(cx);
            let project_path = ProjectPath {
                worktree_id,
                path: file.path().clone(),
            };
            let project = workspace.project();
            let git_store = project.read(cx).git_store();
            let Some((repo, repo_path)) = git_store
                .read(cx)
                .repository_and_path_for_project_path(&project_path, cx)
            else {
                return;
            };
            file_history_view::FileHistoryView::open(
                repo_path,
                git_store.downgrade(),
                repo.downgrade(),
                workspace.weak_handle(),
                window,
                cx,
            );
        });
    })
    .detach();
}

/// Resolves the repository for git operations, respecting the workspace's
/// active worktree override from the project dropdown.
pub fn resolve_active_repository(workspace: &Workspace, cx: &App) -> Option<Entity<Repository>> {
    let project = workspace.project().read(cx);
    workspace
        .active_worktree_override()
        .and_then(|override_id| {
            project
                .worktree_for_id(override_id, cx)
                .and_then(|worktree| {
                    let worktree_abs_path = worktree.read(cx).abs_path();
                    let git_store = project.git_store().read(cx);
                    git_store
                        .repositories()
                        .values()
                        .filter(|repo| {
                            let repo_path = &repo.read(cx).work_directory_abs_path;
                            *repo_path == worktree_abs_path
                                || worktree_abs_path.starts_with(repo_path.as_ref())
                        })
                        .max_by_key(|repo| repo.read(cx).work_directory_abs_path.as_os_str().len())
                        .cloned()
                })
        })
        .or_else(|| project.active_repository(cx))
}

/// Inject inline PR review comments into a single-file editor.
/// Called when a diff change is detected on an editor during an active review.
fn inject_comments_into_editor(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut gpui::Context<Editor>,
) {
    let resolved_blocks = {
        let multibuffer = editor.buffer().read(cx);
        inline_comments::InlineCommentBlocks::collect(&multibuffer, cx)
    };

    if resolved_blocks.is_empty() {
        return;
    }

    let language_registry = editor.project().map(|p| p.read(cx).languages().clone());

    let mut inline_blocks = inline_comments::InlineCommentBlocks::new();
    inline_blocks.insert(editor, resolved_blocks, language_registry, window, cx);
}

pub fn render_remote_button(
    _id: impl Into<SharedString>,
    _branch: &git::repository::Branch,
    _keybinding_target: Option<gpui::FocusHandle>,
    _show_fetch_button: bool,
) -> Option<gpui::Empty> {
    None
}

pub fn git_status_icon(status: FileStatus) -> impl IntoElement {
    GitStatusIcon::new(status)
}

/// A visual representation of a file's Git status.
#[derive(IntoElement, RegisterComponent)]
pub struct GitStatusIcon {
    status: FileStatus,
}

impl GitStatusIcon {
    pub fn new(status: FileStatus) -> Self {
        Self { status }
    }
}

impl RenderOnce for GitStatusIcon {
    fn render(self, _window: &mut ui::Window, cx: &mut App) -> impl IntoElement {
        let status = self.status;

        let (icon_name, color) = if status.is_conflicted() {
            (
                IconName::Warning,
                cx.theme().colors().version_control_conflict,
            )
        } else if status.is_deleted() {
            (
                IconName::SquareMinus,
                cx.theme().colors().version_control_deleted,
            )
        } else if status.is_modified() {
            (
                IconName::SquareDot,
                cx.theme().colors().version_control_modified,
            )
        } else {
            (
                IconName::SquarePlus,
                cx.theme().colors().version_control_added,
            )
        };

        Icon::new(icon_name).color(Color::Custom(color))
    }
}

// View this component preview using `workspace: open component-preview`
impl Component for GitStatusIcon {
    fn scope() -> ComponentScope {
        ComponentScope::VersionControl
    }

    fn preview(_window: &mut Window, _cx: &mut App) -> Option<AnyElement> {
        fn tracked_file_status(code: StatusCode) -> FileStatus {
            FileStatus::Tracked(git::status::TrackedStatus {
                index_status: code,
                worktree_status: code,
            })
        }

        let modified = tracked_file_status(StatusCode::Modified);
        let added = tracked_file_status(StatusCode::Added);
        let deleted = tracked_file_status(StatusCode::Deleted);
        let conflict = UnmergedStatus {
            first_head: UnmergedStatusCode::Updated,
            second_head: UnmergedStatusCode::Updated,
        }
        .into();

        Some(
            v_flex()
                .gap_6()
                .children(vec![example_group(vec![
                    single_example("Modified", GitStatusIcon::new(modified).into_any_element()),
                    single_example("Added", GitStatusIcon::new(added).into_any_element()),
                    single_example("Deleted", GitStatusIcon::new(deleted).into_any_element()),
                    single_example(
                        "Conflicted",
                        GitStatusIcon::new(conflict).into_any_element(),
                    ),
                ])])
                .into_any_element(),
        )
    }
}
