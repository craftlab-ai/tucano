//! Lightweight Markdown renderer for `iced 0.13` supporting headings, lists,
//! fenced code blocks, bold text, inline code chips, and clickable links.

use iced::widget::{column, container, rich_text, row, span, text};
use iced::{Border, Element, Length};

use crate::state::Message;
use crate::theme::{boxed, Palette, MEDIUM, MONO, SEMIBOLD};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineToken<'a> {
    Text(&'a str),
    Bold(&'a str),
    Code(&'a str),
    Link { label: &'a str, url: &'a str },
}

pub fn parse_inline(line: &str) -> Vec<InlineToken<'_>> {
    let mut out = Vec::new();
    let mut rest = line;

    while !rest.is_empty() {
        let next_tick = rest.find('`');
        let next_bold = rest.find("**");
        let next_link = rest.find('[');

        let earliest = [
            next_tick.map(|i| (i, 0u8)),
            next_bold.map(|i| (i, 1u8)),
            next_link.map(|i| (i, 2u8)),
        ]
        .into_iter()
        .flatten()
        .min_by_key(|(i, _)| *i);

        let Some((idx, kind)) = earliest else {
            out.push(InlineToken::Text(rest));
            break;
        };

        if idx > 0 {
            out.push(InlineToken::Text(&rest[..idx]));
        }

        match kind {
            0 => {
                // `code`
                let after = &rest[idx + 1..];
                if let Some(end) = after.find('`') {
                    out.push(InlineToken::Code(&after[..end]));
                    rest = &after[end + 1..];
                } else {
                    out.push(InlineToken::Text(&rest[idx..]));
                    break;
                }
            }
            1 => {
                // **bold**
                let after = &rest[idx + 2..];
                if let Some(end) = after.find("**") {
                    out.push(InlineToken::Bold(&after[..end]));
                    rest = &after[end + 2..];
                } else {
                    out.push(InlineToken::Text(&rest[idx..idx + 2]));
                    rest = after;
                }
            }
            _ => {
                // [label](url)
                let after = &rest[idx + 1..];
                if let Some(mid) = after.find("](") {
                    let label = &after[..mid];
                    if !label.contains([']', '[', '\n']) {
                        let url_start = &after[mid + 2..];
                        if let Some(end) = find_balanced_paren_end(url_start) {
                            let url = &url_start[..end];
                            out.push(InlineToken::Link { label, url });
                            rest = &url_start[end + 1..];
                            continue;
                        }
                    }
                }
                out.push(InlineToken::Text(&rest[idx..idx + 1]));
                rest = after;
            }
        }
    }

    out
}

fn find_balanced_paren_end(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return Some(idx);
                }
                depth -= 1;
            }
            '\n' | '\r' => return None,
            _ => {}
        }
    }
    None
}

pub fn view<'a>(body: &'a str, p: Palette) -> Element<'a, Message> {
    let mut blocks = column![].spacing(6).width(Length::Fill);
    let mut in_code = false;
    let mut code_lang = String::new();
    let mut code_buf = Vec::<&str>::new();

    for line in body.lines() {
        if let Some(fence) = line.trim_start().strip_prefix("```") {
            if in_code {
                let code_text = code_buf.join("\n");
                let mut code_col = column![].spacing(4);
                if !code_lang.is_empty() {
                    code_col = code_col.push(text(code_lang.clone()).size(10.5).font(MONO).color(p.muted));
                }
                code_col = code_col.push(text(code_text).size(12.0).font(MONO).color(p.code_text));
                blocks = blocks.push(
                    container(code_col)
                        .padding([8, 12])
                        .width(Length::Fill)
                        .style(boxed(p.surface, p.border, 8.0)),
                );
                code_buf.clear();
                code_lang.clear();
                in_code = false;
            } else {
                code_lang = fence.trim().to_string();
                in_code = true;
            }
            continue;
        }

        if in_code {
            code_buf.push(line);
            continue;
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            blocks = blocks.push(container(text("")).height(3));
            continue;
        }

        if let Some(h) = trimmed.strip_prefix("### ") {
            blocks = blocks.push(rich_line(h, p, 14.0, Some(MEDIUM)));
        } else if let Some(h) = trimmed.strip_prefix("## ") {
            blocks = blocks.push(rich_line(h, p, 15.5, Some(SEMIBOLD)));
        } else if let Some(h) = trimmed.strip_prefix("# ") {
            blocks = blocks.push(rich_line(h, p, 17.5, Some(SEMIBOLD)));
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            blocks = blocks.push(
                row![
                    container(text("•").size(13.0).color(p.muted)).padding([0, 4]),
                    rich_line(item, p, 13.5, None),
                ]
                .spacing(4)
                .width(Length::Fill),
            );
        } else {
            blocks = blocks.push(rich_line(trimmed, p, 13.5, None));
        }
    }

    if in_code && !code_buf.is_empty() {
        blocks = blocks.push(
            container(text(code_buf.join("\n")).size(12.0).font(MONO).color(p.code_text))
                .padding([8, 12])
                .width(Length::Fill)
                .style(boxed(p.surface, p.border, 8.0)),
        );
    }

    blocks.into()
}

fn rich_line<'a>(
    line: &'a str,
    p: Palette,
    size: f32,
    base_font: Option<iced::Font>,
) -> Element<'a, Message> {
    let mut spans: Vec<iced::widget::text::Span<'a, Message, iced::Font>> = Vec::new();
    for tok in parse_inline(line) {
        match tok {
            InlineToken::Text(t) => {
                let mut s = span(t).color(p.text);
                if let Some(f) = base_font {
                    s = s.font(f);
                }
                spans.push(s);
            }
            InlineToken::Bold(b) => {
                spans.push(span(b).font(SEMIBOLD).color(p.text));
            }
            InlineToken::Code(c) => {
                spans.push(
                    span(c)
                        .font(MONO)
                        .color(p.code_text)
                        .background(p.code_bg)
                        .border(Border {
                            color: p.border,
                            width: 1.0,
                            radius: 4.0.into(),
                        })
                        .padding([1, 5]),
                );
            }
            InlineToken::Link { label, url } => {
                spans.push(
                    span(label)
                        .color(p.plan_text)
                        .underline(true)
                        .link(Message::OpenLink(url.to_string())),
                );
            }
        }
    }

    if spans.is_empty() {
        return text("").size(size).into();
    }
    rich_text(spans).size(size).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bold_code_and_links() {
        let line = "Criei **Tucano** em [plan.md](file:///C:/p/plan.md) usando `Cargo.toml`.";
        let toks = parse_inline(line);
        assert_eq!(
            toks,
            vec![
                InlineToken::Text("Criei "),
                InlineToken::Bold("Tucano"),
                InlineToken::Text(" em "),
                InlineToken::Link {
                    label: "plan.md",
                    url: "file:///C:/p/plan.md",
                },
                InlineToken::Text(" usando "),
                InlineToken::Code("Cargo.toml"),
                InlineToken::Text("."),
            ]
        );
    }

    #[test]
    fn ignores_unlinked_brackets_before_link() {
        let line = "[WARN] Veja [doc](https://example.com)";
        let toks = parse_inline(line);
        assert_eq!(
            toks,
            vec![
                InlineToken::Text("["),
                InlineToken::Text("WARN] Veja "),
                InlineToken::Link {
                    label: "doc",
                    url: "https://example.com",
                },
            ]
        );
    }

    #[test]
    fn parses_link_url_with_balanced_parentheses() {
        let line = "[Rust](https://en.wikipedia.org/wiki/Rust_(programming_language))";
        let toks = parse_inline(line);
        assert_eq!(
            toks,
            vec![InlineToken::Link {
                label: "Rust",
                url: "https://en.wikipedia.org/wiki/Rust_(programming_language)",
            }]
        );
    }
}
