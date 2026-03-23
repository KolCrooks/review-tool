use anyhow::{Context as _, Result, bail};
use chrono::{DateTime, Utc};
use futures::AsyncReadExt;
use git::RemoteUrl;
use http_client::{AsyncBody, HttpClient, HttpRequestExt, RedirectPolicy, Request};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use std::sync::Arc;

use std::process::Command;

const GITHUB_API_URL: &str = "https://api.github.com";

fn token_from_gh_cli() -> Option<String> {
    let output = Command::new("gh")
        .args(["auth", "token"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let token = String::from_utf8(output.stdout).ok()?.trim().to_string();
    if token.is_empty() { None } else { Some(token) }
}

#[derive(Debug, Clone)]
pub struct RepoInfo {
    pub owner: String,
    pub repo: String,
}

impl RepoInfo {
    pub fn from_remote_url(url_str: &str) -> Option<Self> {
        let url = RemoteUrl::from_str(url_str).ok()?;
        let host = url.host_str()?;
        if !host.contains("github.com") {
            return None;
        }
        let mut segments = url.path_segments()?;
        let owner = segments.next()?.to_string();
        let repo = segments.next()?.trim_end_matches(".git").to_string();
        if owner.is_empty() || repo.is_empty() {
            return None;
        }
        Some(Self { owner, repo })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub body: Option<String>,
    pub state: PullRequestState,
    pub user: GitHubUser,
    pub head: GitRef,
    pub base: GitRef,
    pub labels: Vec<Label>,
    pub assignees: Vec<GitHubUser>,
    pub requested_reviewers: Vec<GitHubUser>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub merged_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
    pub changed_files: Option<u32>,
    pub draft: bool,
    pub mergeable: Option<bool>,
    pub html_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PullRequestState {
    Open,
    Closed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubUser {
    pub login: String,
    pub id: u64,
    pub avatar_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitRef {
    #[serde(rename = "ref")]
    pub ref_name: String,
    pub sha: String,
    pub repo: Option<GitRefRepo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitRefRepo {
    pub full_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Label {
    pub name: String,
    pub color: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Review {
    pub id: u64,
    pub user: GitHubUser,
    pub body: Option<String>,
    pub state: ReviewState,
    pub submitted_at: Option<DateTime<Utc>>,
    pub html_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReviewState {
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
    Pending,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewComment {
    pub id: u64,
    pub pull_request_review_id: Option<u64>,
    pub user: GitHubUser,
    pub body: String,
    pub path: String,
    pub line: Option<u32>,
    pub original_line: Option<u32>,
    pub side: Option<String>,
    pub start_line: Option<u32>,
    pub start_side: Option<String>,
    pub commit_id: String,
    pub original_commit_id: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub html_url: String,
    pub in_reply_to_id: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueComment {
    pub id: u64,
    pub user: GitHubUser,
    pub body: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub html_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckRunsResponse {
    pub total_count: u32,
    pub check_runs: Vec<CheckRun>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckRun {
    pub id: u64,
    pub name: String,
    pub status: CheckRunStatus,
    pub conclusion: Option<CheckRunConclusion>,
    pub html_url: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckRunStatus {
    Queued,
    InProgress,
    Completed,
    Waiting,
    Requested,
    Pending,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckRunConclusion {
    Success,
    Failure,
    Neutral,
    Cancelled,
    Skipped,
    TimedOut,
    ActionRequired,
    Stale,
    StartupFailure,
}

#[derive(Debug, Clone, Serialize)]
pub struct CreateReviewComment {
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_side: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CreateReview {
    pub body: Option<String>,
    pub event: ReviewEvent,
    pub comments: Vec<CreateReviewComment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReviewEvent {
    Approve,
    RequestChanges,
    Comment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewStatusSummary {
    Approved,
    ChangesRequested,
    Pending,
}

impl PullRequest {
    pub fn review_status(&self, reviews: &[Review]) -> ReviewStatusSummary {
        let mut latest_by_user: std::collections::HashMap<u64, &Review> =
            std::collections::HashMap::new();
        for review in reviews {
            let entry = latest_by_user.entry(review.user.id);
            entry
                .and_modify(|existing| {
                    if review.submitted_at > existing.submitted_at {
                        *existing = review;
                    }
                })
                .or_insert(review);
        }

        let mut has_approval = false;
        for review in latest_by_user.values() {
            match review.state {
                ReviewState::ChangesRequested => return ReviewStatusSummary::ChangesRequested,
                ReviewState::Approved => has_approval = true,
                _ => {}
            }
        }

        if has_approval {
            ReviewStatusSummary::Approved
        } else {
            ReviewStatusSummary::Pending
        }
    }
}

pub struct GitHubApiClient {
    http: Arc<dyn HttpClient>,
    token: Option<String>,
}

impl GitHubApiClient {
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        let token = std::env::var("GITHUB_TOKEN")
            .ok()
            .or_else(token_from_gh_cli);
        Self { http, token }
    }

    pub fn new_with_token(http: Arc<dyn HttpClient>, token: String) -> Self {
        Self {
            http,
            token: Some(token),
        }
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    fn build_request(&self, method: &str, url: &str) -> http_client::Builder {
        let builder = match method {
            "GET" => Request::get(url),
            "POST" => Request::post(url),
            "PUT" => Request::put(url),
            "PATCH" => Request::patch(url),
            "DELETE" => Request::delete(url),
            _ => Request::get(url),
        };

        let builder = builder
            .header("Accept", "application/vnd.github.v3+json")
            .header("User-Agent", "zed-pr-review")
            .follow_redirects(RedirectPolicy::FollowAll);

        match &self.token {
            Some(token) => builder.header("Authorization", format!("Bearer {}", token)),
            None => builder,
        }
    }

    async fn send_request<T: serde::de::DeserializeOwned>(
        &self,
        request: http_client::http::Request<AsyncBody>,
    ) -> Result<T> {
        let mut response = self
            .http
            .send(request)
            .await
            .context("failed to send request")?;

        let mut body = Vec::new();
        response
            .body_mut()
            .read_to_end(&mut body)
            .await
            .context("failed to read response body")?;

        let status = response.status();
        if status.is_client_error() || status.is_server_error() {
            let text = String::from_utf8_lossy(&body);
            bail!(
                "GitHub API error ({}): {}",
                status.as_u16(),
                text
            );
        }

        serde_json::from_slice(&body).context("failed to deserialize GitHub API response")
    }

    pub async fn list_pull_requests(
        &self,
        repo: &RepoInfo,
        state: &str,
        per_page: u32,
        page: u32,
    ) -> Result<Vec<PullRequest>> {
        let url = format!(
            "{GITHUB_API_URL}/repos/{}/{}/pulls?state={}&per_page={}&page={}&sort=updated&direction=desc",
            repo.owner, repo.repo, state, per_page, page
        );

        let request = self.build_request("GET", &url).body(Default::default())?;
        self.send_request(request).await
    }

    pub async fn get_pull_request(
        &self,
        repo: &RepoInfo,
        number: u64,
    ) -> Result<PullRequest> {
        let url = format!(
            "{GITHUB_API_URL}/repos/{}/{}/pulls/{}",
            repo.owner, repo.repo, number
        );

        let request = self.build_request("GET", &url).body(Default::default())?;
        self.send_request(request).await
    }

    pub async fn list_reviews(
        &self,
        repo: &RepoInfo,
        pull_number: u64,
    ) -> Result<Vec<Review>> {
        let url = format!(
            "{GITHUB_API_URL}/repos/{}/{}/pulls/{}/reviews",
            repo.owner, repo.repo, pull_number
        );

        let request = self.build_request("GET", &url).body(Default::default())?;
        self.send_request(request).await
    }

    pub async fn list_review_comments(
        &self,
        repo: &RepoInfo,
        pull_number: u64,
    ) -> Result<Vec<ReviewComment>> {
        let url = format!(
            "{GITHUB_API_URL}/repos/{}/{}/pulls/{}/comments?per_page=100",
            repo.owner, repo.repo, pull_number
        );

        let request = self.build_request("GET", &url).body(Default::default())?;
        self.send_request(request).await
    }

    pub async fn list_issue_comments(
        &self,
        repo: &RepoInfo,
        issue_number: u64,
    ) -> Result<Vec<IssueComment>> {
        let url = format!(
            "{GITHUB_API_URL}/repos/{}/{}/issues/{}/comments?per_page=100",
            repo.owner, repo.repo, issue_number
        );

        let request = self.build_request("GET", &url).body(Default::default())?;
        self.send_request(request).await
    }

    pub async fn get_check_runs(
        &self,
        repo: &RepoInfo,
        commit_sha: &str,
    ) -> Result<CheckRunsResponse> {
        let url = format!(
            "{GITHUB_API_URL}/repos/{}/{}/commits/{}/check-runs?per_page=100",
            repo.owner, repo.repo, commit_sha
        );

        let request = self.build_request("GET", &url).body(Default::default())?;
        self.send_request(request).await
    }

    pub async fn create_review_comment(
        &self,
        repo: &RepoInfo,
        pull_number: u64,
        comment: &CreateReviewComment,
    ) -> Result<ReviewComment> {
        let url = format!(
            "{GITHUB_API_URL}/repos/{}/{}/pulls/{}/comments",
            repo.owner, repo.repo, pull_number
        );

        let body = serde_json::to_vec(comment)?;
        let request = self
            .build_request("POST", &url)
            .header("Content-Type", "application/json")
            .body(body.into())?;
        self.send_request(request).await
    }

    pub async fn submit_review(
        &self,
        repo: &RepoInfo,
        pull_number: u64,
        review: &CreateReview,
    ) -> Result<Review> {
        let url = format!(
            "{GITHUB_API_URL}/repos/{}/{}/pulls/{}/reviews",
            repo.owner, repo.repo, pull_number
        );

        let body = serde_json::to_vec(review)?;
        let request = self
            .build_request("POST", &url)
            .header("Content-Type", "application/json")
            .body(body.into())?;
        self.send_request(request).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_repo_info_from_https_url() {
        let info = RepoInfo::from_remote_url("https://github.com/octocat/hello-world.git");
        let info = info.expect("should parse");
        assert_eq!(info.owner, "octocat");
        assert_eq!(info.repo, "hello-world");
    }

    #[test]
    fn test_repo_info_from_ssh_url() {
        let info = RepoInfo::from_remote_url("git@github.com:octocat/hello-world.git");
        let info = info.expect("should parse");
        assert_eq!(info.owner, "octocat");
        assert_eq!(info.repo, "hello-world");
    }

    #[test]
    fn test_repo_info_from_non_github_url() {
        let info = RepoInfo::from_remote_url("https://gitlab.com/user/repo.git");
        assert!(info.is_none());
    }

    #[test]
    fn test_review_status_summary() {
        let pr = PullRequest {
            number: 1,
            title: "Test".into(),
            body: None,
            state: PullRequestState::Open,
            user: GitHubUser {
                login: "user".into(),
                id: 1,
                avatar_url: String::new(),
            },
            head: GitRef {
                ref_name: "feature".into(),
                sha: "abc".into(),
                repo: None,
            },
            base: GitRef {
                ref_name: "main".into(),
                sha: "def".into(),
                repo: None,
            },
            labels: vec![],
            assignees: vec![],
            requested_reviewers: vec![],
            created_at: Utc::now(),
            updated_at: Utc::now(),
            merged_at: None,
            closed_at: None,
            additions: None,
            deletions: None,
            changed_files: None,
            draft: false,
            mergeable: None,
            html_url: String::new(),
        };

        assert_eq!(pr.review_status(&[]), ReviewStatusSummary::Pending);

        let approved_review = Review {
            id: 1,
            user: GitHubUser {
                login: "reviewer".into(),
                id: 2,
                avatar_url: String::new(),
            },
            body: None,
            state: ReviewState::Approved,
            submitted_at: Some(Utc::now()),
            html_url: String::new(),
        };
        assert_eq!(
            pr.review_status(&[approved_review]),
            ReviewStatusSummary::Approved
        );
    }
}
