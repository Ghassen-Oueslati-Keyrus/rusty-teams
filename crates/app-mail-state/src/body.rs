//! A mail body made ready to draw, off the UI thread.
//!
//! Mail HTML is untrusted. It goes through the same parser as calendar bodies: only text,
//! formatting, links, lists, tables and pictures come out; scripts, styles, forms and frames do
//! not. Pictures from the web stay blocked until the reader asks for them, so opening a message
//! tells no sender that it was read. A body too large or too odd to lay out shows as plain text,
//! with the link to Outlook on the web.

use app_ui_kit::render::{Block, layout_blocks, strip_image_placeholders};
use graph::MailBody;
use teams_core::{CalendarBodyPart, Span};

/// Larger HTML shows simplified: layout of a huge newsletter would take too long.
pub const MAX_HTML_BYTES: usize = 1024 * 1024;
const MAX_IMAGES: usize = 60;
/// A picture this small is a tracking pixel, not content.
const TRACKING_PIXEL_SIDE: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    /// On a web server: blocked until "Show pictures".
    Remote,
    /// `cid:`, an attachment of the message itself.
    Inline,
    /// `data:` inside the body.
    Embedded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyImage {
    pub url: String,
    pub kind: ImageKind,
    pub link: Option<String>,
    pub alt: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyPart {
    Blocks(Vec<Block>),
    Image(BodyImage),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreparedBody {
    pub parts: Vec<BodyPart>,
    /// Pictures from the web, not counting tracking pixels.
    pub remote_images: usize,
    /// Shown as plain text, so the reading pane offers Outlook on the web.
    pub simplified: bool,
}

impl PreparedBody {
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
}

pub fn prepare(body: &MailBody) -> PreparedBody {
    if !body.html {
        return text_body(&body.content, false);
    }
    if body.content.len() > MAX_HTML_BYTES {
        return text_body(&store::plain_text(&body.content), true);
    }
    let mut prepared = PreparedBody::default();
    let mut images = 0;
    let html = flatten_layout_tables(&body.content);
    for part in teams_core::calendar_body_parts(&html) {
        match part {
            CalendarBodyPart::Content(spans) => {
                let blocks = strip_image_placeholders(layout_blocks(&spans));
                if !blocks.is_empty() {
                    prepared.parts.push(BodyPart::Blocks(blocks));
                }
            }
            CalendarBodyPart::Image {
                url,
                link,
                alt,
                width,
                height,
            } => {
                let Some(kind) = image_kind(&url) else {
                    continue;
                };
                let pixel = [width, height]
                    .iter()
                    .any(|side| side.is_some_and(|side| side <= TRACKING_PIXEL_SIDE));
                if pixel || images >= MAX_IMAGES {
                    continue;
                }
                images += 1;
                if kind == ImageKind::Remote {
                    prepared.remote_images += 1;
                }
                prepared.parts.push(BodyPart::Image(BodyImage {
                    url,
                    kind,
                    link,
                    alt: alt.filter(|alt| !alt.trim().is_empty()),
                    width,
                    height,
                }));
            }
        }
    }
    if prepared.is_empty() {
        let text = store::plain_text(&body.content);
        if !text.trim().is_empty() {
            return text_body(&text, true);
        }
    }
    prepared
}

const TABLE_TAGS: [&str; 6] = ["table", "tbody", "thead", "tfoot", "tr", "td"];

/// Newsletters lay out with tables; drawn as tables they get borders and cramped cells. A body
/// without header cells has no data table, so its table tags become plain blocks.
fn flatten_layout_tables(html: &str) -> std::borrow::Cow<'_, str> {
    let lower = html.to_ascii_lowercase();
    if !lower.contains("<table") || (lower.contains("<th") && has_header_cell(&lower)) {
        return std::borrow::Cow::Borrowed(html);
    }
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len());
    let mut copied = 0;
    let mut index = 0;
    while let Some(offset) = lower[index..].find('<') {
        let start = index + offset;
        let name_start = start + 1 + usize::from(bytes.get(start + 1) == Some(&b'/'));
        let name_end = lower[name_start..]
            .find(|c: char| !c.is_ascii_alphanumeric())
            .map_or(lower.len(), |end| name_start + end);
        if TABLE_TAGS.contains(&&lower[name_start..name_end]) {
            out.push_str(&html[copied..name_start]);
            out.push_str("div");
            copied = name_end;
        }
        index = name_end.max(start + 1);
    }
    out.push_str(&html[copied..]);
    std::borrow::Cow::Owned(out)
}

/// `<th>` or `<th ...>`, not `<thead>`.
fn has_header_cell(lower: &str) -> bool {
    lower.match_indices("<th").any(|(at, _)| {
        lower[at + 3..]
            .chars()
            .next()
            .is_some_and(|next| next == '>' || next.is_ascii_whitespace() || next == '/')
    })
}

fn image_kind(url: &str) -> Option<ImageKind> {
    let scheme = url.split_once(':')?.0.to_ascii_lowercase();
    match scheme.as_str() {
        "https" | "http" => Some(ImageKind::Remote),
        "cid" => Some(ImageKind::Inline),
        "data" => Some(ImageKind::Embedded),
        _ => None,
    }
}

fn text_body(text: &str, simplified: bool) -> PreparedBody {
    let mut spans = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if index > 0 {
            spans.push(Span::LineBreak);
        }
        if !line.is_empty() {
            spans.push(Span::Text(line.to_owned()));
        }
    }
    let blocks = layout_blocks(&spans);
    PreparedBody {
        parts: if blocks.is_empty() {
            Vec::new()
        } else {
            vec![BodyPart::Blocks(blocks)]
        },
        remote_images: 0,
        simplified,
    }
}

/// The text of a prepared body, for tests and the accessibility tree.
pub fn visible_text(body: &PreparedBody) -> String {
    let mut text = String::new();
    for part in &body.parts {
        if let BodyPart::Blocks(blocks) = part {
            for block in blocks {
                text.push_str(&format!("{block:?}"));
            }
        }
    }
    text
}

#[cfg(test)]
mod body_tests {
    use super::*;

    fn html(content: &str) -> MailBody {
        MailBody {
            html: true,
            content: content.to_owned(),
        }
    }

    #[test]
    fn scripts_styles_and_forms_do_not_come_through() {
        let body = prepare(&html(
            "<style>p{color:red}</style><script>steal()</script><p>Hello <b>there</b></p>\
             <form action=\"https://evil.example.com\"><input value=\"secret\"><button>Go</button></form>\
             <iframe src=\"https://evil.example.com\"></iframe>",
        ));
        let text = visible_text(&body);
        assert!(text.contains("Hello"));
        assert!(!text.contains("steal"));
        assert!(!text.contains("color:red"));
        assert!(!text.contains("secret"));
        assert!(!body.simplified);
    }

    #[test]
    fn web_pictures_are_counted_and_tracking_pixels_dropped() {
        let body = prepare(&html(
            "<p>News</p><img src=\"https://news.example.org/a.png\" width=\"600\" height=\"200\">\
             <img src=\"https://track.example.org/p.gif\" width=\"1\" height=\"1\">\
             <img src=\"cid:logo@example\" alt=\"Logo\"><img src=\"javascript:alert(1)\">",
        ));
        assert_eq!(body.remote_images, 1);
        let kinds: Vec<ImageKind> = body
            .parts
            .iter()
            .filter_map(|part| match part {
                BodyPart::Image(image) => Some(image.kind),
                BodyPart::Blocks(_) => None,
            })
            .collect();
        assert_eq!(kinds, [ImageKind::Remote, ImageKind::Inline]);
    }

    #[test]
    fn layout_tables_become_blocks_and_data_tables_stay() {
        let layout = "<table width=\"600\"><tr><TD>One</TD></tr><tr><td>Two</td></tr></table>";
        assert_eq!(
            flatten_layout_tables(layout),
            "<div width=\"600\"><div><div>One</div></div><div><div>Two</div></div></div>"
        );
        let data = "<table><thead><tr><th>A</th></tr></thead><tr><td>1</td></tr></table>";
        assert_eq!(flatten_layout_tables(data), data);
        let header_only = "<table><thead><tr><td>x</td></tr></thead></table>";
        assert!(!flatten_layout_tables(header_only).contains("table"));
        assert_eq!(
            flatten_layout_tables("<p>No tables, <b>bold</b></p>"),
            "<p>No tables, <b>bold</b></p>"
        );
    }

    #[test]
    fn plain_text_keeps_its_lines() {
        let body = prepare(&MailBody {
            html: false,
            content: "Line one\nLine two".into(),
        });
        let text = visible_text(&body);
        assert!(text.contains("Line one") && text.contains("Line two"));
        assert!(!body.simplified);
    }

    #[test]
    fn a_huge_body_shows_simplified() {
        let big = format!("<p>{}</p>", "word ".repeat(MAX_HTML_BYTES / 4));
        let body = prepare(&html(&big));
        assert!(body.simplified);
        assert!(!body.is_empty());
    }
}
