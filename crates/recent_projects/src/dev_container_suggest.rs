use gpui::Window;
use project::WorktreeId;
use ui::prelude::*;
use workspace::Workspace;
use worktree::UpdatedEntriesSet;

pub fn suggest_on_worktree_updated(
    _worktree_id: WorktreeId,
    _updated_entries: &UpdatedEntriesSet,
    _project: &gpui::Entity<project::Project>,
    _window: &mut Window,
    _cx: &mut Context<Workspace>,
) {
    // Dev container support has been removed.
}
