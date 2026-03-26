# Zed → PR Review Tool Fork

## Vision

Fork Zed into a dedicated PR review tool that keeps the best parts of Zed (themes, editor panes, LSP, tree-sitter highlighting) and adds purpose-built PR review features: a PR list panel, PR detail view, one-click checkout + AI-guided review tour, inline GitHub comments, and semantic diff via [sem](https://github.com/Ataraxy-Labs/sem).

---

## Part 1: Codebase Pruning

### What We Keep

| Capability | Crates |
|---|---|
| UI framework | `gpui`, `gpui_*`, `ui`, `ui_*`, `component`, `story` |
| Editor core | `editor`, `text`, `rope`, `multi_buffer`, `buffer_diff`, `streaming_diff`, `sum_tree` |
| Language / LSP / Tree-sitter | `language`, `languages`, `lsp`, `language_extension` |
| Project / FS / Git | `project`, `worktree`, `fs`, `git`, `git_hosting_providers` |
| Workspace / Panels / Dock | `workspace`, `panel`, `sidebar` |
| Theme / Settings | `theme`, `theme_extension`, `theme_selector`, `settings`, `settings_ui`, `settings_json` |
| Search / Navigation | `search`, `file_finder`, `outline`, `outline_panel`, `project_panel`, `project_symbols`, `go_to_line` |
| Git UI (existing diff views) | `git_ui`, `git_graph` |
| Extensions (loads LSPs + themes) | `extension`, `extension_host`, `language_extension`, `theme_extension` |
| Markdown rendering | `markdown`, `markdown_preview`, `html_to_markdown` |
| Infrastructure | `client`, `http_client`, `http_client_tls`, `reqwest_client`, `rpc`, `proto`, `db`, `migrator`, `sqlez`, `sqlez_macros`, `paths`, `util`, `util_macros`, `collections`, `net`, `clock`, `time_format`, `fuzzy` |
| UI components | `picker`, `menu`, `command_palette`, `breadcrumbs`, `title_bar`, `platform_title_bar`, `quick_action_bar`, `tab_switcher`, `activity_indicator`, `file_icons`, `icons`, `assets` |
| Terminal | `terminal`, `terminal_view` |
| Misc | `diagnostics`, `snippet`, `snippet_provider`, `feature_flags`, `release_channel`, `zed_actions`, `node_runtime`, `session`, `system_specs`, `encoding_selector`, `line_ending_selector`, `language_selector` |

### Phase 1 — Trivial Removals ✅ DONE

Deleted crate directories, removed from workspace `Cargo.toml`, removed `init()` calls, fixed all compilation errors.

| Feature | Crates removed |
|---|---|
| Collaboration | `collab`, `collab_ui`, `call`, `channel`, `livekit_api`, `livekit_client` |
| Vim | `vim` (kept `vim_mode_setting` — tiny settings crate used by `editor`) |
| Journal | `journal` |
| Auto-update | `auto_update_ui`, `auto_update_helper` |
| REPL / Tasks | `repl`, `tasks_ui` (kept `task` — used by `project` and `workspace`) |
| Debugging | `dap_adapters`, `debugger_ui`, `debugger_tools` |
| Feedback / Onboarding | `feedback`, `ai_onboarding`, `onboarding` |
| Storybook / Previews | `storybook`, `component_preview`, `csv_preview`, `svg_preview`, `image_viewer` |
| Sidebar | `sidebar` (workspace trait kept; implementation removed) |

Key fixes in kept crates: gutted `title_bar/collab.rs`, stubbed `update_version.rs`, removed channel refs from `file_finder`, collab panels from `initialize_panels`, debugger toolbar items.

### Phase 2 — AI / LLM Removal ✅ DONE

| Feature | Crates removed |
|---|---|
| Agent system | `agent`, `agent_ui`, `agent_settings`, `agent_servers`, `acp_thread`, `acp_tools` |
| Copilot | `copilot`, `copilot_chat`, `copilot_ui` |
| Edit prediction | `edit_prediction`, `edit_prediction_ui`, `edit_prediction_cli`, `edit_prediction_context` (kept `edit_prediction_types` — tiny types crate used by `editor`) |
| LLM infra | `language_model`, `language_models` |
| LLM providers | `anthropic`, `bedrock`, `codestral`, `deepseek`, `google_ai`, `lmstudio`, `mistral`, `ollama`, `open_ai`, `open_router`, `x_ai` |
| Web search | `web_search`, `web_search_providers` |
| Prompt / Eval | `prompt_store`, `zeta_prompt`, `eval`, `eval_cli`, `eval_utils` |
| Assistants | `assistant_text_thread`, `assistant_slash_command`, `assistant_slash_commands` |
| Other | `rules_library`, `aws_http_client`, `action_log`, `auto_update`, `debug_adapter_extension`, `dap_adapters`, `ai_onboarding`, `onboarding` |

Key fixes: gutted AI commit message generation in `git_panel.rs`, stubbed agent settings pages in `settings_ui`, removed `edit_prediction` from `language_tools/lsp_log_view`, removed `assistant_slash_command` from `terminal_view`, removed `AgentSettings` from quick action bar. Removed `PromptBuilder` parameter from `initialize_workspace`.

### Phase 3 — Cloud / Remote Removal ✅ DONE

| Feature | Crates removed |
|---|---|
| Remote dev | `remote`, `remote_server`, `remote_connection`, `dev_container` |
| Zed cloud | `cloud_api_client`, `cloud_api_types`, `cloud_llm_client`, `credentials_provider` |
| Audio | `audio`, `denoise` |
| Other | `vercel` |

Key fixes: `client` crate — moved `Plan`, `AuthenticatedUser` types locally, stubbed `connect_to_cloud()`; `project` crate — removed `Project::remote()` constructor, simplified all `remote_client` branches to local-only; `workspace` crate — defined `RemoteConnectionOptions`/`SshConnectionOptions` locally in `persistence/model.rs`; `extension` crate — defined `ExtensionProvides` enum locally; gutted `remote_debug.rs`, `reliability.rs`, `remote_connections.rs`, `remote_servers.rs`; title_bar — stubbed `render_remote_project_connection`.

Kept: `telemetry` + `telemetry_events` (too many callsites; events become no-ops if `init()` not called), `crashes` (crash reporting infra, minimal deps), `context_server` (MCP protocol, no AI deps, used by `project`).

### Phase 4 — Keymap Cleanup ✅ DONE

Removed all keybindings referencing deleted crate actions from all three platform keymaps (`default-macos.json`, `default-linux.json`, `default-windows.json`). ~30 entire context sections removed per file, plus individual bindings from mixed sections.

### Phase 5 — Title Bar Fix ✅ DONE

Fixed collaborator list stub in `title_bar/collab.rs` — the empty zero-width div broke `justify_between` layout, causing macOS traffic lights to overlap content. Made the stub a flex spacer (`flex_1().w_full()`).

### Actual Impact

- **~72 crate directories deleted** across all phases
- `cargo check` passes cleanly (warnings only)
- All three platform keymaps cleaned
- App launches with: editor, themes, git UI, terminal, project panel, PR panel, outline panel, search, file finder, extensions, settings, diagnostics, markdown preview

---

## Part 2: New Crates

| Crate | Purpose |
|---|---|
| `github_api` | Typed GitHub REST API client — PRs, comments, reviews, checks |
| `pr_panel` | Left dock panel listing open PRs for the repo |
| `pr_detail` | Workspace tab item rendering full PR info (body, checks, timeline) |
| `review_session` | Shared state for an active review (PR data, comments, sem diff, tour) |
| `review_tour` | Right dock panel — AI-generated guided walkthrough of PR changes |
| `review_llm` | Minimal single-provider LLM client for tour generation |
| `sem_diff` | Wrapper around `sem-core` for semantic entity-level diffing |

---

## Part 3: Feature Design

### Feature 1 — PR List Panel (Left Sidebar)

**Goal**: Show open PRs for the current repo in a left dock panel.

**How it works**:
1. On workspace open, read git remote URL → extract `owner/repo` (existing logic in `git/src/remote.rs`)
2. Authenticate via `GITHUB_TOKEN` env var (existing pattern in `http_client/src/github.rs`)
3. Fetch `GET /repos/{owner}/{repo}/pulls?state=open` via `github_api` crate
4. Render as a scrollable list: PR number, title, author avatar, labels, review status
5. Refresh on timer (configurable) or manual refresh button
6. Filter/sort controls: by author, label, review status, date

**Implementation pattern**: Follows `crates/project_panel/` exactly — implements `Panel`, `Render`, `EventEmitter<PanelEvent>`, `Focusable`. Activation priority 1 (after project panel at 0).

**Key types**:
```rust
struct PrPanel {
    pull_requests: Vec<PullRequest>,
    selected_index: Option<usize>,
    loading: bool,
    filter: PrFilter,
    github_client: Arc<GitHubApiClient>,
}

struct PullRequest {
    number: u64,
    title: String,
    author: GitHubUser,
    head_ref: String,
    base_ref: String,
    labels: Vec<Label>,
    review_status: ReviewStatus, // Approved, ChangesRequested, Pending
    created_at: DateTime<Utc>,
    body: String,
    additions: u32,
    deletions: u32,
    changed_files: u32,
}
```

---

### Feature 2 — PR Detail View

**Goal**: Clicking a PR opens a tab showing the full PR info like the GitHub PR page.

**How it works**:
1. PR panel click emits event → workspace opens a `PrDetailView` tab
2. `PrDetailView` implements the `Item` trait (workspace tab system)
3. Fetches full PR data, review comments, check runs, and timeline events
4. Renders as a scrollable view with sections:
   - Header: title, number, state badge, author
   - Body: rendered as markdown (reuse `crates/markdown/`)
   - Labels, assignees, reviewers
   - CI/check status with pass/fail indicators
   - File change summary (N files, +A/-D lines)
   - Comment/review thread timeline
5. "Review this PR" button at the top triggers checkout (Feature 3)

**Reference**: `crates/git_ui/src/commit_view.rs` — renders commit details with markdown, author info, avatars. Very close to what we need.

**GitHub API endpoints**:
- `GET /repos/{owner}/{repo}/pulls/{number}` — full PR data
- `GET /repos/{owner}/{repo}/pulls/{number}/reviews` — reviews
- `GET /repos/{owner}/{repo}/pulls/{number}/comments` — inline comments
- `GET /repos/{owner}/{repo}/issues/{number}/comments` — conversation comments
- `GET /repos/{owner}/{repo}/commits/{sha}/check-runs` — CI status

---

### Feature 3 — Checkout + Review Mode

**Goal**: One button to check out the PR branch and enter review mode.

**How it works**:
1. "Review" button in PR detail view triggers:
   - `jj git fetch` then `jj new {remote_bookmark}` (respecting user's jj preference)
   - Fallback: `git fetch origin pull/{number}/head:pr-{number} && git checkout pr-{number}`
2. After checkout completes:
   - Refresh worktree to detect new/changed files
   - Create a `ReviewSession` global entity storing PR metadata + state
   - Open `ProjectDiff` view (existing in `git_ui`) with `DiffType::MergeBase { base_ref }` comparing PR base to head
   - Open AI Tour panel (Feature 4) on the right dock
   - Show "Reviewing PR #N" indicator in the title bar
3. "End Review" button tears down session, optionally switches back to previous branch

**Review session state** (global entity via `App`):
```rust
struct ReviewSession {
    pull_request: PullRequest,
    base_ref: String,
    head_ref: String,
    github_comments: Vec<GitHubReviewComment>,
    local_comments: Vec<LocalReviewComment>,
    sem_diff: Option<SemDiffResult>,
    tour: Option<ReviewTour>,
    diff_mode: DiffMode, // Git | Semantic
}

enum DiffMode {
    Git,       // Standard line-based diff
    Semantic,  // sem entity-level diff
}
```

---

### Feature 4 — AI Tour Panel (Right Sidebar)

**Goal**: An AI-generated guided walkthrough of the PR changes that helps reviewers understand what changed and why.

**How it works**:
1. On review session start, compute semantic diff via `sem-core` (Feature 6)
2. Send sem output + file context to an LLM with a structured prompt:
   - "Here are the semantic changes in this PR. Create a tour that walks a reviewer through the changes in a logical order. Group related changes together. For each step, explain what changed and why it matters."
3. Parse LLM response into `TourStep` list
4. Render as a step-by-step panel in the right dock

**Tour structure**:
```rust
struct ReviewTour {
    steps: Vec<TourStep>,
    current_step: usize,
    generating: bool,
}

struct TourStep {
    title: String,                          // "Added rate limiting to API handler"
    explanation: String,                    // AI-generated markdown explanation
    file_ranges: Vec<(PathBuf, Range<u32>)>, // Code locations to highlight
    entity_changes: Vec<SemEntityChange>,   // Semantic entities involved
    change_type: ChangeCategory,            // Addition, Modification, Refactor, etc.
}
```

**Panel UI**:
- Numbered step list in the panel
- Click a step → editor navigates to the relevant file/range and highlights
- "Next" / "Previous" buttons (also keyboard shortcuts)
- Each step shows its markdown explanation
- Expand/collapse for details
- "Regenerate" button to re-run the tour

**LLM integration** (`review_llm` crate):
- Minimal: one provider, one API call pattern
- Settings: `review_tool.llm_provider` (anthropic/openai), `review_tool.api_key`, `review_tool.model`
- Streaming response into the panel as it generates

**Navigation**: Clicking a tour step dispatches an action that:
1. Opens the file via `workspace.open_path()`
2. Scrolls to the range via `editor.scroll_to_anchor()`
3. Highlights changed lines via `editor.highlight_ranges()`

---

### Feature 5 — Inline PR Comments

**Goal**: See existing GitHub PR comments inline in the editor and post new ones.

**Reading comments (GitHub → Editor)**:
1. On review session start, fetch all PR review comments from GitHub API
2. Each comment has `path`, `line`, `side`, `body` — map to buffer `Anchor` positions using the diff's file/line mapping
3. Render as `CustomBlock` entries via the editor's `BlockMap` (existing in `editor/src/display_map/block_map.rs`)
4. Each block shows: author avatar, timestamp, markdown body, reply count
5. Threaded replies shown nested under parent comment
6. Refresh on interval or manual trigger

**Writing comments (Editor → GitHub)**:
1. User clicks "Comment" button on a diff hunk (extend existing `render_diff_review_button()` in editor)
2. Opens inline editor overlay (extend existing `DiffReviewOverlay` system in `editor/src/editor.rs`)
3. On submit:
   - `POST /repos/{owner}/{repo}/pulls/{number}/comments` with `path`, `line`, `body`, `commit_id`, `side`
   - Optimistically render in editor
   - Update on API confirmation
4. Support "Start Review" / "Submit Review" workflow (batch comments into a review)

**Existing code to extend**:
- `StoredReviewComment` in `editor/src/editor.rs` — currently local-only, extend to sync with GitHub
- `DiffReviewOverlay` — the inline comment editor UI already exists
- `EditorEvent::ReviewCommentsChanged` — event system already wired
- `render_diff_review_overlay()` — rendering pipeline exists

The main work is bridging the existing local comment system to GitHub's API.

---

### Feature 6 — Semantic Diff Toggle (sem)

**Goal**: Toggle between git's line-based diff and sem's entity-level diff. Always use sem for the AI tour.

**sem integration** (`sem_diff` crate):
- Add `sem-core` as a Rust dependency (it's published as a library crate)
- Wrap its API to produce `SemDiffResult`:
  ```rust
  struct SemDiffResult {
      entities: Vec<SemEntityChange>,
  }

  struct SemEntityChange {
      name: String,              // "handle_request"
      kind: EntityKind,          // Function, Method, Class, Struct, etc.
      status: EntityStatus,      // Added, Modified, Deleted, Renamed, Moved
      file_path: PathBuf,
      old_range: Option<Range<u32>>,
      new_range: Option<Range<u32>>,
      similarity: Option<f64>,   // For renames: similarity score
  }
  ```
- Fallback: if library integration is difficult, shell out to `sem diff --format json` and parse the output

**Toggle UI**:
- Add a toggle button in the `ProjectDiff` toolbar: `[Git Diff] [Semantic Diff]`
- Also available in individual file diff view headers
- Keyboard shortcut to toggle

**Semantic diff rendering**:
- Group hunks by entity instead of by contiguous line ranges
- Each entity gets a collapsible section header: `fn handle_request (Modified)`
- Inside: only substantive changes (sem filters cosmetic/whitespace noise)
- Use existing `CustomBlock` system for entity headers
- Color-coded by status: green (added), yellow (modified), red (deleted), blue (renamed/moved)

**AI tour integration**:
- Tour generation (Feature 4) always uses sem output regardless of toggle state
- Sem's entity-level understanding gives the LLM structured signal about what changed
- The JSON output from sem becomes the primary input to the tour prompt

---

## Part 4: Implementation Checklist

### Phase 0 — Prune Codebase ✅ DONE

- [x] **Phase 1 removals** — collab, vim, debugger, REPL, previews (~26 crates)
  - [x] Deleted crate directories, removed from Cargo.toml members/deps
  - [x] Removed init() calls, imports, panel registrations from main.rs/zed.rs
  - [x] Fixed kept crates: title_bar, activity_indicator, notifications, file_finder, recent_projects
  - [x] Build verified: `cargo check` passes
  - [x] Committed: `927d87c0`
- [x] **Phase 2 removals** — AI/LLM, agent, copilot (~35 crates)
  - [x] Deleted all AI/LLM/agent crate directories
  - [x] Fixed kept crates: git_ui, settings_ui, language_tools, terminal_view, remote_server
  - [x] Removed PromptBuilder from initialize_workspace, AgentSettings from quick_action_bar
  - [x] Build verified: `cargo check` passes
  - [x] Committed: `fcbe5144`
- [x] **Phase 3 removals** — cloud, remote, audio (~11 crates)
  - [x] Deleted all cloud/remote/audio crate directories
  - [x] Fixed client crate: moved Plan/AuthenticatedUser types locally, stubbed cloud client
  - [x] Fixed project crate: removed Project::remote(), all remote_client branches
  - [x] Fixed workspace crate: defined RemoteConnectionOptions locally in persistence
  - [x] Fixed extension crate: defined ExtensionProvides locally
  - [x] Fixed title_bar, git_ui, recent_projects, settings_ui, editor, miniprofiler_ui
  - [x] Gutted remote_debug.rs, reliability.rs crash reporting
  - [x] Build verified: `cargo check` passes
  - [x] Committed: `598d13f3`
- [x] **Phase 4** — Cleaned all platform keymaps of deleted action references
  - [x] Committed: `fd667aa5`
- [ ] Rename binary/branding (app name, bundle ID, icons)
- [ ] Verify full `cargo run` launch of pruned app

### Phase 1 — GitHub API + PR List Panel ✅ DONE

- [x] Create `crates/github_api/` crate
  - [x] GitHub REST API client with typed endpoints
  - [x] Auth via `GITHUB_TOKEN` env var, with `gh auth token` CLI fallback
  - [x] PR list endpoint: `GET /repos/{owner}/{repo}/pulls`
  - [x] PR detail endpoint: `GET /repos/{owner}/{repo}/pulls/{number}`
  - [x] PR comments endpoint: `GET /repos/{owner}/{repo}/pulls/{number}/comments`
  - [x] PR reviews endpoint: `GET /repos/{owner}/{repo}/pulls/{number}/reviews`
  - [x] Check runs endpoint: `GET /repos/{owner}/{repo}/commits/{sha}/check-runs`
  - [x] Issue comments endpoint: `GET /repos/{owner}/{repo}/issues/{number}/comments`
  - [x] Post comment endpoint: `POST /repos/{owner}/{repo}/pulls/{number}/comments`
  - [x] Submit review endpoint: `POST /repos/{owner}/{repo}/pulls/{number}/reviews`
  - [ ] Rate limiting / pagination support
  - [x] Error handling (auth failures, network errors, rate limits)
  - [x] Unit tests (repo URL parsing, review status summary)
- [x] Create `crates/pr_panel/` crate
  - [x] Implement `Panel` trait (position: Left, priority: 1)
  - [x] Implement `Render` with PR list UI
  - [x] Implement `Focusable` + `EventEmitter<PanelEvent>`
  - [x] Auto-detect owner/repo from git remote (via GitStore)
  - [x] Fetch + display open PRs on panel activate (page size 30)
  - [x] PR list items: number, title, author avatar, labels, review status, age
  - [x] Click to select + lazy-load review status per PR on click
  - [x] Refresh button + auto-refresh timer
  - [x] Search filter: type to filter PRs by title, number, or author
  - [x] Sort toggle: cycle through Recently Updated / Newest / Oldest
  - [x] Keyboard navigation: arrow keys to select, enter to open, escape to clear search
  - [x] Loading/error states
  - [x] Empty state when no PRs
  - [x] Register panel in `crates/zed/src/main.rs` initialization
  - [x] Add settings: `pr_panel.auto_refresh_interval`, `pr_panel.default_width`, `pr_panel.dock`, `pr_panel.button`
  - [x] Panel serialization (width persistence via KeyValueStore)

### Phase 2 — PR Detail View + Checkout ✅ DONE (core)

- [x] Create `crates/pr_detail/` crate
  - [x] Implement `Item` trait for workspace tab
  - [x] Fetch full PR data on open (reviews, issue comments, review comments, check runs — concurrent)
  - [x] Fetch full PR detail (additions/deletions/changed_files) via single-PR endpoint
  - [x] Render PR header: title, number, state badge (open/closed/merged), draft, review status, author, branch info
  - [x] Render PR body as markdown (use `crates/markdown/`) with correct UI text sizing
  - [x] Render labels section
  - [x] Render reviewers section — deduplicated by user ID, latest review per user, with review state icons
  - [x] Render CI/check status with pass/fail/pending indicators and summary, in card layout
  - [x] Render file change summary: N files changed, +A -D lines (from full PR detail endpoint)
  - [x] Render comment/review timeline — each comment in its own card with avatar, timestamp, border, surface background
  - [x] GitHub emoji shortcode replacement (`:warning:` → ⚠️, etc.) via `emojis` crate for PR body and comments
  - [x] Tab shows PR icon + `#number title`, tooltip shows full PR info
  - [x] "Review this PR" button
  - [x] Register as openable item in workspace (init in main.rs, click-to-open from PR panel)
- [x] Create `crates/review_session/` crate
  - [x] `ActiveReview` global state (lightweight — tracks PR number, title, repo name)
  - [x] `ActiveReview` tracks previous branch and working dir for restoration
  - [x] `ActiveReview` stores review comments, GitHub client, repo info
  - [x] `ActiveReview.base_ref` tracks PR base branch (e.g. "main") for merge-base diff computation
  - [x] `CommentThread` type with thread grouping by `in_reply_to_id`
  - [x] Helper methods: `comment_threads_for_path`, `commented_file_paths`, `thread_count`
  - [ ] Full `ReviewSession` entity with diff mode, tour state
  - [ ] Emit events on session start/end/update
  - [x] `EndReview` action clears global state, switches back to previous branch, and clears diff base override
  - [x] Title bar "End Review" button dispatches action
- [x] Implement checkout flow (basic)
  - [x] `git fetch origin pull/{n}/head:pr-{n} <base_ref>` + `git checkout pr-{n}` (fetches both PR head and base branch in one round-trip)
  - [x] Show progress indicator during fetch/checkout (button label changes)
  - [x] Pre-checkout dirty worktree check with clear error message
  - [x] Force-update refspec (+prefix) for re-fetching force-pushed PRs
  - [x] Previous branch captured and restored on end review
  - [x] Error display for network/fetch/checkout failures
  - [x] After checkout: open `ProjectDiff` via `BranchDiff` action
  - [x] Show "Reviewing PR #N" in title bar (via `ActiveReview` global)
  - [x] Skip fetch+checkout when already on the PR branch (e.g. after app restart) — detects `pr-{n}` branch and goes straight to review session setup
  - [x] Open AI Tour panel on review start (tour auto-generates from sem diff + LLM)

### Phase 3 — Inline Comments (Read Path) ✅ DONE (core)

- [x] Fetch review comments from GitHub during PR checkout
  - [x] Background fetch via `cx.background_spawn()` to avoid blocking UI
  - [x] Review session set up immediately with empty comments; comments injected when ready
  - [x] `ProjectDiff` observes `ActiveReview` global changes to pick up late-arriving comments
- [x] Create `crates/git_ui/src/inline_comments.rs` for GitHub comment display
  - [x] Map GitHub comment `(path, line)` to buffer `Anchor` positions via multi-buffer excerpt lookup
  - [x] Create comment thread rendering: avatar, author, timestamp, body text
  - [x] Insert as `CustomBlock` via `BlockMap` with `BlockPlacement::Below`
  - [x] Thread support: nest replies under root comment with indented separator
  - [x] Outdated comment detection and visual indicator (auto-collapsed on load)
  - [x] Style: surface background, border, rounded, distinct from code
  - [x] Two-phase collect/insert API to avoid borrow conflicts with editor
  - [x] Automatic refresh: re-inject comments after each diff refresh
  - [x] Deferred injection via `cx.defer()` to avoid stale-anchor panics during excerpt rebuilds
- [x] Extend inline comment display
  - [ ] Distinguish resolved vs unresolved comment threads
  - [ ] "Resolve" / "Unresolve" button on threads
  - [x] Collapse/expand individual threads (clickable header with disclosure triangle)
  - [ ] Comment count indicator in file tab or gutter
  - [x] Render comment body as markdown (using `MarkdownElement` with `Entity<Markdown>` per comment)
  - [x] GitHub emoji shortcode replacement (`:warning:` → ⚠️) via `emojis` crate

### Phase 4 — Semantic Diff (sem) ✅ DONE (core)

- [x] Create `crates/sem_diff/` crate
  - [x] Vendored `sem-core` v0.3.12 at `vendor/sem-core/` with upstreamable `git` feature flag (made `git2` optional to avoid `links` conflict with Zed's own `git2`)
  - [x] Added `start_line`/`end_line` fields to `SemanticChange` in vendored sem-core (upstreamable)
  - [x] `compute_diff()` API: takes `&[FileChange]` → `SemDiffResult`
  - [x] `SemEntityChange` type: name, kind, status, file path, start/end lines, structural_change flag
  - [x] Convenience builders: `file_change_modified()`, `file_change_added()`, `file_change_deleted()`
  - [x] Re-exports `FileChange` and `FileStatus` from sem-core
  - [x] `summary()` for short status counts; `grouped_changes()` for breakdown by status + kind
  - [x] Compute semantic diff for all changed files in a PR (via `git merge-base` + `git diff --name-status` + `git show`)
  - [x] Uses merge-base comparison (not raw ref diff) to match the diff view's scope
  - [x] Cache results per review session (stored on `ProjectDiff.sem_diff_result`)
  - [x] Runs on background thread; triggered on-demand when user toggles to Semantic mode
- [x] Integrate into diff views
  - [x] Add `DiffMode` toggle button to `BranchDiffToolbar` (only shown during active review)
  - [x] Toggle button shows "Git Diff" / "Semantic Diff" with accent tint when semantic is active
  - [x] "Computing..." indicator while semantic diff runs in background
  - [x] Entity summary label in toolbar (e.g., "6 added, 11 modified, 4 deleted")
  - [x] Clickable summary opens dropdown with colored grouped breakdown by status and entity kind
  - [x] Keyboard shortcut: `cmd-shift-d` (macOS), `ctrl-alt-d` (Linux)
  - [x] Entity header blocks: `fn name (Status)` with color-coded icons (green/yellow/red/blue)
  - [x] Entity headers inserted as `CustomBlock` above file excerpts in multibuffer (deferred via `cx.defer_in` to avoid stale-anchor panics)
  - [x] `DiffHunkStatusKind::Renamed` added to diff renderer — renamed/moved entity lines render with `version_control_renamed` (yellow) color
  - [x] `Editor.semantic_renamed_rows` set populated from sem diff entity line ranges; renderer overrides hunk status for matching rows
  - [x] Wired through all rendering paths: `element.rs` (4 match sites), `split.rs`, test helpers
  - [ ] Add toggle to individual file diff view headers
  - [ ] Semantic mode rendering: group by entity, collapsible sections
  - [ ] Filter cosmetic-only changes in semantic mode
  - [ ] Settings: `review_tool.default_diff_mode`

### Phase 5 — AI Tour Panel ✅ DONE (core)

- [x] Create `crates/review_llm/` crate
  - [x] Minimal LLM client: single-provider HTTP calls (Anthropic Claude Messages API)
  - [x] Tour prompt builder from PR metadata + sem diff entities + full unified git diff
  - [x] Explicit "Changed Files" list in prompt with CRITICAL instruction to use exact paths
  - [x] JSON response parsing with markdown fence stripping
  - [x] Post-processing path validation: snaps hallucinated LLM paths to real changed files via filename match, stem match (catches .go→.rs), longest suffix, directory overlap
  - [x] Auth via OS keychain (`https://api.anthropic.com`) with `ANTHROPIC_API_KEY` env var fallback
  - [x] Structured Anthropic API error parsing (shows actual error message, not raw JSON)
  - [x] Unit tests (7 tests: JSON extraction, prompt building, step parsing, path fixup)
  - [ ] Support OpenAI API as alternative provider
  - [ ] Streaming response support (currently waits for full response)
  - [ ] Settings: `review_tool.llm_provider`, `review_tool.api_key`, `review_tool.model`
- [x] Create `crates/review_tour/` crate
  - [x] Implement `Panel` trait (position: Right, priority: 2)
  - [x] Implement `PanelHeader` trait
  - [x] On review session start:
    - [x] Compute sem diff AND unified git diff via git commands on background thread
    - [x] Build prompt with sem output + git diff + PR title + exact file list
    - [x] Send to Anthropic API → parse into `TourStep` list with path validation
  - [x] Diff computed against `origin/<base_ref>` merge-base (not HEAD, which would be empty after checkout)
  - [x] Tour step UI: numbered list with step number badge, title, file path
  - [x] Click step → navigate editor to file at line via `open_abs_path` + `go_to_singleton_buffer_point`
  - [x] "Next" / "Previous" navigation buttons with arrow icons
  - [x] Keyboard shortcuts: `cmd-]`/`cmd-[` (macOS), `ctrl-]`/`ctrl-[` (Linux) in panel context
  - [x] `ctrl-shift-t` to toggle panel focus (macOS + Linux)
  - [x] Markdown rendering for current step's explanation via `MarkdownElement`
  - [x] Loading states: "Computing semantic diff..." and "Generating tour..."
  - [x] "Regenerate Tour" button
  - [x] Error state with retry button if LLM call fails
  - [x] "API Key Required" state when `ANTHROPIC_API_KEY` not set and no keychain key found
  - [x] Panel icon (`Sparkle`) only appears during active review
  - [x] Icon label shows step progress (e.g., "3/7") or "..." while generating
  - [x] Register panel in `zed.rs::initialize_panels()` and `main.rs` init
  - [x] Observes `ActiveReview` global: generates tour on review start, clears on end

### Phase 6 — Inline Comments (Write Path) ✅ DONE (core)

- [x] Enable review comment gutter button for PR reviews
  - [x] Removed `DiffReviewFeatureFlag` gate (was disabled for all users)
  - [x] Removed `DisableAiSettings` AI-disabled check (irrelevant for PR review comments)
  - [x] Review comment plus-icon now appears on gutter hover whenever `show_diff_review_button` is set
- [x] Extend inline comment system for posting to GitHub
  - [x] "Add Comment" via existing `DiffReviewOverlay` (local comments stored per-hunk)
  - [x] "Reply" button on existing comment threads (inline editor within block)
  - [x] Reply POST to GitHub API with `in_reply_to` for thread replies
  - [x] `CreateReviewComment` extended with `in_reply_to` field + `skip_serializing_if` for optional fields
  - [x] Optimistic local rendering: reply editor cleared immediately, ActiveReview updated on API response
  - [x] "Submit Review" toolbar button: batch-submits all local review comments to GitHub as a PR review
  - [x] `SubmitReviewToGitHub` action converts stored comments to GitHub format (path, line, commit_id, side)
  - [x] `ActiveReview.head_sha` tracks commit SHA for comment positioning
  - [x] Error handling: toast notifications on submit success/failure
  - [ ] Edit/delete own comments
  - [x] Sync indicator: "Submitting..." state on button, disabled during submission, prevents double-submit
  - [x] "Approve" / "Request Changes" review verdict options with split-button dropdown and tinted styling

### Phase 6.5 — Review Status Panel ✅ DONE

- [x] Create `crates/git_ui/src/review_status_panel.rs`
  - [x] Implement `Panel` trait (position follows GitPanel settings, priority 3)
  - [x] Panel icon (`ListTodo`) only appears during active review (`ActiveReview` global)
  - [x] Dedicated `WeakEntity<ProjectDiff>` binding — panel stores a direct reference to the review's diff view
  - [x] Auto-binds to the merge-base `ProjectDiff` via `try_bind_project_diff()`, subscribes with `cx.observe()` for content updates
  - [x] Lazy binding on render: if the ProjectDiff was created asynchronously after review start, picks it up on next frame
  - [x] `ensure_project_diff()`: if no diff view exists when user clicks a file, dispatches `BranchDiff` action to create one
  - [x] True file tree: trie-based tree built from path components, not flat directory grouping
  - [x] Single-child directory chain compaction (e.g. `src/cmd/rtcli` collapses into one node via `compact_chain()`)
  - [x] Depth-based indentation (`TREE_INDENT` = 16px per level)
  - [x] Directory rows: disclosure triangle, checkbox, folder icon, label, reviewed/total count
  - [x] Directory checkbox: checks/unchecks all descendant files, folds/unfolds them in the diff
  - [x] Directory checkbox indeterminate state when partially reviewed
  - [x] Directories collapse/expand on click
  - [x] All-reviewed directories rendered at 50% opacity with green count badge
  - [x] File rows: disclosure triangle (for sem entities), checkbox, file type icon, file name
  - [x] File type icons via `FileIcons::get_icon()` with `Icon::from_path()`, fallback to `IconName::File`
  - [x] Clicking a file row navigates to it in the diff (deferred via `cx.defer_in` to avoid editor drag-state panic)
  - [x] Checkbox wrapped in `.occlude()` div to prevent click propagation to row navigation handler
  - [x] Checkbox per file: marks file as "reviewed", folds it in ProjectDiff via `fold_buffer`
  - [x] Unchecking unfolds via `unfold_buffer`
  - [x] Disclosure triangle per file: expands to show semantic entity changes from `SemDiffResult`
  - [x] Entity list shows name, kind, and status with color-coded dot (green=added, yellow=modified, red=deleted)
  - [x] Progress header: "PR #N" label with reviewed/total count and progress bar
  - [x] Progress bar color: yellow while in progress, green when all reviewed
  - [x] Reviewed files rendered at 50% opacity
  - [x] Empty states: "No active review" and "No changed files"
- [x] Added public accessors on `ProjectDiff`: `multibuffer()`, `sem_diff_result()`, `move_to_path_key()`
- [x] Registered panel in `git_ui::init()` and `zed.rs::initialize_panels()`
- [x] Keyboard shortcut: `ctrl+shift+v` (macOS + Linux)
- [x] Removed `GitPanel` from dock — no longer loaded as a panel, replaced by ReviewStatusPanel
  - [x] Removed `GitPanel::load()` from `zed.rs::initialize_panels()`
  - [x] Removed `git_panel::register()` call from `git_ui::init()`
  - [x] Removed all git-panel-dependent action handlers (fetch, push, pull, stash, stage, commit, clone, etc.)
  - [x] Removed `RenameBranchModal`, `GitCloneModal`, `render_remote_button`, `remote_button` module from `git_ui.rs`
  - [x] Stubbed `render_remote_button` to `None` (git_panel.rs still imports it for compilation)
  - [x] Kept `git_panel.rs` module — `ProjectDiff` depends on `GitPanelAddon`, `GitStatusEntry`, `GitPanelSettings`
  - [x] Removed `ctrl+shift+g` git panel keybinding from macOS + Linux keymaps
- [ ] Persist reviewed state across diff refreshes (currently resets on refresh)
- [ ] Comment count badge per file
- [ ] Custom tab color/indicator for the review's ProjectDiff tab

### Phase 7 — Polish

- [x] Keyboard shortcuts (partial)
  - [x] `ctrl+shift+r` → toggle PR panel focus (macOS + Linux keymaps)
  - [x] `ctrl+shift+v` → toggle review status panel focus (macOS + Linux keymaps)
  - [x] `cmd+shift+d` → toggle diff mode (macOS), `ctrl+alt+d` (Linux)
  - [x] `ctrl+shift+t` → toggle AI tour panel focus (macOS + Linux keymaps)
  - [x] `cmd+]` / `cmd+[` → next/previous tour step (macOS), `ctrl+]` / `ctrl+[` (Linux)
  - [ ] `cmd+shift+c` → add inline comment at cursor
- [x] API Key Settings UI
  - [x] Implemented provider setup page in `settings_ui/pages/edit_prediction_provider_setup.rs`
  - [x] `ApiKeyTracker` entity tracks keychain/env-var credential status asynchronously via `use_keyed_state`
  - [x] Shows Anthropic section: icon, description, API key input or "configured" card
  - [x] Four states: Loading, FromEnvVar (disabled reset), Configured (with reset), NotConfigured (input field)
  - [x] Writes to OS keychain at `https://api.anthropic.com` with username `"Bearer"` (compatible with Zed's standard credential storage)
  - [x] Reset button deletes keychain entry
  - [x] Uses existing `SettingsInputField` and `ConfiguredApiCard` components
  - [x] Page renamed from "Configure Providers" to "Configure API Keys" with review-tool-specific description
- [ ] Settings schema
  - [ ] `review_tool.auto_refresh_interval` (seconds)
  - [ ] `review_tool.default_diff_mode` (git/semantic)
  - [ ] `review_tool.llm_provider` (anthropic/openai)
  - [ ] `review_tool.llm_model`
  - [ ] `review_tool.tour_auto_generate` (bool)
- [x] Individual file diff views during review
  - [x] `GitStore.review_diff_base_ref` field: when set, `open_uncommitted_diff` diffs against the merge-base ref (e.g. `origin/main`) instead of HEAD
  - [x] `GitRepository::load_text_at_ref(path, ref)` trait method added to git backend (resolves ref to commit tree, loads blob)
  - [x] Implemented in `RealGitRepository` via libgit2 and stubbed in `FakeGitRepository`
  - [x] `set_review_diff_base_ref()` on GitStore clears cached diffs for recomputation
  - [x] `pr_detail::start_checkout` sets `review_diff_base_ref` to `origin/<base_branch>` when starting a review
  - [x] `pr_detail::end_review` clears `review_diff_base_ref` to restore normal HEAD diffs
  - [x] Individual file editors auto-expand all diff hunks during review (full inline diff view, not just gutter bars) via `set_expand_all_diff_hunks` in `update_uncommitted_diff_for_buffer`
  - [x] Inline PR review comments injected into individual file editors via `BufferDiffChanged` subscription in `git_ui::init`
  - [x] Review comment "+" gutter button enabled on all editors during active review via `set_show_diff_review_button(true)`
  - [x] Comments injected using existing `InlineCommentBlocks::collect/insert` API (same as ProjectDiff)
- [x] Title bar integration: show "Reviewing PR #N" with end review button
- [ ] Status bar: review session indicator with quick actions
- [ ] Notification when new comments arrive on active PR
- [ ] Handle PR state changes (merged, closed) during review
- [ ] Workspace serialization: restore review session on reopen
- [ ] Error states and empty states throughout
- [x] Performance: lazy-load review status on click, reduced page size
- [x] Performance: debounced `ProjectDiff` refresh — at most one refresh task in flight at a time, preventing overlapping buffer reload storms during branch checkout
- [x] Fix: `BlockMap::sync` subtraction overflow panic — entity header injection deferred via `cx.defer_in` with empty-buffer guard to avoid stale anchors during excerpt rebuilds
- [x] Fix: Tour generation empty diff — was using `merge-base HEAD HEAD` (same commit) after checkout; fixed to use `merge-base HEAD origin/<base_ref>`
- [x] Fix: Re-review after app restart — skip fetch+checkout when already on `pr-N` branch, go straight to review session
- [x] Tests for GitHub API client (4 tests)
- [x] Tests for LLM tour generation (7 tests: parsing, path fixup, prompt building)
- [ ] Tests for PR panel
- [ ] Tests for review session lifecycle
- [ ] Tests for comment sync
- [x] Markdown HTML rendering: `<b>`, `<strong>`, `<i>`, `<em>`, `<del>`, `<s>`, `<a href>`, `<br>`, `<img>` inline tags
- [x] Markdown HTML block rendering: strip tags from block-level HTML for readable text
- [x] Markdown `<details>/<summary>` collapsible blocks with interactive disclosure triangle and toggle state
- [x] Markdown `<img>` tags rendered as clickable alt-text links to image URL
- [x] Markdown heading bold styling via `style.heading` on `MarkdownStyle`
- [x] Generalized `extract_html_attribute(tag, attr)` helper for HTML attribute parsing
- [x] Fix: `fold_buffers` panic when selections reference removed excerpts (`selections_collection.rs`)
  - [x] `remove_selections_from_buffer` now filters out unresolvable selections instead of keeping them
  - [x] Prevents "disjoint selection start is not resolvable" assertion failure during branch switch
