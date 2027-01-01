//! The small part of Markdown that release notes use: headings, bullets, bold,
//! inline code and links. Tables and HTML fall back to plain text.

use egui::{FontId, RichText, Ui};

use super::theme::{semibold_family, space, text_size, ThemePalette};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub code: bool,
    /// Only `https://` addresses.
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading(Vec<Span>),
    Bullet(Vec<Span>),
    Paragraph(Vec<Span>),
}

pub fn parse(source: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut paragraph = String::new();
    let mut fenced = false;
    for raw in strip_comments(source).lines() {
        let line = raw.trim();
        if line.starts_with("```") {
            flush(&mut paragraph, &mut blocks);
            fenced = !fenced;
            continue;
        }
        if fenced {
            if !line.is_empty() {
                blocks.push(Block::Paragraph(vec![Span {
                    text: line.to_string(),
                    code: true,
                    ..Span::default()
                }]));
            }
            continue;
        }
        let hashes = line.len() - line.trim_start_matches('#').len();
        let bullet = ["- ", "* ", "+ "]
            .iter()
            .find_map(|mark| line.strip_prefix(mark));
        if line.is_empty() || is_rule(line) {
            flush(&mut paragraph, &mut blocks);
        } else if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
            flush(&mut paragraph, &mut blocks);
            push(&mut blocks, Block::Heading(inline(line[hashes..].trim())));
        } else if let Some(item) = bullet {
            flush(&mut paragraph, &mut blocks);
            push(&mut blocks, Block::Bullet(inline(item.trim())));
        } else if line.starts_with('|') {
            flush(&mut paragraph, &mut blocks);
            let cells: Vec<&str> = line
                .split('|')
                .map(str::trim)
                .filter(|cell| !cell.is_empty())
                .collect();
            // The `|---|:--|` line under a table header says nothing.
            if !cells.iter().all(|c| c.chars().all(|ch| ch == '-' || ch == ':')) {
                push(&mut blocks, Block::Paragraph(inline(&cells.join(" · "))));
            }
        } else {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(line.trim_start_matches('>').trim_start());
        }
    }
    flush(&mut paragraph, &mut blocks);
    blocks
}

fn flush(paragraph: &mut String, blocks: &mut Vec<Block>) {
    if !paragraph.is_empty() {
        push(blocks, Block::Paragraph(inline(paragraph)));
        paragraph.clear();
    }
}

fn push(blocks: &mut Vec<Block>, block: Block) {
    let (Block::Heading(spans) | Block::Bullet(spans) | Block::Paragraph(spans)) = &block;
    if !spans.is_empty() {
        blocks.push(block);
    }
}

fn is_rule(line: &str) -> bool {
    line.len() >= 3
        && ['-', '*', '_']
            .iter()
            .any(|&mark| line.chars().all(|c| c == mark))
}

fn strip_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        rest = match rest[start..].find("-->") {
            Some(end) => &rest[start + end + 3..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// Splits one line into styled spans. Anything unmatched stays as written.
fn inline(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut plain = String::new();
    let mut bold = false;
    let mut rest = text;
    let emit = |spans: &mut Vec<Span>, plain: &mut String, bold: bool| {
        if !plain.is_empty() {
            spans.push(Span {
                text: std::mem::take(plain),
                bold,
                ..Span::default()
            });
        }
    };
    while let Some(first) = rest.chars().next() {
        if let Some((code, tail)) = rest.strip_prefix('`').and_then(|r| r.split_once('`')) {
            emit(&mut spans, &mut plain, bold);
            spans.push(Span {
                text: code.to_string(),
                bold,
                code: true,
                link: None,
            });
            rest = tail;
        } else if let Some(tail) = rest
            .strip_prefix("**")
            .or_else(|| rest.strip_prefix("__"))
            .filter(|tail| bold || tail.contains(&rest[..2]))
        {
            emit(&mut spans, &mut plain, bold);
            bold = !bold;
            rest = tail;
        } else if let Some((label, url, tail)) = markdown_link(rest) {
            // An image is its description.
            if plain.ends_with('!') {
                plain.pop();
            }
            emit(&mut spans, &mut plain, bold);
            spans.push(Span {
                text: label.replace(['`', '*'], ""),
                bold,
                code: false,
                link: url.starts_with("https://").then(|| url.to_string()),
            });
            rest = tail;
        } else if rest.starts_with("https://") {
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | '<' | '"'))
                .unwrap_or(rest.len());
            let url = rest[..end].trim_end_matches(['.', ',', ';', ':']);
            emit(&mut spans, &mut plain, bold);
            spans.push(Span {
                text: url.to_string(),
                bold,
                code: false,
                link: Some(url.to_string()),
            });
            rest = &rest[url.len()..];
        } else if let Some(tail) = html_tag_end(rest) {
            rest = tail;
        } else {
            plain.push(first);
            rest = &rest[first.len_utf8()..];
        }
    }
    emit(&mut spans, &mut plain, bold);
    spans.retain(|s| !s.text.is_empty());
    spans
}

fn markdown_link(text: &str) -> Option<(&str, &str, &str)> {
    let inner = text.strip_prefix('[')?;
    let (label, after) = inner.split_once("](")?;
    if label.contains('[') {
        return None;
    }
    let (url, tail) = after.split_once(')')?;
    Some((label, url.trim(), tail))
}

/// What follows an HTML tag at the start of `text`, if there is one.
fn html_tag_end(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('<')?;
    let next = inner.chars().next()?;
    if !(next.is_ascii_alphabetic() || next == '/' || next == '!') {
        return None;
    }
    inner.split_once('>').map(|(_, tail)| tail)
}

/// Draws the notes at the available width; the page scrolls, not this block.
pub fn show(ui: &mut Ui, blocks: &[Block], p: &ThemePalette) {
    // Text rows only; the usual control height would space them out.
    ui.spacing_mut().interact_size.y = 0.0;
    for block in blocks {
        match block {
            Block::Heading(spans) => {
                ui.add_space(space::XS);
                line(ui, spans, true, p);
            }
            Block::Paragraph(spans) => line(ui, spans, false, p),
            Block::Bullet(spans) => {
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new("•").color(p.text_muted));
                    ui.vertical(|ui| line(ui, spans, false, p));
                });
            }
        }
    }
}

fn line(ui: &mut Ui, spans: &[Span], heading: bool, p: &ThemePalette) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for span in spans {
            let mut text = RichText::new(&span.text).size(text_size::LABEL);
            if heading || span.bold {
                text = text
                    .font(FontId::new(text_size::LABEL, semibold_family()))
                    .color(p.text_primary);
            } else {
                text = text.color(p.text_secondary);
            }
            if span.code {
                // The same font as the text: the monospace one sits above its baseline.
                text = text.background_color(p.surface_subtle);
            }
            match &span.link {
                Some(url) => {
                    let link = ui
                        .link(text.color(p.accent))
                        .on_hover_text(url.as_str());
                    if link.clicked() {
                        crate::platform::open_http_url(url);
                    }
                }
                None => {
                    ui.label(text);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Span {
        Span {
            text: text.into(),
            ..Span::default()
        }
    }

    #[test]
    fn headings_bullets_bold_code_and_links() {
        let blocks = parse(
            "## Added\r\n- **Fast** `resume` for [docs](https://example.test/a)\r\nSee https://example.test/b.\n",
        );
        assert_eq!(blocks[0], Block::Heading(vec![plain("Added")]));
        let Block::Bullet(spans) = &blocks[1] else {
            panic!("{blocks:?}");
        };
        assert!(spans[0].bold && spans[0].text == "Fast");
        assert!(spans[2].code && spans[2].text == "resume");
        assert_eq!(spans[4].link.as_deref(), Some("https://example.test/a"));
        let Block::Paragraph(spans) = &blocks[2] else {
            panic!("{blocks:?}");
        };
        assert_eq!(spans[1].link.as_deref(), Some("https://example.test/b"));
        assert_eq!(spans[2], plain("."));
    }

    #[test]
    fn only_https_is_clickable_and_html_and_tables_become_text() {
        let blocks = parse(
            "[x](http://example.test) [y](javascript:alert(1))\n\n<details><summary>More</summary></details>\n<!-- hidden\n -->\n| a | b |\n|---|:-:|\n| 1 | 2 |",
        );
        let text: Vec<String> = blocks
            .iter()
            .map(|b| {
                let (Block::Heading(s) | Block::Bullet(s) | Block::Paragraph(s)) = b;
                assert!(s.iter().all(|s| s.link.is_none()), "{s:?}");
                s.iter().map(|s| s.text.as_str()).collect()
            })
            .collect();
        assert_eq!(text, ["x y)", "More", "a · b", "1 · 2"]);
    }

    #[test]
    fn broken_input_stays_text_and_never_panics() {
        for input in [
            "**open",
            "`open",
            "[a](",
            "[",
            "<",
            "< 5 and > 3",
            "#",
            "######## x",
            "- ",
            "|",
            "```\nunclosed",
            "<!--",
            "ğ**ü`ş[ı](https://",
            "__init__",
        ] {
            parse(input);
        }
        assert_eq!(parse("2 < 3 **x"), [Block::Paragraph(vec![plain("2 < 3 **x")])]);
    }
}
