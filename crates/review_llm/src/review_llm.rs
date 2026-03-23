use anyhow::{Context as _, Result, bail};
use futures::AsyncReadExt;
use http_client::{AsyncBody, HttpClient, HttpRequestExt, RedirectPolicy, Request};
use sem_diff::{EntityStatus, SemDiffResult};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const ANTHROPIC_API_URL: &str = "https://api.anthropic.com/v1/messages";
const DEFAULT_MODEL: &str = "claude-sonnet-4-20250514";
const DEFAULT_MAX_TOKENS: u32 = 4096;

/// A step in the AI-generated review tour.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TourStep {
    pub title: String,
    pub explanation: String,
    pub file_path: String,
    #[serde(default)]
    pub start_line: Option<u32>,
    #[serde(default)]
    pub end_line: Option<u32>,
    #[serde(default)]
    pub entity_names: Vec<String>,
}

/// Input data for generating a review tour.
pub struct TourRequest {
    pub pr_title: String,
    pub pr_body: Option<String>,
    pub sem_diff: SemDiffResult,
    /// The raw `git diff` output (unified diff). Included in the prompt so the
    /// LLM can see actual code changes and use correct file paths.
    pub git_diff: String,
    /// Exact file paths from `git diff --name-status`. Used to validate that
    /// the LLM returns real paths rather than hallucinated ones.
    pub changed_files: Vec<String>,
}

/// Minimal LLM client for generating PR review tours.
pub struct LlmClient {
    http: Arc<dyn HttpClient>,
    api_key: Option<String>,
    model: String,
}

impl LlmClient {
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        let api_key = std::env::var("ANTHROPIC_API_KEY").ok();
        Self {
            http,
            api_key,
            model: DEFAULT_MODEL.to_string(),
        }
    }

    pub fn with_api_key(http: Arc<dyn HttpClient>, api_key: String) -> Self {
        Self {
            http,
            api_key: Some(api_key),
            model: DEFAULT_MODEL.to_string(),
        }
    }

    pub fn with_model(mut self, model: String) -> Self {
        self.model = model;
        self
    }

    pub fn has_api_key(&self) -> bool {
        self.api_key.is_some()
    }

    /// Generate a review tour from PR metadata and semantic diff results.
    pub async fn generate_tour(&self, request: TourRequest) -> Result<Vec<TourStep>> {
        let api_key = self
            .api_key
            .as_ref()
            .context("Anthropic API key not configured. Set it in Zed settings or via the ANTHROPIC_API_KEY environment variable.")?;

        let user_message = build_tour_prompt(&request);

        let body = serde_json::to_vec(&AnthropicRequest {
            model: &self.model,
            max_tokens: DEFAULT_MAX_TOKENS,
            system: SYSTEM_PROMPT,
            messages: vec![AnthropicMessage {
                role: "user",
                content: &user_message,
            }],
        })?;

        let http_request = Request::post(ANTHROPIC_API_URL)
            .header("Content-Type", "application/json")
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .follow_redirects(RedirectPolicy::FollowAll)
            .body(AsyncBody::from(body))?;

        let mut response = self
            .http
            .send(http_request)
            .await
            .context("failed to send request to Anthropic API")?;

        let mut response_body = Vec::new();
        response
            .body_mut()
            .read_to_end(&mut response_body)
            .await
            .context("failed to read Anthropic API response")?;

        let status = response.status();
        if status.is_client_error() || status.is_server_error() {
            let text = String::from_utf8_lossy(&response_body);
            // Try to extract a human-readable error message from the API response
            if let Ok(err_resp) = serde_json::from_slice::<AnthropicErrorResponse>(&response_body) {
                bail!(
                    "Anthropic API error ({}): {}",
                    status.as_u16(),
                    err_resp.error.message
                );
            }
            bail!("Anthropic API error ({}): {}", status.as_u16(), text);
        }

        let api_response: AnthropicResponse = serde_json::from_slice(&response_body)
            .with_context(|| {
                let preview = String::from_utf8_lossy(&response_body);
                let truncated: String = preview.chars().take(500).collect();
                format!(
                    "failed to parse Anthropic API response: {}",
                    truncated
                )
            })?;

        let text = api_response
            .content
            .into_iter()
            .find(|block| block.block_type == "text")
            .map(|block| block.text)
            .context("no text content in Anthropic API response")?;

        parse_tour_steps(&text, &request.changed_files)
    }
}

fn build_tour_prompt(request: &TourRequest) -> String {
    let mut prompt = String::new();

    prompt.push_str("## Pull Request\n");
    prompt.push_str(&format!("Title: {}\n", request.pr_title));
    if let Some(body) = &request.pr_body {
        if !body.is_empty() {
            prompt.push_str(&format!("Description:\n{}\n", body));
        }
    }
    prompt.push('\n');

    // List exact file paths so the LLM knows what's valid
    prompt.push_str("## Changed Files (exact paths)\n");
    for path in &request.changed_files {
        prompt.push_str(&format!("- {}\n", path));
    }
    prompt.push('\n');

    prompt.push_str("## Semantic Changes\n");
    if request.sem_diff.is_empty() {
        prompt.push_str("No semantic entity changes detected.\n");
    } else {
        prompt.push_str(&format!("Summary: {}\n\n", request.sem_diff.summary()));
        for entity in &request.sem_diff.entities {
            let status_label = match entity.status {
                EntityStatus::Added => "+",
                EntityStatus::Modified => "~",
                EntityStatus::Deleted => "-",
                EntityStatus::Moved => ">",
                EntityStatus::Renamed => "=>",
            };
            let location = match (entity.start_line, entity.end_line) {
                (Some(start), Some(end)) => format!(" (L{}-L{})", start, end),
                (Some(start), None) => format!(" (L{})", start),
                _ => String::new(),
            };
            prompt.push_str(&format!(
                "[{}] {} {} in {}{}\n",
                status_label,
                entity.kind_label(),
                entity.name,
                entity.file_path.display(),
                location,
            ));
        }
    }
    prompt.push('\n');

    // Include the actual unified diff (truncated if huge)
    if !request.git_diff.is_empty() {
        prompt.push_str("## Git Diff\n```diff\n");
        // Cap at ~60k chars to stay within context limits
        const MAX_DIFF_CHARS: usize = 60_000;
        if request.git_diff.len() > MAX_DIFF_CHARS {
            prompt.push_str(&request.git_diff[..MAX_DIFF_CHARS]);
            prompt.push_str("\n... (diff truncated)\n");
        } else {
            prompt.push_str(&request.git_diff);
        }
        prompt.push_str("```\n\n");
    }

    prompt.push_str("## Instructions\n");
    prompt.push_str(
        "Create a guided review tour with 3-10 steps. Each step should:\n\
         1. Group related entity changes that form a single logical change\n\
         2. Order from most foundational changes to dependent ones\n\
         3. Explain what changed and what a reviewer should look for\n\n\
         CRITICAL: The \"file_path\" in each step MUST be copied exactly from the \
         \"Changed Files\" list above. Do NOT invent, shorten, or change file paths.\n\n\
         Respond with ONLY a JSON array (no markdown fences). Each element:\n\
         - \"title\": Short title (under 60 chars)\n\
         - \"explanation\": Markdown explanation (2-4 sentences)\n\
         - \"file_path\": EXACT path from the Changed Files list above\n\
         - \"start_line\": Start line number to highlight (null if N/A)\n\
         - \"end_line\": End line number to highlight (null if N/A)\n\
         - \"entity_names\": Array of entity names involved\n",
    );

    prompt
}

/// Parse the LLM response text into tour steps, then validate file paths
/// against the actual changed files list to fix any hallucinated paths.
fn parse_tour_steps(text: &str, changed_files: &[String]) -> Result<Vec<TourStep>> {
    let json_text = extract_json_array(text);
    let mut steps: Vec<TourStep> =
        serde_json::from_str(json_text).context("failed to parse tour steps from LLM response")?;
    if steps.is_empty() {
        bail!("LLM returned an empty tour");
    }

    if !changed_files.is_empty() {
        for step in &mut steps {
            if !changed_files.iter().any(|f| f == &step.file_path) {
                if let Some(best) = find_closest_path(&step.file_path, changed_files) {
                    step.file_path = best;
                }
            }
        }
    }

    Ok(steps)
}

/// Match a possibly-wrong LLM path to the closest real changed file.
/// Tries exact filename, then stem (ignoring extension), then longest common suffix.
fn find_closest_path(bad_path: &str, candidates: &[String]) -> Option<String> {
    if candidates.is_empty() {
        return None;
    }

    let bad_name = bad_path.rsplit('/').next().unwrap_or(bad_path);
    let bad_stem = bad_name.split('.').next().unwrap_or(bad_name);

    // Exact filename match
    let name_matches: Vec<&String> = candidates
        .iter()
        .filter(|c| c.rsplit('/').next().unwrap_or(c) == bad_name)
        .collect();
    if name_matches.len() == 1 {
        return Some(name_matches[0].clone());
    }

    // Stem match (ignores extension — catches .go vs .rs hallucinations)
    let stem_matches: Vec<&String> = candidates
        .iter()
        .filter(|c| {
            let c_name = c.rsplit('/').next().unwrap_or(c);
            c_name.split('.').next().unwrap_or(c_name) == bad_stem
        })
        .collect();
    if stem_matches.len() == 1 {
        return Some(stem_matches[0].clone());
    }
    let pool = if !stem_matches.is_empty() {
        stem_matches
    } else {
        candidates.iter().collect()
    };

    // Longest common path-component suffix
    let bad_parts: Vec<&str> = bad_path.rsplit('/').collect();
    let mut best_score = 0usize;
    let mut best = &candidates[0];
    for candidate in &pool {
        let c_parts: Vec<&str> = candidate.rsplit('/').collect();
        let mut score = 0;
        for (a, b) in bad_parts.iter().zip(c_parts.iter()) {
            let a_stem = a.split('.').next().unwrap_or(a);
            let b_stem = b.split('.').next().unwrap_or(b);
            if a_stem == b_stem {
                score += 1;
            } else {
                break;
            }
        }
        if score > best_score {
            best_score = score;
            best = candidate;
        }
    }

    if best_score > 0 {
        return Some(best.clone());
    }

    // Last resort: score each candidate by how many of the bad path's directory
    // components appear anywhere in the candidate path.
    let bad_dirs: Vec<&str> = bad_path.split('/').collect();
    let mut best_overlap = 0usize;
    let mut best_candidate = &candidates[0];
    for candidate in candidates {
        let overlap = bad_dirs
            .iter()
            .filter(|part| candidate.split('/').any(|c| c == **part))
            .count();
        if overlap > best_overlap {
            best_overlap = overlap;
            best_candidate = candidate;
        }
    }

    if best_overlap > 0 {
        Some(best_candidate.clone())
    } else {
        None
    }
}

/// Extract a JSON array from text that may be wrapped in markdown code fences.
fn extract_json_array(text: &str) -> &str {
    let trimmed = text.trim();

    // Strip ```json ... ``` fences
    if let Some(after_fence) = trimmed.strip_prefix("```json") {
        if let Some(content) = after_fence.strip_suffix("```") {
            return content.trim();
        }
    }
    if let Some(after_fence) = trimmed.strip_prefix("```") {
        if let Some(content) = after_fence.strip_suffix("```") {
            return content.trim();
        }
    }

    // Find the first [ and last ] to extract the JSON array
    if let (Some(start), Some(end)) = (trimmed.find('['), trimmed.rfind(']')) {
        if start < end {
            return &trimmed[start..=end];
        }
    }

    trimmed
}

// ── Anthropic API types ─────────────────────────────────────────────

#[derive(Serialize)]
struct AnthropicRequest<'a> {
    model: &'a str,
    max_tokens: u32,
    system: &'a str,
    messages: Vec<AnthropicMessage<'a>>,
}

#[derive(Serialize)]
struct AnthropicMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct AnthropicResponse {
    #[serde(default)]
    content: Vec<ContentBlock>,
}

#[derive(Deserialize)]
struct ContentBlock {
    #[serde(rename = "type")]
    block_type: String,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct AnthropicErrorResponse {
    error: AnthropicError,
}

#[derive(Deserialize)]
struct AnthropicError {
    message: String,
}

const SYSTEM_PROMPT: &str = "\
You are a code review assistant that creates guided tours through pull request changes. \
You analyze semantic code changes and create a logical walkthrough that helps reviewers \
understand what was changed and in what order to review the changes.\n\n\
Focus on:\n\
- Grouping related changes together into coherent steps\n\
- Starting with foundational changes (new types, interfaces) before dependent ones\n\
- Highlighting what a reviewer should pay attention to in each step\n\
- Keeping explanations concise and actionable\n\n\
Always respond with ONLY a valid JSON array of tour step objects. No markdown fences, \
no extra text before or after the array.";

// ── SemEntityChange helper extension ─────────────────────────────────

trait EntityKindLabel {
    fn kind_label(&self) -> &'static str;
}

impl EntityKindLabel for sem_diff::SemEntityChange {
    fn kind_label(&self) -> &'static str {
        match self.kind {
            sem_diff::EntityKind::Function => "fn",
            sem_diff::EntityKind::Method => "method",
            sem_diff::EntityKind::Class => "class",
            sem_diff::EntityKind::Struct => "struct",
            sem_diff::EntityKind::Enum => "enum",
            sem_diff::EntityKind::Interface => "trait",
            sem_diff::EntityKind::Module => "mod",
            sem_diff::EntityKind::Constant => "const",
            sem_diff::EntityKind::Variable => "var",
            sem_diff::EntityKind::Type => "type",
            sem_diff::EntityKind::Other => "entity",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_json_array_plain() {
        let input = r#"[{"title": "test"}]"#;
        assert_eq!(extract_json_array(input), input);
    }

    #[test]
    fn test_extract_json_array_with_fences() {
        let input = "```json\n[{\"title\": \"test\"}]\n```";
        assert_eq!(extract_json_array(input), "[{\"title\": \"test\"}]");
    }

    #[test]
    fn test_extract_json_array_with_surrounding_text() {
        let input = "Here is the tour:\n[{\"title\": \"test\"}]\nDone!";
        assert_eq!(extract_json_array(input), "[{\"title\": \"test\"}]");
    }

    #[test]
    fn test_parse_tour_steps() {
        let json = r#"[
            {
                "title": "Add new struct",
                "explanation": "A new FooBar struct was added.",
                "file_path": "src/lib.rs",
                "start_line": 10,
                "end_line": 20,
                "entity_names": ["FooBar"]
            }
        ]"#;
        let changed = vec!["src/lib.rs".to_string()];
        let steps = parse_tour_steps(json, &changed).unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].title, "Add new struct");
        assert_eq!(steps[0].file_path, "src/lib.rs");
        assert_eq!(steps[0].start_line, Some(10));
        assert_eq!(steps[0].entity_names, vec!["FooBar"]);
    }

    #[test]
    fn test_build_tour_prompt_includes_pr_info() {
        let request = TourRequest {
            pr_title: "Fix race condition in worker pool".to_string(),
            pr_body: Some("This fixes #123".to_string()),
            sem_diff: SemDiffResult::default(),
            git_diff: String::new(),
            changed_files: vec![],
        };
        let prompt = build_tour_prompt(&request);
        assert!(prompt.contains("Fix race condition"));
        assert!(prompt.contains("This fixes #123"));
        assert!(prompt.contains("No semantic entity changes"));
    }

    #[test]
    fn test_path_fixup_wrong_extension() {
        let json = r#"[{
            "title": "Test",
            "explanation": "Test step",
            "file_path": "tsdb/compactor.go",
            "entity_names": []
        }]"#;
        let changed = vec![
            "domains/tsdb/libs/tsdb_storage/src/compaction.rs".to_string(),
            "other/unrelated.rs".to_string(),
        ];
        let steps = parse_tour_steps(json, &changed).unwrap();
        // "tsdb" directory component matches in the first candidate
        assert_eq!(
            steps[0].file_path,
            "domains/tsdb/libs/tsdb_storage/src/compaction.rs"
        );
    }

    #[test]
    fn test_path_fixup_exact_stem_match() {
        let json = r#"[{
            "title": "Test",
            "explanation": "Test step",
            "file_path": "src/compaction.go",
            "entity_names": []
        }]"#;
        let changed = vec![
            "domains/tsdb/libs/tsdb_storage/src/compaction.rs".to_string(),
        ];
        let steps = parse_tour_steps(json, &changed).unwrap();
        assert_eq!(steps[0].file_path, "domains/tsdb/libs/tsdb_storage/src/compaction.rs");
    }
}
