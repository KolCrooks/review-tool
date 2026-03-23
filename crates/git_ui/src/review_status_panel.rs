use crate::project_diff::{BranchDiff, ProjectDiff};
use collections::{BTreeMap, HashSet};
use file_icons::FileIcons;
use gpui::{
    actions, Action, AnyElement, App, AsyncWindowContext, Context, Entity, EventEmitter,
    FocusHandle, Focusable, Render, SharedString, Subscription, UniformListScrollHandle,
    WeakEntity, uniform_list,
};
use multi_buffer::PathKey;
use review_session::ActiveReview;
use sem_diff::{EntityStatus, SemDiffResult};
use settings::Settings;
use std::ops::Range;
use theme::ActiveTheme;
use ui::{prelude::*, Checkbox, Disclosure, IconName};
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

use crate::git_panel_settings::GitPanelSettings;

actions!(
    review_status_panel,
    [
        /// Toggles focus on the review status panel.
        ToggleFocus,
    ]
);

const REVIEW_STATUS_PANEL_KEY: &str = "ReviewStatusPanel";
const TREE_INDENT: f32 = 16.0;

pub fn register(workspace: &mut Workspace) {
    workspace.register_action(|workspace, _: &ToggleFocus, window, cx| {
        workspace.toggle_panel_focus::<ReviewStatusPanel>(window, cx);
    });
}

// ── File entry (one per changed file) ────────────────────────────────

#[derive(Clone, Debug)]
struct ReviewFileEntry {
    path_key: PathKey,
    display_path: String,
    file_name: String,
    reviewed: bool,
    sem_expanded: bool,
}

// ── Tree building ────────────────────────────────────────────────────

#[derive(Default)]
struct TreeNode {
    name: SharedString,
    children: BTreeMap<SharedString, TreeNode>,
    file_indices: Vec<usize>,
}

#[derive(Clone, Debug)]
enum FlatEntry {
    Directory {
        path: String,
        label: SharedString,
        depth: usize,
        expanded: bool,
        total_files: usize,
        reviewed_files: usize,
    },
    File {
        file_index: usize,
        depth: usize,
    },
    Entity {
        label: String,
        status: EntityStatus,
        depth: usize,
    },
}

// ── Panel ────────────────────────────────────────────────────────────

pub struct ReviewStatusPanel {
    workspace: WeakEntity<Workspace>,
    focus_handle: FocusHandle,
    file_entries: Vec<ReviewFileEntry>,
    flat_list: Vec<FlatEntry>,
    reviewed_paths: HashSet<PathKey>,
    sem_expanded_paths: HashSet<PathKey>,
    collapsed_dirs: HashSet<String>,
    sem_diff_result: Option<SemDiffResult>,
    /// Dedicated ProjectDiff for this review session.
    project_diff: Option<WeakEntity<ProjectDiff>>,
    scroll_handle: UniformListScrollHandle,
    width: Option<Pixels>,
    _subscriptions: Vec<Subscription>,
}

impl ReviewStatusPanel {
    pub fn new(
        workspace: &mut Workspace,
        _window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let weak_workspace = workspace.weak_handle();

        cx.new(|cx| {
            let focus_handle = cx.focus_handle();
            let mut subscriptions = Vec::new();

            subscriptions.push(
                cx.observe_global::<ActiveReview>(|this: &mut Self, cx| {
                    this.try_bind_project_diff(cx);
                    this.refresh_from_diff(cx);
                    cx.notify();
                }),
            );

            Self {
                workspace: weak_workspace,
                focus_handle,
                file_entries: Vec::new(),
                flat_list: Vec::new(),
                reviewed_paths: HashSet::default(),
                sem_expanded_paths: HashSet::default(),
                collapsed_dirs: HashSet::default(),
                sem_diff_result: None,
                project_diff: None,
                scroll_handle: UniformListScrollHandle::new(),
                width: None,
                _subscriptions: subscriptions,
            }
        })
    }

    pub async fn load(
        workspace: WeakEntity<Workspace>,
        mut cx: AsyncWindowContext,
    ) -> anyhow::Result<Entity<Self>> {
        workspace.update_in(&mut cx, |workspace, window, cx| {
            Self::new(workspace, window, cx)
        })
    }

    // ── Binding to the ProjectDiff ───────────────────────────────────

    /// Find the merge-base ProjectDiff in the workspace and store a weak ref.
    /// Also subscribe so we refresh when its content changes.
    fn try_bind_project_diff(&mut self, cx: &mut Context<Self>) {
        // Already bound and alive?
        if self
            .project_diff
            .as_ref()
            .and_then(|w| w.upgrade())
            .is_some()
        {
            return;
        }

        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };

        let diff = workspace
            .read(cx)
            .items_of_type::<ProjectDiff>(cx)
            .find(|item| item.read(cx).diff_base(cx).is_merge_base());

        if let Some(diff) = diff {
            self.project_diff = Some(diff.downgrade());
            // Re-refresh when diff content changes (new buffers loaded, etc.)
            let sub = cx.observe(&diff, |this, _, cx| {
                this.refresh_from_diff(cx);
                cx.notify();
            });
            self._subscriptions.push(sub);
        }
    }

    /// Ensure the ProjectDiff exists. If not, dispatch BranchDiff to create it.
    fn ensure_project_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Already have a live one?
        if self
            .project_diff
            .as_ref()
            .and_then(|w| w.upgrade())
            .is_some()
        {
            return;
        }

        // Try to find one that was created by something else
        self.try_bind_project_diff(cx);
        if self
            .project_diff
            .as_ref()
            .and_then(|w| w.upgrade())
            .is_some()
        {
            return;
        }

        // None exists — dispatch action to create one
        window.dispatch_action(BranchDiff.boxed_clone(), cx);
    }

    // ── Data ─────────────────────────────────────────────────────────

    fn refresh_from_diff(&mut self, cx: &mut App) {
        let diff = self
            .project_diff
            .as_ref()
            .and_then(|w| w.upgrade());

        let Some(diff) = diff else {
            self.file_entries.clear();
            self.flat_list.clear();
            return;
        };

        let diff = diff.read(cx);
        self.sem_diff_result = diff.sem_diff_result().cloned();

        let multibuffer = diff.multibuffer().read(cx);
        let paths: Vec<PathKey> = multibuffer.paths().cloned().collect();

        self.file_entries = paths
            .into_iter()
            .map(|path_key| {
                let display_path = path_key.path.as_unix_str().to_string();
                let file_name = display_path
                    .rsplit_once('/')
                    .map(|(_, n)| n)
                    .unwrap_or(&display_path)
                    .to_string();
                let reviewed = self.reviewed_paths.contains(&path_key);
                let sem_expanded = self.sem_expanded_paths.contains(&path_key);

                ReviewFileEntry {
                    path_key,
                    display_path,
                    file_name,
                    reviewed,
                    sem_expanded,
                }
            })
            .collect();

        self.rebuild_flat_list();
    }

    fn rebuild_flat_list(&mut self) {
        let mut root = TreeNode::default();
        for (index, entry) in self.file_entries.iter().enumerate() {
            let parts: Vec<&str> = entry.display_path.split('/').collect();
            let mut current = &mut root;
            for (depth, part) in parts.iter().enumerate() {
                if depth == parts.len() - 1 {
                    current.file_indices.push(index);
                } else {
                    let key = SharedString::from(part.to_string());
                    current = current
                        .children
                        .entry(key.clone())
                        .or_insert_with(|| TreeNode {
                            name: key,
                            ..Default::default()
                        });
                }
            }
        }

        self.flat_list.clear();
        self.flatten_node(&root, 0, String::new());
    }

    fn flatten_node(&mut self, node: &TreeNode, depth: usize, path_prefix: String) {
        for child in node.children.values() {
            let (terminal, label) = compact_chain(child);
            let full_path = if path_prefix.is_empty() {
                label.to_string()
            } else {
                format!("{}/{}", path_prefix, label)
            };

            let (total, reviewed) = self.count_descendants(terminal);
            let expanded = !self.collapsed_dirs.contains(&full_path);

            self.flat_list.push(FlatEntry::Directory {
                path: full_path.clone(),
                label: label.clone(),
                depth,
                expanded,
                total_files: total,
                reviewed_files: reviewed,
            });

            if expanded {
                self.flatten_node(terminal, depth + 1, full_path);
            }
        }

        for &file_index in &node.file_indices {
            self.flat_list.push(FlatEntry::File { file_index, depth });
            if self.file_entries[file_index].sem_expanded {
                let entities =
                    self.sem_entities_for_path(&self.file_entries[file_index].display_path);
                for (label, status) in entities {
                    self.flat_list.push(FlatEntry::Entity {
                        label,
                        status,
                        depth: depth + 1,
                    });
                }
            }
        }
    }

    fn count_descendants(&self, node: &TreeNode) -> (usize, usize) {
        let mut total = node.file_indices.len();
        let mut reviewed = node
            .file_indices
            .iter()
            .filter(|&&i| self.file_entries[i].reviewed)
            .count();
        for child in node.children.values() {
            let (t, r) = self.count_descendants(child);
            total += t;
            reviewed += r;
        }
        (total, reviewed)
    }

    fn sem_entities_for_path(&self, path: &str) -> Vec<(String, EntityStatus)> {
        let Some(sem_result) = &self.sem_diff_result else {
            return Vec::new();
        };
        sem_result
            .entities_for_path(path)
            .into_iter()
            .map(|entity| (entity.display_label(), entity.status))
            .collect()
    }

    // ── Actions ──────────────────────────────────────────────────────

    fn toggle_dir(&mut self, dir_path: &str, cx: &mut Context<Self>) {
        if self.collapsed_dirs.contains(dir_path) {
            self.collapsed_dirs.remove(dir_path);
        } else {
            self.collapsed_dirs.insert(dir_path.to_string());
        }
        self.rebuild_flat_list();
        cx.notify();
    }

    fn toggle_dir_reviewed(
        &mut self,
        dir_path: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file_indices: Vec<usize> = self
            .file_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                let dir = e
                    .display_path
                    .rsplit_once('/')
                    .map(|(d, _)| d)
                    .unwrap_or("");
                dir == dir_path || dir.starts_with(&format!("{}/", dir_path))
            })
            .map(|(i, _)| i)
            .collect();

        if file_indices.is_empty() {
            return;
        }

        let all_reviewed = file_indices
            .iter()
            .all(|&i| self.file_entries[i].reviewed);
        let new_state = !all_reviewed;

        for &i in &file_indices {
            self.file_entries[i].reviewed = new_state;
            if new_state {
                self.reviewed_paths
                    .insert(self.file_entries[i].path_key.clone());
            } else {
                self.reviewed_paths
                    .remove(&self.file_entries[i].path_key);
            }
        }

        self.fold_files(&file_indices, new_state, cx);
        self.rebuild_flat_list();
        cx.notify();
    }

    fn toggle_file_reviewed(
        &mut self,
        file_index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.file_entries.get_mut(file_index) else {
            return;
        };
        entry.reviewed = !entry.reviewed;
        let is_reviewed = entry.reviewed;
        if is_reviewed {
            self.reviewed_paths.insert(entry.path_key.clone());
        } else {
            self.reviewed_paths.remove(&entry.path_key);
        }

        self.fold_files(&[file_index], is_reviewed, cx);
        self.rebuild_flat_list();
        cx.notify();
    }

    fn fold_files(&self, file_indices: &[usize], fold: bool, cx: &mut App) {
        let diff = self
            .project_diff
            .as_ref()
            .and_then(|w| w.upgrade());
        let Some(diff) = diff else {
            return;
        };

        let multibuffer = diff.read(cx).multibuffer().clone();
        let editor = diff.read(cx).editor().clone();

        for &i in file_indices {
            let path_key = &self.file_entries[i].path_key;
            let buffer = multibuffer.read(cx).buffer_for_path(path_key, cx);
            if let Some(buffer) = buffer {
                let buffer_id = buffer.read(cx).remote_id();
                editor.update(cx, |editor, cx| {
                    let rhs = editor.rhs_editor();
                    rhs.update(cx, |editor, cx| {
                        if fold {
                            editor.fold_buffer(buffer_id, cx);
                        } else {
                            editor.unfold_buffer(buffer_id, cx);
                        }
                    });
                });
            }
        }
    }

    fn toggle_sem_expanded(&mut self, file_index: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.file_entries.get_mut(file_index) else {
            return;
        };
        entry.sem_expanded = !entry.sem_expanded;
        if entry.sem_expanded {
            self.sem_expanded_paths.insert(entry.path_key.clone());
        } else {
            self.sem_expanded_paths.remove(&entry.path_key);
        }
        self.rebuild_flat_list();
        cx.notify();
    }

    fn navigate_to_file(&mut self, file_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.file_entries.get(file_index) else {
            return;
        };
        let path_key = entry.path_key.clone();

        // Ensure the diff exists; create if needed
        self.ensure_project_diff(window, cx);

        let diff = self
            .project_diff
            .as_ref()
            .and_then(|w| w.upgrade());

        let workspace = self.workspace.clone();

        // Defer to avoid mouse_up hitting the editor's drag state
        cx.defer_in(window, move |_this, window, cx| {
            let Some(workspace) = workspace.upgrade() else {
                return;
            };

            // Re-check for the diff (it may have been created by ensure above)
            let diff = diff.or_else(|| {
                workspace
                    .read(cx)
                    .items_of_type::<ProjectDiff>(cx)
                    .find(|item| item.read(cx).diff_base(cx).is_merge_base())
            });

            if let Some(diff) = diff {
                workspace.update(cx, |workspace, cx| {
                    workspace.activate_item(&diff, true, true, window, cx);
                });
                diff.update(cx, |pd, cx| {
                    pd.move_to_path_key(path_key, window, cx);
                });
            }
        });
    }

    fn review_progress(&self) -> (usize, usize) {
        let total = self.file_entries.len();
        let reviewed = self.file_entries.iter().filter(|e| e.reviewed).count();
        (reviewed, total)
    }

    // ── Rendering ────────────────────────────────────────────────────

    fn render_header(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (reviewed, total) = self.review_progress();
        let review_active = ActiveReview::is_active(cx);

        let pr_label = if review_active {
            ActiveReview::get(cx)
                .map(|r| format!("PR #{}", r.pr_number))
                .unwrap_or_else(|| "Review".to_string())
        } else {
            "No Active Review".to_string()
        };

        v_flex()
            .px_2()
            .py_1()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().colors().border)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .child(
                        Label::new(pr_label)
                            .size(LabelSize::Small)
                            .color(Color::Default),
                    )
                    .when(total > 0, |el| {
                        el.child(
                            Label::new(format!("{}/{}", reviewed, total))
                                .size(LabelSize::Small)
                                .color(if reviewed == total {
                                    Color::Success
                                } else {
                                    Color::Muted
                                }),
                        )
                    }),
            )
            .when(total > 0, |el| {
                let pct = reviewed as f32 / total as f32;
                el.child(
                    div()
                        .w_full()
                        .h(px(3.0))
                        .rounded_sm()
                        .bg(cx.theme().colors().border)
                        .child(
                            div()
                                .h_full()
                                .rounded_sm()
                                .bg(if reviewed == total {
                                    cx.theme().colors().version_control_added
                                } else {
                                    cx.theme().colors().version_control_modified
                                })
                                .w(relative(pct)),
                        ),
                )
            })
    }

    fn render_row(
        &self,
        list_index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match &self.flat_list[list_index] {
            FlatEntry::Directory {
                path,
                label,
                depth,
                expanded,
                total_files,
                reviewed_files,
            } => {
                let depth = *depth;
                let expanded = *expanded;
                let all_reviewed = *reviewed_files == *total_files && *total_files > 0;
                let some_reviewed = *reviewed_files > 0 && !all_reviewed;
                let count_label = format!("{}/{}", reviewed_files, total_files);
                let dir_path = path.clone();
                let dir_path2 = path.clone();

                h_flex()
                    .id(ElementId::Name(format!("dir-{}", list_index).into()))
                    .w_full()
                    .pl(px(depth as f32 * TREE_INDENT + 4.0))
                    .pr_2()
                    .py_0p5()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().colors().ghost_element_hover))
                    .when(all_reviewed, |el| el.opacity(0.5))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.toggle_dir(&dir_path, cx);
                    }))
                    .child(
                        Disclosure::new(
                            ElementId::Name(format!("ddisc-{}", list_index).into()),
                            expanded,
                        )
                        .on_click(cx.listener({
                            let dp = path.clone();
                            move |this, _, _window, cx| this.toggle_dir(&dp, cx)
                        })),
                    )
                    .child(
                        div()
                            .occlude()
                            .flex_none()
                            .child(
                                Checkbox::new(
                                    ElementId::Name(format!("dchk-{}", list_index).into()),
                                    if all_reviewed {
                                        ui::ToggleState::Selected
                                    } else if some_reviewed {
                                        ui::ToggleState::Indeterminate
                                    } else {
                                        ui::ToggleState::Unselected
                                    },
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_dir_reviewed(&dir_path2, window, cx);
                                })),
                            ),
                    )
                    .child(
                        Icon::new(IconName::Folder)
                            .size(IconSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(label.clone())
                            .size(LabelSize::Small)
                            .color(Color::Default),
                    )
                    .child(
                        Label::new(count_label)
                            .size(LabelSize::XSmall)
                            .color(if all_reviewed {
                                Color::Success
                            } else {
                                Color::Muted
                            }),
                    )
                    .into_any_element()
            }

            FlatEntry::File { file_index, depth } => {
                let fi = *file_index;
                let depth = *depth;
                let entry = &self.file_entries[fi];
                let name = entry.file_name.clone();
                let is_reviewed = entry.reviewed;
                let is_sem_expanded = entry.sem_expanded;
                let has_sem = self
                    .sem_diff_result
                    .as_ref()
                    .map(|r| !r.entities_for_path(&entry.display_path).is_empty())
                    .unwrap_or(false);
                let file_icon =
                    FileIcons::get_icon(std::path::Path::new(&entry.display_path), cx);

                h_flex()
                    .id(ElementId::Name(format!("file-{}", list_index).into()))
                    .w_full()
                    .pl(px(depth as f32 * TREE_INDENT + 4.0))
                    .pr_2()
                    .py_0p5()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().colors().ghost_element_hover))
                    .when(is_reviewed, |el| el.opacity(0.5))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.navigate_to_file(fi, window, cx);
                    }))
                    .when(has_sem, |el| {
                        el.child(
                            Disclosure::new(
                                ElementId::Name(format!("fdisc-{}", list_index).into()),
                                is_sem_expanded,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_sem_expanded(fi, cx);
                            })),
                        )
                    })
                    .when(!has_sem, |el| el.child(div().w(px(16.0))))
                    .child(
                        div()
                            .occlude()
                            .flex_none()
                            .child(
                                Checkbox::new(
                                    ElementId::Name(format!("fchk-{}", list_index).into()),
                                    if is_reviewed {
                                        ui::ToggleState::Selected
                                    } else {
                                        ui::ToggleState::Unselected
                                    },
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_file_reviewed(fi, window, cx);
                                })),
                            ),
                    )
                    .child(
                        file_icon
                            .map(|icon| {
                                Icon::from_path(icon)
                                    .size(IconSize::Small)
                                    .color(Color::Muted)
                            })
                            .unwrap_or_else(|| {
                                Icon::new(IconName::File)
                                    .size(IconSize::Small)
                                    .color(Color::Muted)
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .child(
                                Label::new(name)
                                    .size(LabelSize::Small)
                                    .color(Color::Default),
                            ),
                    )
                    .into_any_element()
            }

            FlatEntry::Entity {
                label,
                status,
                depth,
            } => {
                let color = match status {
                    EntityStatus::Added => cx.theme().colors().version_control_added,
                    EntityStatus::Modified => cx.theme().colors().version_control_modified,
                    EntityStatus::Deleted => cx.theme().colors().version_control_deleted,
                    EntityStatus::Moved | EntityStatus::Renamed => {
                        cx.theme().colors().version_control_modified
                    }
                };

                h_flex()
                    .w_full()
                    .pl(px(*depth as f32 * TREE_INDENT + 40.0))
                    .pr_2()
                    .py_px()
                    .gap_1()
                    .items_center()
                    .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(color))
                    .child(
                        Label::new(label.clone())
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .into_any_element()
            }
        }
    }
}

fn compact_chain(mut node: &TreeNode) -> (&TreeNode, SharedString) {
    let mut parts = vec![node.name.clone()];
    while node.file_indices.is_empty() && node.children.len() == 1 {
        let child = node.children.values().next().expect("checked len == 1");
        parts.push(child.name.clone());
        node = child;
    }
    (node, SharedString::from(parts.join("/")))
}

// ── Trait impls ──────────────────────────────────────────────────────

impl EventEmitter<PanelEvent> for ReviewStatusPanel {}

impl Focusable for ReviewStatusPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ReviewStatusPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_active = ActiveReview::is_active(cx);

        // Try to bind to the ProjectDiff on each render in case it was created
        // asynchronously after the review started.
        if is_active {
            self.try_bind_project_diff(cx);
            if self.file_entries.is_empty()
                && self
                    .project_diff
                    .as_ref()
                    .and_then(|w| w.upgrade())
                    .is_some()
            {
                self.refresh_from_diff(cx);
            }
        }

        let item_count = self.flat_list.len();
        let scroll_handle = self.scroll_handle.clone();

        v_flex()
            .key_context("ReviewStatusPanel")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(cx.theme().colors().panel_background)
            .child(self.render_header(window, cx))
            .when(!is_active, |el| {
                el.child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .child(
                            Label::new("No active review")
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        )
                        .child(
                            Label::new("Open a PR and click \"Review\" to start")
                                .size(LabelSize::XSmall)
                                .color(Color::Muted),
                        ),
                )
            })
            .when(is_active && self.file_entries.is_empty(), |el| {
                el.child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .child(
                            Label::new("No changed files")
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        ),
                )
            })
            .when(is_active && item_count > 0, |el| {
                el.child(
                    uniform_list(
                        "review-file-list",
                        item_count,
                        cx.processor(
                            move |this: &mut Self, range: Range<usize>, window, cx| {
                                range
                                    .map(|i| this.render_row(i, window, cx))
                                    .collect()
                            },
                        ),
                    )
                    .flex_1()
                    .track_scroll(&scroll_handle),
                )
            })
    }
}

impl Panel for ReviewStatusPanel {
    fn persistent_name() -> &'static str { "ReviewStatusPanel" }
    fn panel_key() -> &'static str { REVIEW_STATUS_PANEL_KEY }
    fn position(&self, _: &Window, cx: &App) -> DockPosition {
        GitPanelSettings::get_global(cx).dock
    }
    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Left | DockPosition::Right)
    }
    fn set_position(&mut self, _: DockPosition, _: &mut Window, _: &mut Context<Self>) {}
    fn size(&self, _: &Window, cx: &App) -> Pixels {
        self.width
            .unwrap_or_else(|| GitPanelSettings::get_global(cx).default_width)
    }
    fn set_size(&mut self, size: Option<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        self.width = size;
        cx.notify();
    }
    fn icon(&self, _: &Window, cx: &App) -> Option<IconName> {
        if ActiveReview::is_active(cx) {
            Some(IconName::ListTodo)
        } else {
            None
        }
    }
    fn icon_tooltip(&self, _: &Window, _cx: &App) -> Option<&'static str> {
        Some("Review Status")
    }
    fn icon_label(&self, _: &Window, cx: &App) -> Option<String> {
        if !ActiveReview::is_active(cx) {
            return None;
        }
        let (reviewed, total) = self.review_progress();
        (total > 0).then(|| format!("{}/{}", reviewed, total))
    }
    fn toggle_action(&self) -> Box<dyn Action> { Box::new(ToggleFocus) }
    fn starts_open(&self, _: &Window, cx: &App) -> bool { ActiveReview::is_active(cx) }
    fn activation_priority(&self) -> u32 { 3 }
}
