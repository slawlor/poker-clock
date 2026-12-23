//! Built-in help: the instruction manual under `docs/`, embedded
//! at compile time and served in the browser at `/help`.
//!
//! The Markdown files in `docs/` stay the single source of truth
//! (they are also the manual you read on GitHub); this module only
//! renders them. Rendering happens once, lazily, on first use:
//! pulldown-cmark parses each chapter, we rewrite relative links
//! to `/help` routes, give headings GitHub-style anchor ids (so
//! the manual's existing `#anchor` cross-links keep working), and
//! escape any raw HTML instead of passing it through — the manual
//! uses no raw HTML today, and this keeps it that way even if a
//! future edit adds some. Search is a plain scan over per-section
//! plain text extracted during the same pass; at ~4,700 lines of
//! manual that is plenty fast and needs no index dependency, and
//! it works fully offline on the LAN.
//!
//! Help is public (no admin PIN): it contains nothing beyond the
//! published manual, and players/helpers being able to read it
//! without the PIN is the point.

use axum::extract::{Path, Query};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::OnceLock;

struct Chapter {
    /// URL slug under /help/; empty for the manual home.
    slug: &'static str,
    /// File name in docs/, used to rewrite relative .md links.
    file: &'static str,
    markdown: &'static str,
}

const CHAPTERS: &[Chapter] = &[
    Chapter {
        slug: "",
        file: "README.md",
        markdown: include_str!("../docs/README.md"),
    },
    Chapter {
        slug: "installation",
        file: "01-installation.md",
        markdown: include_str!("../docs/01-installation.md"),
    },
    Chapter {
        slug: "quick-start",
        file: "02-quick-start.md",
        markdown: include_str!("../docs/02-quick-start.md"),
    },
    Chapter {
        slug: "configuration",
        file: "03-configuration.md",
        markdown: include_str!("../docs/03-configuration.md"),
    },
    Chapter {
        slug: "running-as-a-service",
        file: "04-running-as-a-service.md",
        markdown: include_str!("../docs/04-running-as-a-service.md"),
    },
    Chapter {
        slug: "tournaments",
        file: "05-tournaments.md",
        markdown: include_str!("../docs/05-tournaments.md"),
    },
    Chapter {
        slug: "running-the-clock",
        file: "06-running-the-clock.md",
        markdown: include_str!("../docs/06-running-the-clock.md"),
    },
    Chapter {
        slug: "players-and-seasons",
        file: "07-players-and-seasons.md",
        markdown: include_str!("../docs/07-players-and-seasons.md"),
    },
    Chapter {
        slug: "credit-ledger",
        file: "08-credit-ledger.md",
        markdown: include_str!("../docs/08-credit-ledger.md"),
    },
    Chapter {
        slug: "mobile-and-pwa",
        file: "09-mobile-and-pwa.md",
        markdown: include_str!("../docs/09-mobile-and-pwa.md"),
    },
    Chapter {
        slug: "data-and-backups",
        file: "10-data-and-backups.md",
        markdown: include_str!("../docs/10-data-and-backups.md"),
    },
    Chapter {
        slug: "troubleshooting",
        file: "11-troubleshooting.md",
        markdown: include_str!("../docs/11-troubleshooting.md"),
    },
    Chapter {
        slug: "cli-reference",
        file: "12-cli-reference.md",
        markdown: include_str!("../docs/12-cli-reference.md"),
    },
    Chapter {
        slug: "cash-games",
        file: "13-cash-games.md",
        markdown: include_str!("../docs/13-cash-games.md"),
    },
    Chapter {
        slug: "game-night",
        file: "14-game-night.md",
        markdown: include_str!("../docs/14-game-night.md"),
    },
];

/// Screenshots the chapters reference as `screenshots/<name>.png`.
const SCREENSHOTS: &[(&str, &[u8])] = &[
    (
        "chip-count.png",
        include_bytes!("../docs/screenshots/chip-count.png"),
    ),
    (
        "drawer.png",
        include_bytes!("../docs/screenshots/drawer.png"),
    ),
    (
        "game-night.png",
        include_bytes!("../docs/screenshots/game-night.png"),
    ),
    (
        "pot-tools.png",
        include_bytes!("../docs/screenshots/pot-tools.png"),
    ),
    (
        "promotion-board.png",
        include_bytes!("../docs/screenshots/promotion-board.png"),
    ),
    (
        "promotions.png",
        include_bytes!("../docs/screenshots/promotions.png"),
    ),
    (
        "bust-sheet-mobile.png",
        include_bytes!("../docs/screenshots/bust-sheet-mobile.png"),
    ),
    (
        "clock-broadcast.png",
        include_bytes!("../docs/screenshots/clock-broadcast.png"),
    ),
    (
        "clock-mobile.png",
        include_bytes!("../docs/screenshots/clock-mobile.png"),
    ),
    ("clock.png", include_bytes!("../docs/screenshots/clock.png")),
    (
        "control-room-mobile.png",
        include_bytes!("../docs/screenshots/control-room-mobile.png"),
    ),
    (
        "control-room.png",
        include_bytes!("../docs/screenshots/control-room.png"),
    ),
    (
        "dashboard-mobile.png",
        include_bytes!("../docs/screenshots/dashboard-mobile.png"),
    ),
    (
        "dashboard.png",
        include_bytes!("../docs/screenshots/dashboard.png"),
    ),
    (
        "import-preview.png",
        include_bytes!("../docs/screenshots/import-preview.png"),
    ),
    (
        "tournament-setup.png",
        include_bytes!("../docs/screenshots/tournament-setup.png"),
    ),
];

struct TocEntry {
    level: u8,
    text: String,
    anchor: String,
}

struct Section {
    chapter: usize,
    /// Heading text of this section (chapter title for the intro).
    heading: String,
    anchor: String,
    /// Whitespace-normalized plain text, heading included.
    text: String,
    text_lower: String,
}

struct Rendered {
    title: String,
    html: String,
    toc: Vec<TocEntry>,
}

struct Manual {
    chapters: Vec<Rendered>,
    sections: Vec<Section>,
}

fn manual() -> &'static Manual {
    static MANUAL: OnceLock<Manual> = OnceLock::new();
    MANUAL.get_or_init(|| {
        let mut chapters = Vec::new();
        let mut sections = Vec::new();
        for (index, chapter) in CHAPTERS.iter().enumerate() {
            let (rendered, mut chapter_sections) = render_chapter(chapter.markdown);
            for section in &mut chapter_sections {
                section.chapter = index;
            }
            sections.append(&mut chapter_sections);
            chapters.push(rendered);
        }
        Manual { chapters, sections }
    })
}

/// GitHub heading-anchor slug: lowercase, drop punctuation except
/// '-' and '_', spaces become '-'. Must match
/// .github/check-doc-links.py so the manual's cross-links resolve.
fn slugify(heading: &str) -> String {
    let mut out = String::new();
    for c in heading.trim().to_lowercase().chars() {
        if c.is_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else if c.is_whitespace() {
            out.push('-');
        }
    }
    out
}

fn chapter_url(slug: &str) -> String {
    if slug.is_empty() {
        "/help".to_string()
    } else {
        format!("/help/{slug}")
    }
}

/// Rewrite a Markdown link/image destination for in-app serving.
/// Chapter links become /help routes, screenshots are served from
/// the binary, external URLs pass through, anything else relative
/// (repo files outside docs/) points at GitHub, and non-web
/// schemes are neutralized.
fn rewrite_dest(dest: &str) -> String {
    let dest = dest.trim();
    if dest.starts_with('#') {
        return dest.to_string();
    }
    let lower = dest.to_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        return dest.to_string();
    }
    if lower.contains(':') && !lower.starts_with("./") && !lower.starts_with("../") {
        // javascript:, data:, file: and friends never render.
        return "#".to_string();
    }
    let (path, anchor) = match dest.split_once('#') {
        Some((p, a)) => (p, Some(a)),
        None => (dest, None),
    };
    // Only bare (or ./) file names are chapters; a README.md in
    // another directory is a repo file, not the manual home.
    let file = path.strip_prefix("./").unwrap_or(path);
    if let Some(chapter) = CHAPTERS.iter().find(|c| c.file == file) {
        let mut url = chapter_url(chapter.slug);
        if let Some(anchor) = anchor {
            url.push('#');
            url.push_str(anchor);
        }
        return url;
    }
    if let Some(name) = path.strip_prefix("screenshots/") {
        if SCREENSHOTS.iter().any(|(n, _)| *n == name) {
            return format!("/help/screenshots/{name}");
        }
    }
    // Repo file outside the manual: link to it on GitHub.
    let mut parts: Vec<&str> = vec!["docs"];
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!(
        "https://github.com/slawlor/poker-clock/blob/main/{}",
        parts.join("/")
    )
}

fn render_chapter(markdown: &str) -> (Rendered, Vec<Section>) {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    let events: Vec<Event> = Parser::new_ext(markdown, options).collect();

    // First pass: heading texts, for anchor ids, the TOC, the
    // chapter title and search sections.
    let mut title = String::new();
    let mut toc = Vec::new();
    let mut anchors: HashMap<usize, String> = HashMap::new(); // event index -> id
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut headings: Vec<(usize, u8, String, String)> = Vec::new(); // event idx, level, text, anchor
    let mut i = 0;
    while i < events.len() {
        if let Event::Start(Tag::Heading { level, .. }) = &events[i] {
            let level_num = *level as u8;
            let mut text = String::new();
            let mut j = i + 1;
            while j < events.len() && !matches!(events[j], Event::End(TagEnd::Heading(_))) {
                match &events[j] {
                    Event::Text(t) | Event::Code(t) => text.push_str(t),
                    Event::SoftBreak | Event::HardBreak => text.push(' '),
                    _ => {}
                }
                j += 1;
            }
            let text = text.trim().to_string();
            let base = slugify(&text);
            let count = seen.entry(base.clone()).or_insert(0);
            let anchor = if *count == 0 {
                base
            } else {
                format!("{base}-{count}")
            };
            *count += 1;
            if level_num == 1 && title.is_empty() {
                title = text.clone();
            }
            if (2..=3).contains(&level_num) {
                toc.push(TocEntry {
                    level: level_num,
                    text: text.clone(),
                    anchor: anchor.clone(),
                });
            }
            anchors.insert(i, anchor.clone());
            headings.push((i, level_num, text, anchor));
            i = j;
        }
        i += 1;
    }
    if title.is_empty() {
        title = "Help".to_string();
    }

    // Search sections: split at H1/H2/H3, plain text only.
    let mut sections: Vec<Section> = Vec::new();
    let mut current: Option<Section> = None;
    let mut heading_iter = headings.iter().peekable();
    let mut in_heading = false;
    for (idx, event) in events.iter().enumerate() {
        // Heading text is already the section's seed text; don't
        // append it again from the heading's own text events.
        match event {
            Event::Start(Tag::Heading { .. }) => in_heading = true,
            Event::End(TagEnd::Heading(_)) => in_heading = false,
            _ => {}
        }
        if in_heading && !matches!(event, Event::Start(Tag::Heading { .. })) {
            continue;
        }
        if let Some((_, level, text, anchor)) = heading_iter.peek().filter(|h| h.0 == idx) {
            let (level, text, anchor) = (*level, text.clone(), anchor.clone());
            heading_iter.next();
            if level <= 3 {
                if let Some(done) = current.take() {
                    sections.push(done);
                }
                current = Some(Section {
                    chapter: 0,
                    heading: text.clone(),
                    anchor,
                    text: text.clone(),
                    text_lower: String::new(),
                });
                continue;
            }
        }
        let piece = match event {
            Event::Text(t) | Event::Code(t) => Some(t.as_ref()),
            Event::SoftBreak | Event::HardBreak => Some(" "),
            Event::End(_) => Some(" "),
            _ => None,
        };
        if let Some(piece) = piece {
            let section = current.get_or_insert_with(|| Section {
                chapter: 0,
                heading: title.clone(),
                anchor: String::new(),
                text: String::new(),
                text_lower: String::new(),
            });
            section.text.push_str(piece);
            section.text.push(' ');
        }
    }
    if let Some(done) = current.take() {
        sections.push(done);
    }
    for section in &mut sections {
        section.text = section
            .text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        section.text_lower = section.text.to_lowercase();
    }
    sections.retain(|s| !s.text.is_empty());

    // Render, transforming links/images and escaping raw HTML.
    let transformed: Vec<Event> = events
        .into_iter()
        .enumerate()
        .map(|(idx, event)| match event {
            Event::Start(Tag::Heading { level, .. }) => Event::Start(Tag::Heading {
                level,
                id: anchors.get(&idx).map(|a| a.clone().into()),
                classes: Vec::new(),
                attrs: Vec::new(),
            }),
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => Event::Start(Tag::Link {
                link_type,
                dest_url: rewrite_dest(&dest_url).into(),
                title,
                id,
            }),
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            }) => Event::Start(Tag::Image {
                link_type,
                dest_url: rewrite_dest(&dest_url).into(),
                title,
                id,
            }),
            // Raw HTML never passes through: show it as text.
            Event::Html(html) | Event::InlineHtml(html) => Event::Text(html),
            other => other,
        })
        .collect();
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, transformed.into_iter());

    (Rendered { title, html, toc }, sections)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const HELP_CSS: &str = r##"
.help-layout { display:grid; grid-template-columns: 240px minmax(0,1fr); gap:1.4rem; align-items:start; }
.help-side { position:sticky; top:1rem; font-size:.92rem; }
.help-side h2 { font-size:.8rem; text-transform:uppercase; letter-spacing:.06em; color:var(--muted); margin:1rem 0 .4rem; }
.help-side ol { list-style:none; margin:0; padding:0; }
.help-side li { margin:.18rem 0; }
.help-side a { color:var(--muted); }
.help-side a.current { color:var(--text); font-weight:700; }
.help-side .toc-l3 { padding-left:.9rem; font-size:.88rem; }
.help-search { display:flex; gap:.5rem; margin:0 0 1rem; }
.help-search input { flex:1; }
.help-results { margin:0 0 1rem; }
.help-result { display:block; padding:.7rem .9rem; border:1px solid var(--border); border-radius:10px; background:var(--panel); margin-bottom:.6rem; color:var(--text); }
.help-result:hover { border-color:var(--muted); text-decoration:none; }
.help-result .where { color:var(--muted); font-size:.85rem; }
.help-result .snippet { margin-top:.25rem; }
mark { background:var(--accent2); color:#0d1117; border-radius:2px; padding:0 .1em; }
article.help { line-height:1.6; overflow-wrap:break-word; }
article.help h1 { font-size:1.9rem; line-height:1.2; }
article.help h2 { font-size:1.35rem; margin-top:2rem; border-bottom:1px solid var(--border); padding-bottom:.3rem; }
article.help h3 { font-size:1.1rem; margin-top:1.5rem; }
article.help img { max-width:100%; height:auto; border:1px solid var(--border); border-radius:10px; }
article.help pre { background:var(--panel); border:1px solid var(--border); border-radius:10px; padding:.8rem 1rem; overflow-x:auto; }
article.help code { background:var(--panel2); border-radius:4px; padding:.08em .3em; font-size:.92em; }
article.help pre code { background:none; padding:0; }
article.help blockquote { border-left:3px solid var(--accent2); margin:1rem 0; padding:.2rem 1rem; color:var(--muted); }
article.help table { display:block; overflow-x:auto; }
.help-prevnext { display:flex; justify-content:space-between; gap:1rem; margin-top:2.2rem; border-top:1px solid var(--border); padding-top:1rem; flex-wrap:wrap; }
.help-mobile-nav { display:none; }
@media (max-width: 860px) {
  .help-layout { grid-template-columns: minmax(0,1fr); }
  .help-side { display:none; }
  .help-mobile-nav { display:block; margin-bottom:1rem; }
  .help-mobile-nav summary { cursor:pointer; font-weight:600; color:var(--accent); }
  .help-mobile-nav ol { margin:.5rem 0; padding-left:1.4rem; }
}
@media print {
  header.top, .help-side, .help-search, .help-mobile-nav, .help-prevnext { display:none !important; }
  .help-layout { grid-template-columns: minmax(0,1fr); }
  body { background:#fff; color:#000; }
  article.help a { color:#000; text-decoration:underline; }
}
"##;

fn page_shell(title: &str, current: Option<usize>, body: &str) -> String {
    let manual = manual();
    let mut chapters_nav = String::new();
    for (i, chapter) in CHAPTERS.iter().enumerate() {
        let class = if current == Some(i) {
            " class=\"current\""
        } else {
            ""
        };
        chapters_nav.push_str(&format!(
            "<li><a{class} href=\"{}\">{}</a></li>",
            chapter_url(chapter.slug),
            esc(&manual.chapters[i].title)
        ));
    }
    let toc_nav = match current {
        Some(i) if !manual.chapters[i].toc.is_empty() => {
            let mut toc = String::from("<h2>On this page</h2><ol>");
            for entry in &manual.chapters[i].toc {
                toc.push_str(&format!(
                    "<li class=\"toc-l{}\"><a href=\"#{}\">{}</a></li>",
                    entry.level,
                    esc(&entry.anchor),
                    esc(&entry.text)
                ));
            }
            toc.push_str("</ol>");
            toc
        }
        _ => String::new(),
    };
    // The manual home's own title already carries the tagline
    // ("Poker Clock — home game manager manual"), so it only
    // needs "help" appended; other pages get the full suffix.
    let doc_title = if current == Some(0) {
        format!("{title} help")
    } else {
        format!("{title} · Poker Clock — home game manager · Help")
    };
    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="manifest" href="/manifest.webmanifest">
<meta name="theme-color" content="#0d1117">
<link rel="apple-touch-icon" href="/static/icons/apple-touch-icon.png">
<title>{doc_title}</title>
<link rel="stylesheet" href="/static/app.css">
<style>{HELP_CSS}</style>
</head>
<body>
<header class="top">
  <a class="brand" href="/">♠ Poker Clock <span class="brand-tagline">— home game manager</span></a>
  <nav>
    <a href="/">Dashboard</a>
    <a href="/admin/tournaments">Tournaments</a>
    <a href="/admin/players">Players</a>
    <a href="/admin/profiles">Profiles</a>
    <a href="/admin/seasons">Seasons</a>
    <a href="/admin/sounds">Sounds</a>
    <a href="/admin/data">Data</a>
    <a href="/admin">Admin</a>
    <a href="/help" style="color:var(--text);font-weight:700">Help</a>
  </nav>
</header>
<main>
  <form class="help-search" action="/help/search" method="get" role="search">
    <input id="help-search-input" type="search" name="q" placeholder="Search the manual…  ( / or Ctrl-K )" aria-label="Search the manual" autocomplete="off">
    <button type="submit" class="primary">Search</button>
  </form>
  <div id="help-search-results" class="help-results" aria-live="polite"></div>
  <details class="help-mobile-nav">
    <summary>Manual chapters</summary>
    <ol>{chapters_nav}</ol>
  </details>
  <div class="help-layout">
    <aside class="help-side">
      <h2>Manual</h2>
      <ol>{chapters_nav}</ol>
      {toc_nav}
    </aside>
    <div>{body}</div>
  </div>
</main>
<script src="/static/help.js" defer></script>
</body>
</html>"##,
        doc_title = esc(&doc_title),
    )
}

fn chapter_page(index: usize) -> String {
    let manual = manual();
    let rendered = &manual.chapters[index];
    let prev = index.checked_sub(1).map(|i| {
        format!(
            "<a href=\"{}\">← {}</a>",
            chapter_url(CHAPTERS[i].slug),
            esc(&manual.chapters[i].title)
        )
    });
    let next = CHAPTERS.get(index + 1).map(|chapter| {
        format!(
            "<a href=\"{}\">{} →</a>",
            chapter_url(chapter.slug),
            esc(&manual.chapters[index + 1].title)
        )
    });
    let body = format!(
        "<article class=\"help\">{}</article><nav class=\"help-prevnext\"><span>{}</span><span>{}</span></nav>",
        rendered.html,
        prev.unwrap_or_default(),
        next.unwrap_or_default()
    );
    page_shell(&rendered.title, Some(index), &body)
}

pub async fn help_home() -> Html<String> {
    Html(chapter_page(0))
}

pub async fn help_chapter(Path(slug): Path<String>) -> Response {
    match CHAPTERS
        .iter()
        .position(|c| c.slug == slug && !slug.is_empty())
    {
        Some(index) => Html(chapter_page(index)).into_response(),
        None => {
            let body = "<article class=\"help\"><h1>Chapter not found</h1>\
                        <p>That help chapter does not exist. \
                        <a href=\"/help\">Back to the manual home</a>.</p></article>";
            (
                StatusCode::NOT_FOUND,
                Html(page_shell("Not found", None, body)),
            )
                .into_response()
        }
    }
}

pub async fn help_screenshot(Path(name): Path<String>) -> Response {
    match SCREENSHOTS.iter().find(|(n, _)| *n == name) {
        Some((_, bytes)) => (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "public, max-age=604800"),
            ],
            *bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub async fn help_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../ui/dist/help.js"),
    )
        .into_response()
}

#[derive(Serialize)]
pub struct SearchHit {
    pub chapter: String,
    pub chapter_url: String,
    pub section: String,
    pub url: String,
    /// Escaped snippet with <mark> around matches.
    pub snippet_html: String,
    pub score: usize,
}

fn query_terms(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// Escape `text`, wrapping case-insensitive occurrences of any
/// term in <mark>. Terms are alphanumeric (see query_terms), so
/// they cannot break out of the markup.
fn mark_terms(text: &str, terms: &[String]) -> String {
    let lower = text.to_lowercase();
    let mut out = String::new();
    let mut i = 0;
    while i < text.len() {
        let matched = terms
            .iter()
            .filter(|t| lower[i..].starts_with(t.as_str()))
            .max_by_key(|t| t.len());
        match matched {
            Some(term) => {
                let end = i + term.len();
                out.push_str("<mark>");
                out.push_str(&esc(&text[i..end]));
                out.push_str("</mark>");
                i = end;
            }
            None => {
                let next = text[i..]
                    .chars()
                    .next()
                    .map(|c| i + c.len_utf8())
                    .unwrap_or(text.len());
                out.push_str(&esc(&text[i..next]));
                i = next;
            }
        }
    }
    out
}

fn snippet(section: &Section, terms: &[String]) -> String {
    let first = terms
        .iter()
        .filter_map(|t| section.text_lower.find(t.as_str()))
        .min()
        .unwrap_or(0);
    let mut start = first.saturating_sub(90);
    while start > 0 && !section.text.is_char_boundary(start) {
        start -= 1;
    }
    // Start at a word boundary where possible.
    if start > 0 {
        if let Some(space) = section.text[start..first].find(' ') {
            start += space + 1;
        }
    }
    let mut end = (first + 190).min(section.text.len());
    while end < section.text.len() && !section.text.is_char_boundary(end) {
        end += 1;
    }
    let mut text = section.text[start..end].to_string();
    if start > 0 {
        text = format!("…{text}");
    }
    if end < section.text.len() {
        text.push('…');
    }
    mark_terms(&text, terms)
}

pub fn search(query: &str) -> Vec<SearchHit> {
    let terms = query_terms(query);
    if terms.is_empty() {
        return Vec::new();
    }
    let manual = manual();
    let mut hits: Vec<SearchHit> = Vec::new();
    for section in &manual.sections {
        let chapter_title = &manual.chapters[section.chapter].title;
        let haystack = format!(
            "{} {} {}",
            chapter_title.to_lowercase(),
            section.heading.to_lowercase(),
            section.text_lower
        );
        if !terms.iter().all(|t| haystack.contains(t.as_str())) {
            continue;
        }
        let heading_lower = section.heading.to_lowercase();
        let mut score = 0usize;
        for term in &terms {
            if heading_lower.contains(term.as_str()) {
                score += 10;
            }
            if chapter_title.to_lowercase().contains(term.as_str()) {
                score += 5;
            }
            score += section.text_lower.matches(term.as_str()).count().min(8);
        }
        let base = chapter_url(CHAPTERS[section.chapter].slug);
        let url = if section.anchor.is_empty() {
            format!("{base}?q={}", urlencoding(query))
        } else {
            format!("{base}?q={}#{}", urlencoding(query), section.anchor)
        };
        hits.push(SearchHit {
            chapter: chapter_title.clone(),
            chapter_url: base,
            section: section.heading.clone(),
            url,
            snippet_html: snippet(section, &terms),
            score,
        });
    }
    hits.sort_by_key(|a| std::cmp::Reverse(a.score));
    hits.truncate(30);
    hits
}

fn urlencoding(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(serde::Deserialize)]
pub struct SearchQuery {
    pub q: Option<String>,
}

fn clean_query(q: &Option<String>) -> String {
    q.as_deref()
        .unwrap_or("")
        .trim()
        .chars()
        .take(200)
        .collect()
}

pub async fn help_search_api(Query(params): Query<SearchQuery>) -> Json<Vec<SearchHit>> {
    Json(search(&clean_query(&params.q)))
}

pub async fn help_search_page(Query(params): Query<SearchQuery>) -> Html<String> {
    let query = clean_query(&params.q);
    let hits = search(&query);
    let mut body = format!(
        "<article class=\"help\"><h1>Search the manual</h1>\
         <p>{} result{} for <b>{}</b>.</p></article>",
        hits.len(),
        if hits.len() == 1 { "" } else { "s" },
        esc(&query)
    );
    if hits.is_empty() && !query.is_empty() {
        body.push_str(
            "<p class=\"muted\">Nothing matched every word. Try fewer or \
             different words, or browse the chapters.</p>",
        );
    }
    for hit in &hits {
        body.push_str(&format!(
            "<a class=\"help-result\" href=\"{}\"><span class=\"where\">{} › {}</span>\
             <div class=\"snippet\">{}</div></a>",
            esc(&hit.url),
            esc(&hit.chapter),
            esc(&hit.section),
            hit.snippet_html
        ));
    }
    Html(page_shell("Search", None, &body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chapter_renders_with_title_and_toc() {
        let manual = manual();
        assert_eq!(manual.chapters.len(), CHAPTERS.len());
        for (chapter, rendered) in CHAPTERS.iter().zip(&manual.chapters) {
            assert!(!rendered.title.is_empty(), "{} has no title", chapter.file);
            assert!(rendered.html.contains("<h1"), "{} has no h1", chapter.file);
            assert!(!rendered.toc.is_empty(), "{} has no TOC", chapter.file);
        }
    }

    #[test]
    fn cross_chapter_links_are_rewritten_to_help_routes() {
        let manual = manual();
        for rendered in &manual.chapters {
            for href in hrefs(&rendered.html) {
                assert!(
                    href.starts_with("http") || !href.contains(".md"),
                    "unrewritten .md link {href} in {}",
                    rendered.title
                );
            }
            assert!(
                !rendered.html.contains("screenshots/")
                    || rendered.html.contains("/help/screenshots/"),
                "unrewritten screenshot in {}",
                rendered.title
            );
        }
        // Spot checks: home links to chapters, anchors preserved,
        // screenshots embedded.
        let home = &manual.chapters[0].html;
        assert!(home.contains("href=\"/help/installation\""));
        assert!(home.contains("href=\"/help/installation#docker\""));
        let quick = &manual.chapters[2].html;
        assert!(quick.contains("src=\"/help/screenshots/dashboard.png\""));
        // Prev/next footer links from the markdown itself.
        assert!(quick.contains("href=\"/help\""));
        assert!(quick.contains("href=\"/help/configuration\""));
    }

    #[test]
    fn heading_anchors_match_github_slugs() {
        assert_eq!(
            slugify("Phones on HTTPS, TVs on HTTP"),
            "phones-on-https-tvs-on-http"
        );
        assert_eq!(slugify("1. Start the server"), "1-start-the-server");
        assert_eq!(slugify("Data & backups"), "data--backups");
        // Every in-page anchor link in the rendered manual resolves
        // to an id on the same page, and every cross-chapter anchor
        // resolves in its chapter.
        let manual = manual();
        for (i, rendered) in manual.chapters.iter().enumerate() {
            for href in hrefs(&rendered.html) {
                if let Some(anchor) = href.strip_prefix('#') {
                    assert!(
                        rendered.html.contains(&format!("id=\"{anchor}\"")),
                        "chapter {i}: missing anchor #{anchor}"
                    );
                } else if let Some(rest) = href.strip_prefix("/help/") {
                    if let Some((slug, anchor)) = rest.split_once('#') {
                        let target = CHAPTERS.iter().position(|c| c.slug == slug).unwrap();
                        assert!(
                            manual.chapters[target]
                                .html
                                .contains(&format!("id=\"{anchor}\"")),
                            "chapter {i}: {href} anchor missing in target"
                        );
                    }
                }
            }
        }
    }

    fn hrefs(html: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = html;
        while let Some(pos) = rest.find("href=\"") {
            rest = &rest[pos + 6..];
            if let Some(end) = rest.find('"') {
                out.push(rest[..end].to_string());
                rest = &rest[end..];
            }
        }
        out
    }

    #[test]
    fn rewrite_dest_cases() {
        assert_eq!(rewrite_dest("01-installation.md"), "/help/installation");
        assert_eq!(rewrite_dest("README.md"), "/help");
        assert_eq!(
            rewrite_dest("08-credit-ledger.md#interest"),
            "/help/credit-ledger#interest"
        );
        assert_eq!(rewrite_dest("#docker"), "#docker");
        assert_eq!(
            rewrite_dest("screenshots/clock.png"),
            "/help/screenshots/clock.png"
        );
        assert_eq!(
            rewrite_dest("../packaging/README.md"),
            "https://github.com/slawlor/poker-clock/blob/main/packaging/README.md"
        );
        assert_eq!(
            rewrite_dest("https://example.com/x"),
            "https://example.com/x"
        );
        assert_eq!(rewrite_dest("javascript:alert(1)"), "#");
        assert_eq!(rewrite_dest("data:text/html,<script>"), "#");
    }

    #[test]
    fn raw_html_in_markdown_is_escaped_not_executed() {
        let (rendered, _) = render_chapter(
            "# Title\n\n<script>alert(1)</script>\n\nText <img src=x onerror=alert(2)> more.\n",
        );
        assert!(!rendered.html.contains("<script>"), "{}", rendered.html);
        assert!(!rendered.html.contains("<img src=x"), "{}", rendered.html);
        assert!(
            rendered.html.contains("&lt;script&gt;"),
            "{}",
            rendered.html
        );
    }

    #[test]
    fn search_finds_chapter_section_and_snippet() {
        let hits = search("interest");
        assert!(!hits.is_empty());
        assert!(
            hits.iter().any(|h| h.chapter_url == "/help/credit-ledger"),
            "credit chapter missing from interest results"
        );
        assert!(hits[0].snippet_html.contains("<mark>"));
        assert!(
            !hits[0].snippet_html.contains("<mark>Interest</mark><mark>"),
            "heading duplicated in snippet: {}",
            hits[0].snippet_html
        );
        assert!(hits.iter().all(|h| h.url.contains("?q=interest")));

        let hits = search("colour-up");
        assert!(hits.iter().any(|h| h.chapter_url == "/help/tournaments"));

        // AND semantics + no-result case.
        assert!(search("interest zzznotaword").is_empty());
        assert!(search("zzznotaword").is_empty());
        assert!(search("").is_empty());
        assert!(search("   ").is_empty());
    }

    #[test]
    fn search_snippet_escapes_html() {
        let section = Section {
            chapter: 0,
            heading: "x".into(),
            anchor: String::new(),
            text: "a <script> interest b".into(),
            text_lower: "a <script> interest b".into(),
        };
        let html = snippet(&section, &["interest".to_string()]);
        assert!(html.contains("&lt;script&gt;"), "{html}");
        assert!(html.contains("<mark>interest</mark>"), "{html}");
    }

    #[test]
    fn screenshots_referenced_by_chapters_are_embedded() {
        let manual = manual();
        for rendered in &manual.chapters {
            assert!(
                !rendered.html.contains("/docs/screenshots/"),
                "a screenshot fell back to GitHub instead of offline help"
            );
            let mut rest = rendered.html.as_str();
            while let Some(pos) = rest.find("/help/screenshots/") {
                rest = &rest[pos + "/help/screenshots/".len()..];
                let end = rest.find('"').unwrap();
                let name = &rest[..end];
                assert!(
                    SCREENSHOTS.iter().any(|(n, _)| *n == name),
                    "referenced screenshot {name} not embedded"
                );
                rest = &rest[end..];
            }
        }
    }
}
