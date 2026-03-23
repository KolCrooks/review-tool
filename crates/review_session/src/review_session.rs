use collections::HashMap;
use github_api::{GitHubApiClient, RepoInfo, ReviewComment};
use gpui::App;
use std::path::Path;
use std::sync::Arc;

/// Global state tracking the currently active PR review.
/// Set when a PR is checked out for review, cleared when review ends.
/// Title bar and other UI components can read this to show review status.
pub struct ActiveReview {
    pub pr_number: u64,
    pub pr_title: String,
    pub repo_name: String,
    pub head_sha: String,
    /// The PR's base branch (e.g. "main"). Used for merge-base diff computation.
    pub base_ref: String,
    pub previous_branch: Option<String>,
    pub working_dir: Arc<Path>,
    pub review_comments: Vec<ReviewComment>,
    pub repo_info: RepoInfo,
    pub github_client: Arc<GitHubApiClient>,
}

impl gpui::Global for ActiveReview {}

impl ActiveReview {
    pub fn get(cx: &App) -> Option<&Self> {
        cx.try_global::<Self>()
    }

    pub fn is_active(cx: &App) -> bool {
        cx.try_global::<Self>().is_some()
    }

    /// Returns comment threads grouped by file path.
    /// Each thread has a root comment and zero or more replies, ordered chronologically.
    pub fn comment_threads_for_path(&self, path: &str) -> Vec<CommentThread> {
        let path_comments: Vec<&ReviewComment> = self
            .review_comments
            .iter()
            .filter(|c| c.path == path)
            .collect();

        if path_comments.is_empty() {
            return Vec::new();
        }

        let mut roots: Vec<&ReviewComment> = Vec::new();
        let mut replies_by_root: HashMap<u64, Vec<&ReviewComment>> = HashMap::default();

        for comment in &path_comments {
            if let Some(parent_id) = comment.in_reply_to_id {
                replies_by_root
                    .entry(parent_id)
                    .or_default()
                    .push(comment);
            } else {
                roots.push(comment);
            }
        }

        // Sort roots by line number, then by creation time
        roots.sort_by(|a, b| {
            let line_a = a.line.or(a.original_line).unwrap_or(0);
            let line_b = b.line.or(b.original_line).unwrap_or(0);
            line_a.cmp(&line_b).then(a.created_at.cmp(&b.created_at))
        });

        roots
            .into_iter()
            .map(|root| {
                let mut replies = replies_by_root.remove(&root.id).unwrap_or_default();
                replies.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                CommentThread {
                    root: root.clone(),
                    replies: replies.into_iter().cloned().collect(),
                    collapsed: false,
                }
            })
            .collect()
    }

    /// Returns all unique file paths that have review comments.
    pub fn commented_file_paths(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = self
            .review_comments
            .iter()
            .map(|c| c.path.as_str())
            .collect::<collections::HashSet<_>>()
            .into_iter()
            .collect();
        paths.sort();
        paths
    }

    /// Returns the total number of root comment threads (not counting replies).
    pub fn thread_count(&self) -> usize {
        self.review_comments
            .iter()
            .filter(|c| c.in_reply_to_id.is_none())
            .count()
    }
}

/// A thread of review comments: one root comment with zero or more replies.
#[derive(Clone)]
pub struct CommentThread {
    pub root: ReviewComment,
    pub replies: Vec<ReviewComment>,
    pub collapsed: bool,
}

impl CommentThread {
    /// The line number this thread targets (prefers current line, falls back to original).
    pub fn line(&self) -> Option<u32> {
        self.root.line.or(self.root.original_line)
    }

    /// Whether this comment is on an outdated diff (line was moved/deleted).
    pub fn is_outdated(&self) -> bool {
        self.root.line.is_none() && self.root.original_line.is_some()
    }

    /// Total number of comments in the thread (root + replies).
    pub fn comment_count(&self) -> usize {
        1 + self.replies.len()
    }
}
