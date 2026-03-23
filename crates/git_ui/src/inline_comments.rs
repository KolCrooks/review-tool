use chrono::{DateTime, Utc};
use collections::HashSet;
use editor::{
    display_map::{BlockPlacement, BlockProperties, BlockStyle, CustomBlockId, RenderBlock},
    Editor,
};
use github_api::{CreateReviewComment, ReviewComment};
use gpui::{
    AnyElement, App, Entity, FontWeight, IntoElement, ParentElement, SharedString, Styled,
    TextStyleRefinement, Window,
};
use language::{LanguageRegistry, Point};
use markdown::{Markdown, MarkdownElement, MarkdownFont, MarkdownStyle};
use multi_buffer::MultiBuffer;
use review_session::{ActiveReview, CommentThread};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use theme::ActiveTheme;
use ui::prelude::*;
use ui::{Avatar, Button, ButtonStyle, Icon, IconName, IconSize, Label, LabelCommon, LabelSize};

/// A resolved comment thread with its anchor position in the multi-buffer.
pub struct ResolvedCommentBlock {
    pub anchor: multi_buffer::Anchor,
    pub thread: CommentThread,
}

/// Tracks injected comment block IDs so they can be removed on refresh.
pub struct InlineCommentBlocks {
    block_ids: Vec<CustomBlockId>,
}

impl InlineCommentBlocks {
    pub fn new() -> Self {
        Self {
            block_ids: Vec::new(),
        }
    }

    /// Remove all previously injected comment blocks from the editor.
    pub fn clear(&mut self, editor: &mut Editor, cx: &mut gpui::Context<Editor>) {
        if !self.block_ids.is_empty() {
            let block_ids =
                std::mem::take(&mut self.block_ids).into_iter().collect::<HashSet<_>>();
            editor.remove_blocks(block_ids, None, cx);
        }
    }

    /// Collect pending comment blocks from the multibuffer. This only requires
    /// read access, so it can be called before entering a mutable editor context.
    pub fn collect(multibuffer: &MultiBuffer, cx: &App) -> Vec<ResolvedCommentBlock> {
        let Some(review) = ActiveReview::get(cx) else {
            return Vec::new();
        };

        if review.review_comments.is_empty() {
            return Vec::new();
        }

        struct PendingThread {
            excerpt_ids: Vec<multi_buffer::ExcerptId>,
            thread: CommentThread,
            line: u32,
        }

        let mut pending: Vec<PendingThread> = Vec::new();

        for path_key in multibuffer.paths() {
            let path_str = path_key.path.as_unix_str();
            let threads = review.comment_threads_for_path(path_str);
            if threads.is_empty() {
                continue;
            }

            let excerpt_ids: Vec<_> = multibuffer.excerpts_for_path(path_key).collect();
            if excerpt_ids.is_empty() {
                continue;
            }

            for thread in threads {
                if let Some(line) = thread.line() {
                    pending.push(PendingThread {
                        excerpt_ids: excerpt_ids.clone(),
                        thread,
                        line,
                    });
                }
            }
        }

        if pending.is_empty() {
            return Vec::new();
        }

        let snapshot = multibuffer.read(cx);
        let mut result = Vec::new();

        for item in pending {
            let row = item.line.saturating_sub(1);
            let point = Point::new(row, 0);

            let anchor = item.excerpt_ids.iter().find_map(|&excerpt_id| {
                let buffer = snapshot.buffer_for_excerpt(excerpt_id)?;
                let text_anchor = buffer.anchor_after(point);
                snapshot.anchor_in_excerpt(excerpt_id, text_anchor)
            });

            if let Some(anchor) = anchor {
                result.push(ResolvedCommentBlock {
                    anchor,
                    thread: item.thread,
                });
            }
        }

        result
    }

    /// Insert previously collected comment blocks into the editor.
    pub fn insert(
        &mut self,
        editor: &mut Editor,
        resolved_blocks: Vec<ResolvedCommentBlock>,
        language_registry: Option<Arc<LanguageRegistry>>,
        window: &mut Window,
        cx: &mut gpui::Context<Editor>,
    ) -> usize {
        self.clear(editor, cx);

        if resolved_blocks.is_empty() {
            return 0;
        }

        let mut blocks: Vec<BlockProperties<multi_buffer::Anchor>> = Vec::new();

        for item in &resolved_blocks {
            let thread_height = estimate_thread_height(&item.thread);
            let thread = Arc::new(item.thread.clone());
            let collapsed = Arc::new(AtomicBool::new(thread.is_outdated()));
            let replying = Arc::new(AtomicBool::new(false));

            let comment_markdowns =
                create_comment_markdowns(&item.thread, language_registry.clone(), cx);

            let reply_editor = cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder_text("Reply...", window, cx);
                editor
            });

            let render: RenderBlock = Arc::new({
                let thread = thread.clone();
                let comment_markdowns = Arc::new(comment_markdowns);
                let collapsed = collapsed.clone();
                let replying = replying.clone();
                let reply_editor = reply_editor.clone();
                move |block_cx| {
                    render_comment_thread(
                        &thread,
                        &comment_markdowns,
                        &collapsed,
                        &replying,
                        &reply_editor,
                        block_cx.window,
                        block_cx.app,
                    )
                }
            });

            blocks.push(BlockProperties {
                placement: BlockPlacement::Below(item.anchor),
                height: Some(thread_height),
                style: BlockStyle::Sticky,
                render,
                priority: 0,
            });
        }

        let count = blocks.len();
        self.block_ids = editor.insert_blocks(blocks, None, cx);
        count
    }
}

/// Pre-created markdown entities for a comment thread.
struct ThreadMarkdowns {
    root: Entity<Markdown>,
    replies: Vec<Entity<Markdown>>,
}

fn create_comment_markdowns(
    thread: &CommentThread,
    language_registry: Option<Arc<LanguageRegistry>>,
    cx: &mut gpui::Context<Editor>,
) -> ThreadMarkdowns {
    let root_body = replace_emoji_shortcodes(&thread.root.body);
    let root = cx.new(|cx| {
        Markdown::new(
            SharedString::from(root_body),
            language_registry.clone(),
            None,
            cx,
        )
    });

    let replies = thread
        .replies
        .iter()
        .map(|reply| {
            let body = replace_emoji_shortcodes(&reply.body);
            cx.new(|cx| {
                Markdown::new(
                    SharedString::from(body),
                    language_registry.clone(),
                    None,
                    cx,
                )
            })
        })
        .collect();

    ThreadMarkdowns { root, replies }
}

fn estimate_thread_height(thread: &CommentThread) -> u32 {
    fn lines_for_body(body: &str) -> u32 {
        let line_count = body.lines().count().max(1) as u32;
        line_count + 1
    }

    // Collapse/expand header: 2 lines
    // Root comment: header + body + padding
    let root_height = 2 + lines_for_body(&thread.root.body);

    let reply_height: u32 = thread
        .replies
        .iter()
        .map(|reply| 2 + lines_for_body(&reply.body))
        .sum();

    let outdated_height = if thread.is_outdated() { 1 } else { 0 };

    // Reply button row: 2 lines
    let reply_button_height = 2;

    root_height + reply_height + outdated_height + reply_button_height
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

fn render_comment_thread(
    thread: &CommentThread,
    markdowns: &ThreadMarkdowns,
    collapsed: &Arc<AtomicBool>,
    replying: &Arc<AtomicBool>,
    reply_editor: &Entity<Editor>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let colors = cx.theme().colors();
    let is_outdated = thread.is_outdated();
    let is_collapsed = collapsed.load(Ordering::Relaxed);
    let is_replying = replying.load(Ordering::Relaxed);
    let total_comments = thread.comment_count();

    let mut container = v_flex()
        .id(SharedString::from(format!(
            "gh-comment-thread-{}",
            thread.root.id
        )))
        .mx_8()
        .my_1()
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(if is_outdated {
            colors.border_disabled
        } else {
            colors.border
        })
        .bg(colors.surface_background)
        .overflow_hidden();

    // Clickable collapse/expand header
    let disclosure_icon = if is_collapsed {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    };

    let summary = if total_comments == 1 {
        format!("{} commented", thread.root.user.login)
    } else {
        format!(
            "{} commented ({} replies)",
            thread.root.user.login,
            total_comments - 1
        )
    };

    let header = {
        let collapsed = collapsed.clone();
        h_flex()
            .id(SharedString::from(format!(
                "gh-thread-header-{}",
                thread.root.id
            )))
            .gap_1()
            .items_center()
            .cursor_pointer()
            .child(
                Icon::new(disclosure_icon)
                    .size(IconSize::XSmall)
                    .color(Color::Muted),
            )
            .child(Avatar::new(thread.root.user.avatar_url.clone()).size(px(14.)))
            .child(
                Label::new(summary)
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .when(is_outdated, |el| {
                el.child(
                    Label::new("(outdated)")
                        .size(LabelSize::XSmall)
                        .color(Color::Warning),
                )
            })
            .on_click(move |_event, _window, _cx| {
                let was_collapsed = collapsed.load(Ordering::Relaxed);
                collapsed.store(!was_collapsed, Ordering::Relaxed);
            })
    };

    container = container.child(header);

    if is_collapsed {
        return container.into_any_element();
    }

    // Root comment with markdown body
    container = container.child(
        div().mt_1().child(render_single_comment(
            &thread.root,
            &markdowns.root,
            window,
            cx,
        )),
    );

    // Replies with markdown bodies
    for (index, reply) in thread.replies.iter().enumerate() {
        if let Some(markdown_entity) = markdowns.replies.get(index) {
            container = container.child(
                div()
                    .ml_4()
                    .mt_1()
                    .pt_1()
                    .border_t_1()
                    .border_color(colors.border_variant)
                    .child(render_single_comment(reply, markdown_entity, window, cx)),
            );
        }
    }

    // Reply section
    if is_replying {
        let root_comment_id = thread.root.id;
        let reply_editor_clone = reply_editor.clone();
        let replying_flag = replying.clone();

        container = container.child(
            v_flex()
                .mt_2()
                .pt_1()
                .border_t_1()
                .border_color(colors.border_variant)
                .gap_1()
                .child(
                    div()
                        .border_1()
                        .border_color(colors.border)
                        .rounded_md()
                        .bg(colors.editor_background)
                        .px_2()
                        .py_1()
                        .child(reply_editor.clone()),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .justify_end()
                        .child(
                            Button::new(
                                SharedString::from(format!("cancel-reply-{}", root_comment_id)),
                                "Cancel",
                            )
                            .style(ButtonStyle::Subtle)
                            .on_click({
                                let replying_flag = replying_flag.clone();
                                move |_event, _window, _cx| {
                                    replying_flag.store(false, Ordering::Relaxed);
                                }
                            }),
                        )
                        .child(
                            Button::new(
                                SharedString::from(format!("submit-reply-{}", root_comment_id)),
                                "Reply",
                            )
                            .style(ButtonStyle::Filled)
                            .on_click(move |_event, window, cx| {
                                submit_reply(
                                    &reply_editor_clone,
                                    root_comment_id,
                                    &replying_flag,
                                    window,
                                    cx,
                                );
                            }),
                        ),
                ),
        );
    } else {
        let replying_flag = replying.clone();
        container = container.child(
            h_flex()
                .mt_1()
                .pt_1()
                .border_t_1()
                .border_color(colors.border_variant)
                .child(
                    Button::new(
                        SharedString::from(format!("reply-btn-{}", thread.root.id)),
                        "Reply",
                    )
                    .style(ButtonStyle::Subtle)
                    .on_click(move |_event, _window, _cx| {
                        replying_flag.store(true, Ordering::Relaxed);
                    }),
                ),
        );
    }

    container.into_any_element()
}

fn submit_reply(
    reply_editor: &Entity<Editor>,
    root_comment_id: u64,
    replying_flag: &Arc<AtomicBool>,
    window: &mut Window,
    cx: &mut App,
) {
    let body = reply_editor.read(cx).text(cx).trim().to_string();
    if body.is_empty() {
        return;
    }

    let Some(review) = ActiveReview::get(cx) else {
        return;
    };

    let github_client = review.github_client.clone();
    let repo_info = review.repo_info.clone();
    let pr_number = review.pr_number;

    let comment = CreateReviewComment {
        body,
        commit_id: None,
        path: None,
        line: None,
        side: None,
        start_line: None,
        start_side: None,
        in_reply_to: Some(root_comment_id),
    };

    // Clear the editor and hide reply UI
    reply_editor.update(cx, |editor, cx| {
        editor.clear(window, cx);
    });
    replying_flag.store(false, Ordering::Relaxed);

    // POST to GitHub in the background, then update ActiveReview with the new comment
    window
        .spawn(cx, {
            async move |cx| {
                let result = github_client
                    .create_review_comment(&repo_info, pr_number, &comment)
                    .await;

                match result {
                    Ok(new_comment) => {
                        cx.update(|_window, cx| {
                            if ActiveReview::is_active(cx) {
                                cx.global_mut::<ActiveReview>()
                                    .review_comments
                                    .push(new_comment);
                            }
                        })
                        .ok();
                    }
                    Err(error) => {
                        log::error!("Failed to post reply to GitHub: {}", error);
                    }
                }

                anyhow::Ok(())
            }
        })
        .detach();
}

fn render_single_comment(
    comment: &ReviewComment,
    markdown_entity: &Entity<Markdown>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let time_str = format_relative_time(comment.created_at);
    let style = markdown_style(window, cx);

    v_flex()
        .gap_0p5()
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .child(Avatar::new(comment.user.avatar_url.clone()).size(px(16.)))
                .child(
                    Label::new(comment.user.login.clone())
                        .size(LabelSize::Small)
                        .color(Color::Default),
                )
                .child(
                    Label::new(time_str)
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                ),
        )
        .child(
            div()
                .text_sm()
                .child(MarkdownElement::new(markdown_entity.clone(), style)),
        )
        .into_any_element()
}

fn format_relative_time(time: DateTime<Utc>) -> String {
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
