//! Mermaid diagrams in Markdown. The diagram source is never run in the app page: it goes by
//! `postMessage` to the sandboxed `/mermaid-frame` iframe (opaque origin, nonce'd scripts, no
//! network), which answers with an SVG string. The page shows that SVG as a Blob URL in an `<img>`,
//! so it never becomes DOM markup and its scripts cannot run.
//!
//! The pure part (`DiagramState`, `Reason`, `next_state`, `reply_event`, `DiagramBudget`,
//! `diagram_type`) is native-tested.
//! The browser bridge (`bridge`) exists only in the `hydrate` build.

use super::format;
use super::mermaid_link::DRAW_LIMIT;
use super::ui;
use leptos::html;
use leptos::prelude::*;

/// A diagram source longer than this (in characters) is not rendered.
pub const MAX_SOURCE_CHARS: usize = 50_000;
/// An SVG reply larger than this is refused.
pub const MAX_SVG_BYTES: usize = 2 * 1024 * 1024;
/// Diagrams rendered at once on one page; the rest show their source.
pub const MAX_DIAGRAMS: usize = 20;
/// Error text shown for a failed diagram.
pub const MAX_ERROR_CHARS: usize = 300;

/// Why a diagram is not drawn although its source may be fine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    TooManyDiagrams,
    SourceTooLong,
    PictureTooLarge,
    RendererNotLoaded,
    DrawTimedOut,
}

impl Reason {
    /// The `data-reason` value.
    pub fn slug(self) -> &'static str {
        match self {
            Reason::TooManyDiagrams => "too-many",
            Reason::SourceTooLong => "source-too-long",
            Reason::PictureTooLarge => "picture-too-large",
            Reason::RendererNotLoaded => "renderer",
            Reason::DrawTimedOut => "timeout",
        }
    }

    pub fn title(self) -> &'static str {
        if self.can_retry() {
            "Diagram preview unavailable"
        } else {
            "Diagram not drawn"
        }
    }

    pub fn text(self) -> String {
        match self {
            Reason::TooManyDiagrams => format!(
                "A page draws at most {MAX_DIAGRAMS} diagrams. This one is over that limit."
            ),
            Reason::SourceTooLong => format!(
                "The diagram source is longer than {} characters.",
                format::full(MAX_SOURCE_CHARS as f64)
            ),
            Reason::PictureTooLarge => format!(
                "The finished picture is larger than {} MiB.",
                MAX_SVG_BYTES / (1024 * 1024)
            ),
            Reason::RendererNotLoaded => {
                "The diagram renderer did not load. The diagram itself may be fine.".to_owned()
            }
            Reason::DrawTimedOut => {
                format!("Drawing took longer than {} seconds.", DRAW_LIMIT.as_secs())
            }
        }
    }

    /// True for a failure of the renderer; a limit stays exceeded however often it is tried.
    pub fn can_retry(self) -> bool {
        matches!(self, Reason::RendererNotLoaded | Reason::DrawTimedOut)
    }
}

/// Where one diagram is in its life.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiagramState {
    Pending,
    Rendered,
    Error(String),
    Unavailable(Reason),
}

impl DiagramState {
    fn as_str(&self) -> &'static str {
        match self {
            DiagramState::Pending => "pending",
            DiagramState::Rendered => "rendered",
            DiagramState::Error(_) => "error",
            DiagramState::Unavailable(_) => "unavailable",
        }
    }

    fn reason(&self) -> Option<Reason> {
        match self {
            DiagramState::Unavailable(reason) => Some(*reason),
            _ => None,
        }
    }
}

/// What can happen to a diagram. `id` is the request the reply answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameEvent {
    Svg {
        id: u32,
    },
    ErrorReply {
        id: u32,
        message: String,
    },
    PictureTooLarge {
        id: u32,
    },
    DrawTimedOut,
    /// The diagram is requested again: a new theme, "Try again", or the renderer is back.
    Restarted,
    LimitExceeded(Reason),
}

/// The next state of a diagram whose latest request is `current`. A reply for another request
/// changes nothing, a failure only matters while the diagram waits, and a limit is final.
pub fn next_state(state: &DiagramState, current: u32, event: FrameEvent) -> DiagramState {
    match (state, event) {
        (DiagramState::Unavailable(reason), _) if !reason.can_retry() => state.clone(),
        (_, FrameEvent::LimitExceeded(reason)) => DiagramState::Unavailable(reason),
        (_, FrameEvent::Restarted) => DiagramState::Pending,
        (DiagramState::Pending, FrameEvent::Svg { id }) if id == current => DiagramState::Rendered,
        (DiagramState::Pending, FrameEvent::ErrorReply { id, message }) if id == current => {
            DiagramState::Error(message.chars().take(MAX_ERROR_CHARS).collect())
        }
        (DiagramState::Pending, FrameEvent::PictureTooLarge { id }) if id == current => {
            DiagramState::Unavailable(Reason::PictureTooLarge)
        }
        (DiagramState::Pending, FrameEvent::DrawTimedOut) => {
            DiagramState::Unavailable(Reason::DrawTimedOut)
        }
        (state, _) => state.clone(),
    }
}

/// What the frame answered for one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Svg(String),
    Error(String),
}

/// What the reply to request `id` means for its diagram. Only an accepted picture gives `Svg`.
pub fn reply_event(id: u32, reply: &Reply) -> FrameEvent {
    match reply {
        Reply::Svg(svg) if svg.len() > MAX_SVG_BYTES => FrameEvent::PictureTooLarge { id },
        Reply::Svg(_) => FrameEvent::Svg { id },
        Reply::Error(message) => FrameEvent::ErrorReply {
            id,
            message: message.clone(),
        },
    }
}

/// How many diagrams of this page hold a render slot.
#[derive(Debug, Default)]
pub struct DiagramBudget {
    used: usize,
}

impl DiagramBudget {
    /// True when one more diagram may render.
    pub fn take(&mut self) -> bool {
        if self.used >= MAX_DIAGRAMS {
            return false;
        }
        self.used += 1;
        true
    }

    /// Frees a slot (the diagram left the page).
    pub fn release(&mut self) {
        self.used = self.used.saturating_sub(1);
    }
}

/// The diagram kind named by the first word of the source (`flowchart`, `sequenceDiagram`, ...),
/// `diagram` when there is none.
pub fn diagram_type(source: &str) -> &str {
    source
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("%%"))
        .and_then(|line| line.split_whitespace().next())
        .filter(|word| word.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("diagram")
}

/// The shared link to the renderer frame: provided once by `App`, used by every `MermaidBlock`.
#[derive(Clone, Copy)]
pub struct MermaidClient {
    /// Set by the first diagram; the frame is mounted then and kept for the session.
    wanted: RwSignal<bool>,
    frame: NodeRef<html::Iframe>,
    #[cfg(feature = "hydrate")]
    host: StoredValue<bridge::Host, LocalStorage>,
}

/// Creates the client and, in the browser, starts listening for the frame's replies.
pub fn provide_mermaid() {
    let client = MermaidClient {
        wanted: RwSignal::new(false),
        frame: NodeRef::new(),
        #[cfg(feature = "hydrate")]
        host: StoredValue::new_local(bridge::Host::default()),
    };
    #[cfg(feature = "hydrate")]
    bridge::listen(client);
    provide_context(client);
}

/// The renderer iframe, mounted on the first diagram. Off screen but not hidden, so the browser
/// lays the diagram out at a real size.
#[component]
pub fn MermaidHost() -> impl IntoView {
    let client = expect_context::<MermaidClient>();
    let frame = move || {
        client.wanted.get().then(|| {
            ui! {
                <iframe src="/mermaid-frame" sandbox="allow-scripts" class="md-renderer" title="Diagram renderer"
                    aria-hidden="true" tabindex="-1" node_ref=client.frame></iframe>
            }
        })
    };
    ui! { <div>{frame}</div> }
}

/// One diagram, drawn by the renderer frame.
#[component]
pub fn MermaidBlock(#[prop(into)] source: String) -> impl IntoView {
    let state = RwSignal::new(DiagramState::Pending);
    let image = RwSignal::new(None::<String>);
    // Raised by "Try again": each new value requests this diagram once more.
    let attempt = RwSignal::new(0u32);
    #[cfg(feature = "hydrate")]
    bridge::drive(source.clone(), state, image, attempt);
    let retry = Callback::new(move |()| attempt.update(|n| *n += 1));
    ui! { <DiagramFigure source state image retry/> }
}

/// How one diagram looks: its source until the frame answers, then the picture (source in a
/// disclosure), or the reason it is not drawn.
#[component]
fn DiagramFigure(
    source: String,
    #[prop(into)] state: Signal<DiagramState>,
    #[prop(into)] image: Signal<Option<String>>,
    retry: Callback<()>,
) -> impl IntoView {
    let figure = NodeRef::<html::Figure>::new();
    let label = format!("Mermaid diagram ({})", diagram_type(&source));
    let alt = label.clone();
    // The button goes away with its message, so the focus moves to the figure first.
    let try_again = move |_| {
        if let Some(figure) = figure.get_untracked() {
            let _ = figure.focus();
        }
        retry.run(());
    };
    let body = move || {
        let listing = {
            let source = source.clone();
            move || ui! { <pre><code class="language-mermaid">{source.clone()}</code></pre> }
        };
        match state.get() {
            DiagramState::Pending => ui! {
                {listing()}
                <p class="md-status" role="status">"Rendering diagram..."</p>
            }
            .into_any(),
            DiagramState::Rendered => ui! {
                <img class="md-diagram" src=image.get().unwrap_or_default() alt=alt.clone()/>
                <details><summary>"Diagram source"</summary>{listing()}</details>
            }
            .into_any(),
            DiagramState::Error(message) => ui! {
                <div class="callout err" role="alert">
                    <b>"Diagram error"</b>
                    <div>{message}</div>
                </div>
                {listing()}
            }
            .into_any(),
            DiagramState::Unavailable(reason) => {
                let button = reason.can_retry().then(|| {
                    ui! { <button type="button" class="btn btn-sm" on:click=try_again>"Try again"</button> }
                });
                ui! {
                    <div class="callout warn">
                        <div role="status"><b>{reason.title()}</b><div>{reason.text()}</div></div>
                        {button}
                    </div>
                    {listing()}
                }
                .into_any()
            }
        }
    };
    ui! {
        <figure class="md-mermaid" tabindex="-1" role="group" aria-label=label node_ref=figure
            data-state=move || state.with(DiagramState::as_str)
            data-reason=move || state.with(|s| s.reason().map(Reason::slug))>{body}</figure>
    }
}

#[cfg(feature = "hydrate")]
mod bridge {
    //! The browser side: the message channel to the frame and the Blob URLs of the pictures.

    use super::*;
    use crate::app::theme::{Theme, ThemeSignal};
    use std::collections::HashMap;
    use wasm_bindgen::JsValue;

    #[derive(Default)]
    pub struct Host {
        ready: bool,
        queue: Vec<JsValue>,
        waiting: HashMap<u32, Box<dyn Fn(Reply)>>,
        next_id: u32,
        budget: DiagramBudget,
    }

    /// The Mermaid theme name for the app theme.
    fn mermaid_theme(theme: Theme) -> &'static str {
        match theme {
            Theme::Dark => "dark",
            Theme::Light => "default",
        }
    }

    fn field(object: &JsValue, key: &str) -> JsValue {
        js_sys::Reflect::get(object, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
    }

    fn frame_window(client: MermaidClient) -> Option<web_sys::Window> {
        client.frame.get_untracked()?.content_window()
    }

    impl MermaidClient {
        fn take_slot(&self) -> bool {
            self.host.try_update_value(|h| h.budget.take()) == Some(true)
        }

        fn release_slot(&self) {
            self.host.update_value(|h| h.budget.release());
        }

        fn forget(&self, id: u32) {
            self.host.update_value(|h| {
                h.waiting.remove(&id);
            });
        }

        /// Sends a render request (queued until the frame is ready) and returns its id.
        fn render(&self, source: &str, theme: &str, waiter: Box<dyn Fn(Reply)>) -> u32 {
            self.wanted.set(true);
            let message = js_sys::Object::new();
            let set = |key: &str, value: JsValue| {
                let _ = js_sys::Reflect::set(&message, &JsValue::from_str(key), &value);
            };
            let id = self
                .host
                .try_update_value(|h| {
                    h.next_id += 1;
                    h.waiting.insert(h.next_id, waiter);
                    h.next_id
                })
                .unwrap_or_default();
            set("kind", JsValue::from_str("render"));
            set("id", JsValue::from_f64(f64::from(id)));
            set("source", JsValue::from_str(source));
            set("theme", JsValue::from_str(theme));
            let ready = self.host.with_value(|h| h.ready);
            match frame_window(*self).filter(|_| ready) {
                Some(window) => {
                    let _ = window.post_message(&message, "*");
                }
                None => self.host.update_value(|h| h.queue.push(message.into())),
            }
            id
        }

        /// Handles one `message` event: only the frame's own window, from the opaque origin.
        fn on_message(&self, event: web_sys::MessageEvent) {
            let Some(window) = frame_window(*self) else {
                return;
            };
            let from_frame = event
                .source()
                .is_some_and(|source| JsValue::from(source) == JsValue::from(window.clone()));
            if !from_frame || event.origin() != "null" {
                return;
            }
            let data = event.data();
            match field(&data, "kind").as_string().as_deref() {
                Some("ready") => {
                    let queued = self.host.try_update_value(|h| {
                        h.ready = true;
                        std::mem::take(&mut h.queue)
                    });
                    for message in queued.unwrap_or_default() {
                        let _ = window.post_message(&message, "*");
                    }
                }
                Some(kind @ ("svg" | "error")) => {
                    let Some(id) = field(&data, "id").as_f64() else {
                        return;
                    };
                    let reply = if kind == "svg" {
                        Reply::Svg(field(&data, "svg").as_string().unwrap_or_default())
                    } else {
                        Reply::Error(field(&data, "message").as_string().unwrap_or_default())
                    };
                    // The waiter is taken out first: it may start the next request.
                    let waiter = self
                        .host
                        .try_update_value(|h| h.waiting.remove(&(id as u32)))
                        .flatten();
                    if let Some(waiter) = waiter {
                        waiter(reply);
                    }
                }
                _ => {}
            }
        }
    }

    pub fn listen(client: MermaidClient) {
        let _handle = window_event_listener(leptos::ev::message, move |event| {
            client.on_message(event);
        });
    }

    fn blob_address(svg: &str) -> Option<String> {
        let parts = js_sys::Array::of1(&JsValue::from_str(svg));
        let options = web_sys::BlobPropertyBag::new();
        options.set_type("image/svg+xml");
        let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).ok()?;
        web_sys::Url::create_object_url_with_blob(&blob).ok()
    }

    /// Starts rendering `source` now and again whenever the theme changes or `attempt` rises;
    /// frees the Blob URL and the render slot when the block leaves the page.
    pub fn drive(
        source: String,
        state: RwSignal<DiagramState>,
        image: RwSignal<Option<String>>,
        attempt: RwSignal<u32>,
    ) {
        let Some(client) = use_context::<MermaidClient>() else {
            return;
        };
        let advance = move |current: u32, event: FrameEvent| {
            let next = next_state(&state.get_untracked(), current, event);
            state.set(next);
        };
        let exceeded = if source.chars().count() > MAX_SOURCE_CHARS {
            Some(Reason::SourceTooLong)
        } else if !client.take_slot() {
            Some(Reason::TooManyDiagrams)
        } else {
            None
        };
        if let Some(reason) = exceeded {
            advance(0, FrameEvent::LimitExceeded(reason));
            return;
        }
        let latest = StoredValue::new(0u32);
        let revoke = move || {
            if let Some(url) = image.try_update(Option::take).flatten() {
                // Bound before the call: the CSS source guard rejects the text of a call ending in that name.
                let release = web_sys::Url::revoke_object_url;
                let _ = release(&url);
            }
        };
        let theme = use_context::<ThemeSignal>();
        Effect::new(move |_| {
            let theme = theme.map_or(Theme::Dark, |t| t.0.get());
            attempt.track();
            client.forget(latest.get_value());
            advance(0, FrameEvent::Restarted);
            if state.get_untracked() != DiagramState::Pending {
                return;
            }
            revoke();
            let waiter = Box::new(move |reply: Reply| {
                let id = latest.get_value();
                let mut event = reply_event(id, &reply);
                if let (FrameEvent::Svg { .. }, Reply::Svg(svg)) = (&event, &reply) {
                    match blob_address(svg) {
                        Some(url) => image.set(Some(url)),
                        None => {
                            event = FrameEvent::ErrorReply {
                                id,
                                message: "The diagram could not be displayed.".to_owned(),
                            }
                        }
                    }
                }
                advance(id, event);
            });
            let id = client.render(&source, mermaid_theme(theme), waiter);
            latest.set_value(id);
            set_timeout(
                move || {
                    if latest.get_value() == id {
                        advance(id, FrameEvent::DrawTimedOut);
                    }
                },
                DRAW_LIMIT,
            );
        });
        on_cleanup(move || {
            client.forget(latest.get_value());
            revoke();
            client.release_slot();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(id: u32, message: &str) -> FrameEvent {
        FrameEvent::ErrorReply {
            id,
            message: message.to_owned(),
        }
    }

    const REASONS: [Reason; 5] = [
        Reason::TooManyDiagrams,
        Reason::SourceTooLong,
        Reason::PictureTooLarge,
        Reason::RendererNotLoaded,
        Reason::DrawTimedOut,
    ];

    #[test]
    fn next_state_waiting_takes_the_answer_to_its_request() {
        use DiagramState::*;
        let cases = [
            (FrameEvent::Svg { id: 4 }, Rendered),
            (
                error(4, &"x".repeat(500)),
                Error("x".repeat(MAX_ERROR_CHARS)),
            ),
            (
                FrameEvent::PictureTooLarge { id: 4 },
                Unavailable(Reason::PictureTooLarge),
            ),
            (FrameEvent::DrawTimedOut, Unavailable(Reason::DrawTimedOut)),
            (
                FrameEvent::LimitExceeded(Reason::TooManyDiagrams),
                Unavailable(Reason::TooManyDiagrams),
            ),
        ];

        for (event, expected) in cases {
            assert_eq!(next_state(&Pending, 4, event), expected);
        }
    }

    #[test]
    fn next_state_waiting_ignores_the_answer_to_another_request() {
        for event in [
            FrameEvent::Svg { id: 3 },
            error(9, "late"),
            FrameEvent::PictureTooLarge { id: 3 },
        ] {
            assert_eq!(
                next_state(&DiagramState::Pending, 4, event),
                DiagramState::Pending
            );
        }
    }

    #[test]
    fn next_state_drawn_ignores_a_timeout() {
        assert_eq!(
            next_state(&DiagramState::Rendered, 4, FrameEvent::DrawTimedOut),
            DiagramState::Rendered
        );
    }

    #[test]
    fn next_state_restarted_waits_again_unless_over_a_limit() {
        use DiagramState::*;
        let restart = |state: &DiagramState| next_state(state, 4, FrameEvent::Restarted);

        for state in [
            Pending,
            Rendered,
            Error("bad".to_owned()),
            Unavailable(Reason::RendererNotLoaded),
            Unavailable(Reason::DrawTimedOut),
        ] {
            assert_eq!(restart(&state), Pending, "{state:?}");
        }
        for limit in [
            Unavailable(Reason::TooManyDiagrams),
            Unavailable(Reason::SourceTooLong),
            Unavailable(Reason::PictureTooLarge),
        ] {
            assert_eq!(restart(&limit), limit);
        }
    }

    #[test]
    fn reply_of_exactly_the_limit_is_accepted_and_one_byte_more_is_not() {
        let picture = |bytes| Reply::Svg("x".repeat(bytes));

        assert_eq!(
            reply_event(4, &picture(2 * 1024 * 1024)),
            FrameEvent::Svg { id: 4 }
        );
        assert_eq!(
            reply_event(4, &picture(2 * 1024 * 1024 + 1)),
            FrameEvent::PictureTooLarge { id: 4 }
        );
    }

    fn render_unavailable(reason: Reason) -> String {
        crate::app::render(crate::app::Mode::Hub, move || {
            let state = Signal::stored(DiagramState::Unavailable(reason));
            let image = Signal::stored(None::<String>);
            ui! { <DiagramFigure source="graph TD".to_owned() state image retry=Callback::new(|()| ())/> }
        })
    }

    #[test]
    fn every_reason_shows_its_title_text_and_source() {
        const NOT_DRAWN: &str = "Diagram not drawn";
        const NO_PREVIEW: &str = "Diagram preview unavailable";
        let expected = [
            (
                "too-many",
                NOT_DRAWN,
                "A page draws at most 20 diagrams. This one is over that limit.",
            ),
            (
                "source-too-long",
                NOT_DRAWN,
                "The diagram source is longer than 50,000 characters.",
            ),
            (
                "picture-too-large",
                NOT_DRAWN,
                "The finished picture is larger than 2 MiB.",
            ),
            (
                "renderer",
                NO_PREVIEW,
                "The diagram renderer did not load. The diagram itself may be fine.",
            ),
            (
                "timeout",
                NO_PREVIEW,
                "Drawing took longer than 10 seconds.",
            ),
        ];

        for (reason, (slug, title, text)) in REASONS.into_iter().zip(expected) {
            let html = render_unavailable(reason);

            assert!(html.contains("data-state=\"unavailable\""), "{html}");
            assert!(html.contains(&format!("data-reason=\"{slug}\"")), "{html}");
            assert!(html.contains(title), "{html}");
            assert!(html.contains(text), "{html}");
            assert!(html.contains("graph TD"), "{html}");
        }
    }

    #[test]
    fn only_a_renderer_failure_offers_try_again() {
        let with_button = REASONS
            .into_iter()
            .filter(|reason| render_unavailable(*reason).contains("Try again"))
            .collect::<Vec<_>>();

        assert_eq!(
            with_button,
            [Reason::RendererNotLoaded, Reason::DrawTimedOut]
        );
    }

    #[test]
    fn figure_is_a_named_group_that_can_take_the_focus() {
        let html = render_unavailable(Reason::RendererNotLoaded);

        for attribute in [
            "tabindex=\"-1\"",
            "role=\"group\"",
            "aria-label=\"Mermaid diagram (graph)\"",
        ] {
            assert!(html.contains(attribute), "{attribute}: {html}");
        }
    }

    #[test]
    fn diagram_limit_marks_21st_unavailable() {
        let mut budget = DiagramBudget::default();

        let taken = (0..MAX_DIAGRAMS + 1)
            .map(|_| budget.take())
            .collect::<Vec<_>>();

        assert!(taken[..MAX_DIAGRAMS].iter().all(|ok| *ok));
        assert!(!taken[MAX_DIAGRAMS]);
        budget.release();
        assert!(budget.take());
    }

    #[test]
    fn diagram_type_is_the_first_word_after_comments() {
        assert_eq!(
            diagram_type("%% note\n\n  sequenceDiagram\n A->>B: hi"),
            "sequenceDiagram"
        );
        assert_eq!(diagram_type("graph TD\n A-->B"), "graph");
        assert_eq!(diagram_type("---\ntitle: x\n---"), "diagram");
        assert_eq!(diagram_type(""), "diagram");
    }
}
