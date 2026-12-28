//! Markdown for task descriptions and intent artifacts. `parse` turns a string into a small typed
//! tree (no HTML string is ever built: the parser's `html` writer is not compiled), and the view
//! layer maps that tree to Leptos nodes, so text is always a text node. The core of this file
//! (`parse`, `safe_href`, `plain_text`, `is_markdown`) depends on no UI crate and is tested natively.

use std::cell::Cell;
use std::iter::Peekable;

use crate::app::client::CopyButton;
use crate::app::images::{hub_image_id, HubImage};
use crate::app::mermaid::MermaidBlock;
use crate::app::ui;
use leptos::prelude::*;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser as MdParser, Tag, TagEnd};

/// A document over this many bytes is shown as raw text ("Too large to preview").
pub const MAX_PREVIEW_BYTES: usize = 512 * 1024;
/// Container nesting (quotes, list items, emphasis, links) kept as structure; deeper content is
/// flattened to text so hostile input cannot overflow the stack.
pub const MAX_DEPTH: usize = 32;

/// A link target that passed `safe_href`. Only that function builds one, so an unchecked URL
/// cannot reach an `href`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafeHref(String);

impl SafeHref {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// `Some` for `http`, `https` and `mailto` (any case) and for scheme-less targets (relative
/// paths and `#fragments`); `None` for every other scheme and for control characters.
pub fn safe_href(target: &str) -> Option<SafeHref> {
    let target = target.trim();
    if target.chars().any(char::is_control) {
        return None;
    }
    let scheme_end = target
        .find([':', '/', '?', '#'])
        .filter(|&at| target[at..].starts_with(':'));
    if let Some(end) = scheme_end {
        let scheme = &target[..end];
        let allowed = ["http", "https", "mailto"];
        if !allowed.iter().any(|a| scheme.eq_ignore_ascii_case(a)) {
            return None;
        }
    }
    Some(SafeHref(target.to_owned()))
}

/// True for a path ending in `.md`, in any case.
pub fn is_markdown(path: &str) -> bool {
    path.len() >= 3
        && path
            .get(path.len() - 3..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".md"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Default,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Code(String),
    Emph(Vec<Inline>),
    Strong(Vec<Inline>),
    Strike(Vec<Inline>),
    Link {
        href: Option<SafeHref>,
        /// The target as written, shown when the link is rejected.
        target: String,
        children: Vec<Inline>,
    },
    Image {
        alt: String,
        href: Option<SafeHref>,
    },
    /// An image that a person added to the hub.
    HubImage {
        alt: String,
        id: String,
    },
    SoftBreak,
    HardBreak,
    Task(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        inlines: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Quote(Vec<Block>),
    Table {
        aligns: Vec<Align>,
        head: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Code {
        lang: Option<String>,
        text: String,
    },
    Mermaid {
        source: String,
    },
    RawHtml(String),
    Rule,
}

/// The document as a typed tree. Raw HTML is kept as text, never as markup.
pub fn parse(src: &str) -> Vec<Block> {
    let mut walker = Walker {
        events: MdParser::new_ext(src, options()).peekable(),
    };
    walker.blocks(0)
}

fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
}

/// The text of the document without Markdown symbols, blocks joined by single spaces and cut at
/// `max_chars` characters (the board card excerpt).
pub fn plain_text(src: &str, max_chars: usize) -> String {
    let mut text = String::new();
    for event in MdParser::new_ext(src, options()) {
        match event {
            Event::Text(t) | Event::Code(t) => text.push_str(&t),
            Event::SoftBreak | Event::HardBreak | Event::Rule => text.push(' '),
            Event::End(end) if !is_inline_end(end) => text.push(' '),
            _ => {}
        }
        if text.len() > max_chars.saturating_mul(4) {
            break;
        }
    }
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(max_chars).collect()
}

fn is_inline_end(end: TagEnd) -> bool {
    matches!(
        end,
        TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image
    )
}

fn is_inline_event(event: &Event) -> bool {
    match event {
        Event::Text(_)
        | Event::Code(_)
        | Event::InlineHtml(_)
        | Event::InlineMath(_)
        | Event::DisplayMath(_)
        | Event::FootnoteReference(_)
        | Event::SoftBreak
        | Event::HardBreak
        | Event::TaskListMarker(_) => true,
        Event::Start(tag) => matches!(
            tag,
            Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. }
        ),
        _ => false,
    }
}

struct Walker<'a> {
    events: Peekable<MdParser<'a>>,
}

impl Walker<'_> {
    fn next_is_inline(&mut self) -> bool {
        self.events.peek().is_some_and(is_inline_event)
    }

    fn at_end_of_container(&mut self) -> bool {
        matches!(self.events.peek(), None | Some(Event::End(_)))
    }

    /// Blocks up to (not including) the enclosing container's end event.
    fn blocks(&mut self, depth: usize) -> Vec<Block> {
        let mut out = Vec::new();
        while !self.at_end_of_container() {
            if self.next_is_inline() {
                // A tight list item holds its text without a paragraph.
                out.push(Block::Paragraph(self.inlines(depth)));
                continue;
            }
            match self.events.next() {
                Some(Event::Start(tag)) => out.extend(self.block(tag, depth)),
                Some(Event::Rule) => out.push(Block::Rule),
                Some(Event::Html(html)) => out.push(Block::RawHtml(html.into_string())),
                _ => {}
            }
        }
        out
    }

    fn block(&mut self, tag: Tag, depth: usize) -> Option<Block> {
        Some(match tag {
            Tag::Paragraph => Block::Paragraph(self.inline_run(depth)),
            Tag::Heading { level, .. } => Block::Heading {
                level: level as u8,
                inlines: self.inline_run(depth),
            },
            Tag::BlockQuote(_) => Block::Quote(self.nested_blocks(depth)),
            Tag::CodeBlock(kind) => self.code_block(kind),
            Tag::HtmlBlock => Block::RawHtml(self.flatten()),
            Tag::List(start) => self.list(start, depth),
            Tag::Table(aligns) => self.table(&aligns, depth),
            _ => {
                let text = self.flatten();
                if text.trim().is_empty() {
                    return None;
                }
                Block::Paragraph(vec![Inline::Text(text)])
            }
        })
    }

    fn code_block(&mut self, kind: CodeBlockKind) -> Block {
        let text = self.flatten();
        let CodeBlockKind::Fenced(info) = kind else {
            return Block::Code { lang: None, text };
        };
        let lang = info.split_whitespace().next();
        if lang.is_some_and(|l| l.eq_ignore_ascii_case("mermaid")) {
            return Block::Mermaid { source: text };
        }
        Block::Code {
            lang: lang.map(str::to_owned),
            text,
        }
    }

    fn list(&mut self, start: Option<u64>, depth: usize) -> Block {
        let mut items = Vec::new();
        while matches!(self.events.peek(), Some(Event::Start(Tag::Item))) {
            self.events.next();
            items.push(self.nested_blocks(depth));
        }
        self.events.next();
        Block::List { start, items }
    }

    fn table(&mut self, aligns: &[Alignment], depth: usize) -> Block {
        let aligns = aligns
            .iter()
            .map(|a| match a {
                Alignment::None => Align::Default,
                Alignment::Left => Align::Left,
                Alignment::Center => Align::Center,
                Alignment::Right => Align::Right,
            })
            .collect();
        let mut head = Vec::new();
        let mut rows = Vec::new();
        while let Some(Event::Start(tag)) = self.events.peek() {
            let is_head = matches!(tag, Tag::TableHead);
            self.events.next();
            let cells = self.cells(depth);
            if is_head {
                head = cells;
            } else {
                rows.push(cells);
            }
        }
        self.events.next();
        Block::Table { aligns, head, rows }
    }

    /// The cells of a table head or row, then its end event.
    fn cells(&mut self, depth: usize) -> Vec<Vec<Inline>> {
        let mut cells = Vec::new();
        while matches!(self.events.peek(), Some(Event::Start(Tag::TableCell))) {
            self.events.next();
            cells.push(self.nested_inlines(depth));
        }
        self.events.next();
        cells
    }

    /// Inline events up to a block boundary (the caller consumes the end event, if any).
    fn inlines(&mut self, depth: usize) -> Vec<Inline> {
        let mut out = Vec::new();
        while self.next_is_inline() {
            match self.events.next() {
                Some(Event::Start(tag)) => out.push(self.span(tag, depth)),
                Some(event) => out.extend(Self::leaf(event)),
                None => break,
            }
        }
        out
    }

    fn inline_run(&mut self, depth: usize) -> Vec<Inline> {
        let inlines = self.inlines(depth);
        self.events.next();
        inlines
    }

    fn leaf(event: Event) -> Option<Inline> {
        Some(match event {
            Event::Text(t)
            | Event::InlineHtml(t)
            | Event::InlineMath(t)
            | Event::DisplayMath(t)
            | Event::FootnoteReference(t) => Inline::Text(t.into_string()),
            Event::Code(t) => Inline::Code(t.into_string()),
            Event::SoftBreak => Inline::SoftBreak,
            Event::HardBreak => Inline::HardBreak,
            Event::TaskListMarker(done) => Inline::Task(done),
            _ => return None,
        })
    }

    fn span(&mut self, tag: Tag, depth: usize) -> Inline {
        match tag {
            Tag::Emphasis => Inline::Emph(self.nested_inlines(depth)),
            Tag::Strong => Inline::Strong(self.nested_inlines(depth)),
            Tag::Link { dest_url, .. } => Inline::Link {
                href: safe_href(&dest_url),
                target: dest_url.into_string(),
                children: self.nested_inlines(depth),
            },
            Tag::Image { dest_url, .. } => match hub_image_id(&dest_url) {
                Some(id) => Inline::HubImage {
                    id: id.to_owned(),
                    alt: self.flatten(),
                },
                None => Inline::Image {
                    href: safe_href(&dest_url),
                    alt: self.flatten(),
                },
            },
            // `is_inline_event` admits nothing else but strikethrough.
            _ => Inline::Strike(self.nested_inlines(depth)),
        }
    }

    /// The content of a span or cell whose start event was just read, through its end event.
    fn nested_inlines(&mut self, depth: usize) -> Vec<Inline> {
        if depth + 1 >= MAX_DEPTH {
            return vec![Inline::Text(self.flatten())];
        }
        self.inline_run(depth + 1)
    }

    /// The content of a container whose start event was just read, through its end event.
    fn nested_blocks(&mut self, depth: usize) -> Vec<Block> {
        if depth + 1 >= MAX_DEPTH {
            return vec![Block::Paragraph(vec![Inline::Text(self.flatten())])];
        }
        let blocks = self.blocks(depth + 1);
        self.events.next();
        blocks
    }

    /// The text of everything up to the end event that closes the container just opened.
    fn flatten(&mut self) -> String {
        let mut text = String::new();
        let mut open = 1usize;
        for event in self.events.by_ref() {
            match event {
                Event::Start(_) => open += 1,
                Event::End(_) => {
                    open -= 1;
                    if open == 0 {
                        break;
                    }
                }
                Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => {
                    text.push_str(&t);
                }
                Event::SoftBreak | Event::HardBreak => text.push(' '),
                _ => {}
            }
        }
        text
    }
}

/// Whether a Markdown document is shown rendered or as its raw text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdView {
    Preview,
    Source,
}

/// Provides the one in-memory Preview/Source choice, shared by every document on the page.
pub fn provide_md_view() {
    provide_context(RwSignal::new(MdView::Preview));
}

fn use_md_view() -> RwSignal<MdView> {
    use_context().unwrap_or_else(|| RwSignal::new(MdView::Preview))
}

/// The Preview / Source switch (the `.tabs` group pattern).
#[component]
pub fn ViewToggle() -> impl IntoView {
    let view = use_md_view();
    let button = move |to: MdView, label: &'static str| {
        ui! {
            <button type="button" aria-pressed=move || (view.get() == to).to_string() on:click=move |_| view.set(to)>{label}</button>
        }
    };
    ui! {
        <div class="tabs" role="group" aria-label="Markdown view">
            {button(MdView::Preview, "Preview")}{button(MdView::Source, "Source")}
        </div>
    }
}

/// A document body: rendered Markdown in Preview when `markdown` is set and the text is within
/// `MAX_PREVIEW_BYTES`, otherwise the raw text in a `<pre>`.
#[component]
pub fn DocBody(#[prop(into)] text: String, markdown: bool) -> impl IntoView {
    let view = use_md_view();
    let too_large = text.len() > MAX_PREVIEW_BYTES;
    move || {
        let preview = markdown && view.get() == MdView::Preview;
        if preview && !too_large {
            return ui! { <MarkdownDoc text=text.clone()/> }.into_any();
        }
        let notice = (preview && too_large)
            .then(|| ui! { <p class="m-0 mb-2 text-xs text-muted" role="status">"Too large to preview"</p> });
        ui! {
            {notice}
            <pre class="m-0 text-sm whitespace-pre-wrap">{text.clone()}</pre>
        }
        .into_any()
    }
}

/// A Markdown document as Leptos nodes. Every string below becomes a text node or an attribute
/// value; no HTML is parsed or injected. With `copy`, each code block has a copy button, and the
/// keyboard can scroll code and tables.
#[component]
pub fn MarkdownDoc(#[prop(into)] text: String, #[prop(optional)] copy: bool) -> impl IntoView {
    let count = CodeCount::default();
    let blocks = blocks_view(&parse(&text), copy.then_some(&count));
    ui! { <div class="md">{blocks}</div> }
}

/// Numbers the code blocks of a document, at any depth, for the names of their copy buttons.
#[derive(Default)]
struct CodeCount(Cell<usize>);

impl CodeCount {
    fn next(&self) -> usize {
        self.0.set(self.0.get() + 1);
        self.0.get()
    }
}

/// `copy` is there when the document has copy buttons.
fn block_view(block: &Block, copy: Option<&CodeCount>) -> AnyView {
    match block {
        Block::Heading { level, inlines } => heading_view(*level, inlines),
        Block::Paragraph(inlines) => ui! { <p>{inlines_view(inlines)}</p> }.into_any(),
        Block::List { start, items } => list_view(*start, items, copy),
        Block::Quote(blocks) => {
            ui! { <blockquote>{blocks_view(blocks, copy)}</blockquote> }.into_any()
        }
        Block::Table { aligns, head, rows } => table_view(aligns, head, rows, copy.is_some()),
        Block::Code { lang, text } => {
            let class = lang.as_ref().map(|l| format!("language-{l}"));
            let Some(count) = copy else {
                return ui! { <pre class="md-code"><code class=class>{text.clone()}</code></pre> }
                    .into_any();
            };
            let name = format!("Copy code block {}", count.next());
            ui! {
                <div class="md-copy">
                    <div class="md-copy-bar">
                        <span class="flex-1">{lang.clone().unwrap_or_else(|| "text".to_owned())}</span>
                        <CopyButton label="Copy" name text=text.clone()/>
                    </div>
                    <pre class="md-code" tabindex="0"><code class=class>{text.clone()}</code></pre>
                </div>
            }
            .into_any()
        }
        Block::Mermaid { source } => mermaid_view(source),
        Block::RawHtml(html) => ui! { <pre class="md-raw">{html.clone()}</pre> }.into_any(),
        Block::Rule => ui! { <hr/> }.into_any(),
    }
}

fn blocks_view(blocks: &[Block], copy: Option<&CodeCount>) -> AnyView {
    let views = blocks.iter().map(|block| block_view(block, copy));
    views.collect_view().into_any()
}

fn inlines_view(inlines: &[Inline]) -> AnyView {
    inlines.iter().map(inline_view).collect_view().into_any()
}

/// The document title `#` is the page's `h2` under the app's own `h1`; deeper levels stop at `h6`.
fn heading_view(level: u8, inlines: &[Inline]) -> AnyView {
    let content = inlines_view(inlines);
    match level {
        1 => ui! { <h2>{content}</h2> }.into_any(),
        2 => ui! { <h3>{content}</h3> }.into_any(),
        3 => ui! { <h4>{content}</h4> }.into_any(),
        4 => ui! { <h5>{content}</h5> }.into_any(),
        _ => ui! { <h6>{content}</h6> }.into_any(),
    }
}

fn list_view(start: Option<u64>, items: &[Vec<Block>], copy: Option<&CodeCount>) -> AnyView {
    let items = items
        .iter()
        .map(|item| ui! { <li>{blocks_view(item, copy)}</li> })
        .collect_view();
    match start {
        Some(start) => ui! { <ol start=start.to_string()>{items}</ol> }.into_any(),
        None => ui! { <ul>{items}</ul> }.into_any(),
    }
}

/// `scrolls`: the keyboard reaches the table to scroll it.
fn table_view(
    aligns: &[Align],
    head: &[Vec<Inline>],
    rows: &[Vec<Vec<Inline>>],
    scrolls: bool,
) -> AnyView {
    let align_class = |column: usize| match aligns.get(column) {
        Some(Align::Left) => Some("md-left"),
        Some(Align::Center) => Some("md-center"),
        Some(Align::Right) => Some("md-right"),
        _ => None,
    };
    let head = head
        .iter()
        .enumerate()
        .map(|(i, cell)| ui! { <th class=align_class(i)>{inlines_view(cell)}</th> })
        .collect_view();
    let rows = rows
        .iter()
        .map(|row| {
            let cells = row
                .iter()
                .enumerate()
                .map(|(i, cell)| ui! { <td class=align_class(i)>{inlines_view(cell)}</td> })
                .collect_view();
            ui! { <tr>{cells}</tr> }
        })
        .collect_view();
    ui! {
        <div class="md-table" tabindex=scrolls.then_some("0") role=scrolls.then_some("region") aria-label=scrolls.then_some("Table")>
            <table>
                <thead><tr>{head}</tr></thead>
                <tbody>{rows}</tbody>
            </table>
        </div>
    }
    .into_any()
}

fn mermaid_view(source: &str) -> AnyView {
    ui! { <MermaidBlock source=source.to_owned()/> }.into_any()
}

fn inline_view(inline: &Inline) -> AnyView {
    match inline {
        Inline::Text(t) => t.clone().into_any(),
        Inline::Code(t) => ui! { <code>{t.clone()}</code> }.into_any(),
        Inline::Emph(c) => ui! { <em>{inlines_view(c)}</em> }.into_any(),
        Inline::Strong(c) => ui! { <strong>{inlines_view(c)}</strong> }.into_any(),
        Inline::Strike(c) => ui! { <del>{inlines_view(c)}</del> }.into_any(),
        Inline::Link {
            href,
            target,
            children,
        } => match href {
            Some(href) => ui! {
                <a href=href.as_str().to_owned() target="_blank" rel="noopener noreferrer">{inlines_view(children)}</a>
            }
            .into_any(),
            None => ui! { <span class="md-nolink" title=target.clone()>{inlines_view(children)}</span> }
                .into_any(),
        },
        Inline::HubImage { alt, id } => {
            ui! { <HubImage id=id.clone() name=alt.clone()/> }.into_any()
        }
        // Other images are never fetched: the alt text stands in, with the address as a checked link.
        Inline::Image { alt, href } => {
            let link = href.as_ref().map(|href| {
                let address = href.as_str();
                ui! {
                    " "<a href=address.to_owned() target="_blank" rel="noopener noreferrer">{address.to_owned()}</a>
                }
            });
            ui! { <span class="md-img">{format!("Image: {alt}")}{link}</span> }.into_any()
        }
        Inline::SoftBreak => " ".into_any(),
        Inline::HardBreak => ui! { <br/> }.into_any(),
        Inline::Task(done) => {
            let label = if *done { "done" } else { "not done" };
            ui! { <input type="checkbox" disabled checked=*done aria-label=label/> }.into_any()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Inline {
        Inline::Text(s.to_owned())
    }

    fn quote_depth(blocks: &[Block]) -> usize {
        match blocks {
            [Block::Quote(inner)] => 1 + quote_depth(inner),
            _ => 0,
        }
    }

    #[test]
    fn parse_headings_keep_their_level() {
        let blocks = parse("# One\n\n### Three");

        assert_eq!(
            blocks,
            vec![
                Block::Heading {
                    level: 1,
                    inlines: vec![text("One")]
                },
                Block::Heading {
                    level: 3,
                    inlines: vec![text("Three")]
                },
            ]
        );
    }

    #[test]
    fn parse_inline_styles_nest() {
        let blocks = parse("a *b* **c** ~~d~~ `e`");

        let Block::Paragraph(inlines) = &blocks[0] else {
            panic!("{blocks:?}");
        };
        assert!(inlines.contains(&Inline::Emph(vec![text("b")])));
        assert!(inlines.contains(&Inline::Strong(vec![text("c")])));
        assert!(inlines.contains(&Inline::Strike(vec![text("d")])));
        assert!(inlines.contains(&Inline::Code("e".to_owned())));
    }

    #[test]
    fn parse_nested_lists_keep_structure_and_start() {
        let blocks = parse("3. a\n   - b\n4. c");

        let Block::List { start, items } = &blocks[0] else {
            panic!("{blocks:?}");
        };
        assert_eq!(*start, Some(3));
        assert_eq!(items.len(), 2);
        assert!(
            matches!(items[0][1], Block::List { start: None, .. }),
            "{items:?}"
        );
    }

    #[test]
    fn parse_tables_keep_alignment_head_and_rows() {
        let blocks = parse("| a | b |\n|:--|--:|\n| 1 | 2 |");

        assert_eq!(
            blocks,
            vec![Block::Table {
                aligns: vec![Align::Left, Align::Right],
                head: vec![vec![text("a")], vec![text("b")]],
                rows: vec![vec![vec![text("1")], vec![text("2")]]],
            }]
        );
    }

    #[test]
    fn parse_task_items_carry_their_state() {
        let blocks = parse("- [x] done\n- [ ] todo");

        let Block::List { items, .. } = &blocks[0] else {
            panic!("{blocks:?}");
        };
        assert_eq!(
            items[0],
            vec![Block::Paragraph(vec![Inline::Task(true), text("done")])]
        );
        assert_eq!(
            items[1],
            vec![Block::Paragraph(vec![Inline::Task(false), text("todo")])]
        );
    }

    #[test]
    fn parse_code_quote_and_rule_blocks() {
        let blocks = parse("> q\n\n```rust\nfn x() {}\n```\n\n---");

        assert!(matches!(blocks[0], Block::Quote(_)));
        assert_eq!(
            blocks[1],
            Block::Code {
                lang: Some("rust".to_owned()),
                text: "fn x() {}\n".to_owned()
            }
        );
        assert_eq!(blocks[2], Block::Rule);
    }

    #[test]
    fn parse_mermaid_fence_matches_first_word_in_any_case() {
        for info in ["mermaid", "Mermaid title", "MERMAID"] {
            let blocks = parse(&format!("```{info}\ngraph TD\n```"));

            assert_eq!(
                blocks,
                vec![Block::Mermaid {
                    source: "graph TD\n".to_owned()
                }],
                "{info}"
            );
        }
        assert!(matches!(
            parse("```mermaidx\na\n```")[0],
            Block::Code { .. }
        ));
    }

    #[test]
    fn parse_raw_html_stays_text() {
        let blocks = parse("<script>x</script>\n\nhi <b>there</b>");

        assert!(
            matches!(&blocks[0], Block::RawHtml(h) if h.contains("<script>")),
            "{blocks:?}"
        );
        let Block::Paragraph(inlines) = &blocks[1] else {
            panic!("{blocks:?}");
        };
        assert!(inlines.contains(&text("<b>")), "{inlines:?}");
    }

    #[test]
    fn parse_images_keep_alt_text_and_checked_href() {
        let blocks = parse("![logo](a.png)");

        assert_eq!(
            blocks,
            vec![Block::Paragraph(vec![Inline::Image {
                alt: "logo".to_owned(),
                href: safe_href("a.png"),
            }])]
        );
    }

    #[test]
    fn safe_href_accepts_only_http_https_mailto() {
        for bad in [
            "javascript:alert(1)",
            " JaVaScRiPt:x",
            "data:text/html,x",
            "vbscript:x",
            "java\tscript:x",
        ] {
            assert_eq!(safe_href(bad), None, "{bad}");
        }
        for good in [
            "HTTPS:example.com",
            "http:example.com",
            "mailto:a@b.c",
            "#x",
            "/a",
            "a/b:c",
        ] {
            assert_eq!(
                safe_href(good).as_ref().map(SafeHref::as_str),
                Some(good),
                "{good}"
            );
        }
    }

    #[test]
    fn plain_text_strips_markup() {
        assert_eq!(
            plain_text("# Requirements\n\n- a\n- **b**", 300),
            "Requirements a b"
        );
    }

    #[test]
    fn plain_text_cuts_at_the_character_cap() {
        let long = "word ".repeat(200);

        assert_eq!(plain_text(&long, 300).chars().count(), 300);
        assert_eq!(plain_text("é".repeat(10).as_str(), 3), "ééé");
    }

    #[test]
    fn is_markdown_matches_md_suffix_case_insensitively() {
        assert!(is_markdown("a/spec.md") && is_markdown("SPEC.MD"));
        assert!(!is_markdown("a.txt") && !is_markdown("md") && !is_markdown("é.mdx"));
    }

    #[test]
    fn parse_deep_nesting_is_capped_without_overflow() {
        let handle = std::thread::spawn(|| {
            let deep = format!("{} deep", ">".repeat(100));
            let blocks = parse(&deep);
            (quote_depth(&blocks), blocks)
        });

        let (depth, blocks) = handle.join().expect("no stack overflow");

        assert_eq!(depth, MAX_DEPTH);
        assert!(format!("{blocks:?}").contains("deep"));
    }

    #[test]
    fn heading_attributes_are_ignored() {
        let blocks = parse("# T {#x .y}");

        assert_eq!(
            blocks,
            vec![Block::Heading {
                level: 1,
                inlines: vec![text("T {#x .y}")]
            }]
        );
    }

    /// An `https` URL for `rest` (the app sources may hold no URL literal; see `app_sources_are_csp_safe`).
    fn https(rest: &str) -> String {
        format!("{}://{rest}", "https")
    }

    fn render_md(src: &str) -> String {
        let src = src.to_owned();
        crate::app::render(crate::app::Mode::Hub, move || {
            ui! { <MarkdownDoc text=src/> }
        })
    }

    #[test]
    fn renders_core_elements() {
        let html = render_md(&format!(
            "## Title\n\n- item\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n**bold** [x]({}) ~~gone~~\n\n```\ncode\n```\n\n- [x] done",
            https("example.com")
        ));

        for el in [
            "<h3",
            "<ul",
            "<li",
            "<table",
            "<th",
            "<strong",
            format!("<a href=\"{}\"", https("example.com")).as_str(),
            "<pre",
            "<code",
            "<del",
        ] {
            assert!(html.contains(el), "{el}: {html}");
        }
        assert!(
            html.contains("type=\"checkbox\"") && html.contains("disabled"),
            "{html}"
        );
        for raw in ["## ", "- item", "**", "|---", "```"] {
            assert!(!html.contains(raw), "{raw}: {html}");
        }
    }

    const CODE_AND_TABLE: &str =
        "- one\n\n  ```bash\n  ls\n  ```\n\n> ```\n> two\n> ```\n\n| a |\n|---|\n| 1 |\n\n```rust\nfn x() {}\n```";

    /// The other pages show documents without copy buttons.
    #[test]
    fn markdown_without_copy_is_unchanged() {
        let html = render_md(CODE_AND_TABLE);

        assert!(
            html.contains(
                "<pre class=\"md-code ui\"><code class=\"language-bash ui\">ls\n</code></pre>"
            ),
            "{html}"
        );
        assert!(html.contains("<div class=\"md-table ui\"><table"), "{html}");
        for new in ["<button", "tabindex", "md-copy", "role="] {
            assert!(!html.contains(new), "{new}: {html}");
        }
    }

    #[test]
    fn markdown_with_copy_numbers_code_blocks() {
        let html = crate::app::render(crate::app::Mode::Hub, || {
            ui! { <MarkdownDoc text=CODE_AND_TABLE copy=true/> }
        });

        assert_eq!(html.matches("<button").count(), 3, "{html}");
        let at = |n: usize| {
            let name = format!("aria-label=\"Copy code block {n}\"");
            html.find(&name).unwrap_or_else(|| panic!("{name}: {html}"))
        };
        // The first is in a list, the second in a quote.
        assert!(at(1) < at(2) && at(2) < at(3), "{html}");
        // The table and the three code blocks can be scrolled with the keyboard.
        assert_eq!(html.matches("tabindex=\"0\"").count(), 4, "{html}");
        assert!(
            html.contains("role=\"region\" aria-label=\"Table\""),
            "{html}"
        );
    }

    #[test]
    fn unsafe_content_is_inert() {
        let html = render_md(
            "<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>\n\n[a](javascript:alert(1)) [b](data:text/html,x) [c](vbscript:x)\n\n# T {#x}",
        );

        assert!(html.contains("&lt;script&gt;"), "{html}");
        assert!(
            !html.contains("<script") && !html.contains("<img") && !html.contains("onerror=\""),
            "{html}"
        );
        assert_eq!(html.matches("md-nolink").count(), 3, "{html}");
        assert!(
            !html.contains("href=\"javascript:") && !html.contains("href=\"data:"),
            "{html}"
        );
        assert!(!html.contains("id=\"x\""), "{html}");
    }

    #[test]
    fn images_are_not_fetched() {
        let logo = https("example.com/logo.png");
        let html = render_md(&format!("![logo]({logo})"));

        assert!(!html.contains("<img"), "{html}");
        assert!(html.contains("Image: logo"), "{html}");
        assert!(html.contains(&format!("href=\"{logo}\"")), "{html}");
        assert!(html.contains("rel=\"noopener noreferrer\""), "{html}");
    }

    /// AC4: only the hub's own images are loaded, by a valid id.
    #[test]
    fn only_hub_images_are_loaded() {
        assert_eq!(
            parse("![a.png](hub-image:7f3a9c21)"),
            vec![Block::Paragraph(vec![Inline::HubImage {
                alt: "a.png".to_owned(),
                id: "7f3a9c21".to_owned()
            }])]
        );
        assert!(render_md("![a.png](hub-image:7f3a9c21)").contains("class=\"hub-img"));
        for other in [
            https("example.com/a.png"),
            "hub-image:../../x".to_owned(),
            "hub-image:".to_owned(),
            "HUB-IMAGE:7f3a9c21".to_owned(),
            "/api/images/7f3a9c21".to_owned(),
            "data:image/png;base64,AAAA".to_owned(),
        ] {
            let html = render_md(&format!("![a.png]({other})"));
            assert!(!html.contains("hub-img"), "{other}: {html}");
            assert!(html.contains("Image: a.png"), "{other}: {html}");
        }
    }

    fn render_with(view: MdView, body: impl Fn() -> AnyView + Send + 'static) -> String {
        crate::app::render(crate::app::Mode::Hub, move || {
            provide_context(RwSignal::new(view));
            body()
        })
    }

    #[test]
    fn limits() {
        let big = format!("# Big\n\n{}", "x".repeat(600 * 1024));
        let html = render_with(MdView::Preview, move || {
            ui! { <DocBody text=big.clone() markdown=true/> }.into_any()
        });
        assert!(html.contains("Too large to preview"), "{}", &html[..300]);
        assert!(
            html.contains("<pre class=\"m-0 text-sm whitespace-pre-wrap"),
            "raw pre"
        );
        assert!(!html.contains("<h2"), "not rendered");

        let handle = std::thread::spawn(|| render_md(&format!("{} deep", ">".repeat(100))));
        let html = handle.join().expect("no stack overflow");
        let quotes = html.matches("<blockquote").count();
        assert!((1..=MAX_DEPTH).contains(&quotes), "{quotes}");
    }

    #[test]
    fn doc_body_source_view_shows_escaped_raw_text() {
        let html = render_with(MdView::Source, || {
            ui! { <DocBody text="## Design <b>".to_owned() markdown=true/> }.into_any()
        });

        assert!(html.contains("## Design &lt;b&gt;"), "{html}");
        assert!(
            !html.contains("<h3") && !html.contains("Too large"),
            "{html}"
        );
    }

    #[test]
    fn view_toggle_has_two_buttons_with_one_pressed() {
        let html = render_with(MdView::Preview, || ui! { <ViewToggle/> }.into_any());

        assert!(
            html.contains("role=\"group\"") && html.contains("aria-label=\"Markdown view\""),
            "{html}"
        );
        assert_eq!(html.matches("<button type=\"button\"").count(), 2, "{html}");
        assert_eq!(html.matches("aria-pressed=\"true\"").count(), 1, "{html}");
    }

    #[test]
    fn mermaid_block_ssr() {
        for info in ["mermaid", "Mermaid title"] {
            let html = render_md(&format!("```{info}\ngraph TD\n  A --> B\n```"));

            assert!(html.contains("data-state=\"pending\""), "{html}");
            assert!(html.contains("language-mermaid"), "{html}");
            assert!(html.contains("A --&gt; B"), "{html}");
            for banned in ["<iframe", "<script", "<svg"] {
                assert!(!html.contains(banned), "{banned}: {html}");
            }
        }
    }
}
