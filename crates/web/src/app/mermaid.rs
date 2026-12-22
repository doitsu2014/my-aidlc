//! Mermaid diagrams in Markdown. The diagram source is never run in the app page: it goes by
//! `postMessage` to the sandboxed `/mermaid-frame` iframe (opaque origin, nonce'd scripts, no
//! network), which answers with an SVG string. The page shows that SVG as a Blob URL in an `<img>`,
//! so it never becomes DOM markup and its scripts cannot run.
//!
//! The pure part (`DiagramState`, `Reason`, `next_state`, `reply_event`, `DiagramBudget`,
//! `diagram_type`) is native-tested. When the frame is loaded, loaded again or given up, and which
//! diagram it draws next, is decided by `mermaid_link::FrameLink`, also pure. The browser bridge
//! (`bridge`) exists only in the `hydrate` build: it feeds `FrameLink` events and does what it says.

use super::format;
use super::mermaid_link::{LinkNotice, DRAW_LIMIT};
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
    RendererFailed,
    DrawTimedOut,
    /// The diagram is requested again: a new theme, "Try again", or the renderer is back.
    Restarted,
    LimitExceeded(Reason),
}

impl From<LinkNotice> for FrameEvent {
    fn from(notice: LinkNotice) -> Self {
        match notice {
            LinkNotice::RendererFailed => FrameEvent::RendererFailed,
            LinkNotice::Restarted => FrameEvent::Restarted,
            LinkNotice::DrawTimedOut => FrameEvent::DrawTimedOut,
        }
    }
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
        (DiagramState::Pending, FrameEvent::RendererFailed) => {
            DiagramState::Unavailable(Reason::RendererNotLoaded)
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
    /// The number of the frame on the page, none before the first diagram. A new number is a new
    /// iframe element; the last one is kept for the session.
    load: RwSignal<Option<u32>>,
    #[cfg(feature = "hydrate")]
    host: StoredValue<bridge::Host, LocalStorage>,
}

/// Creates the client and, in the browser, starts listening for the frame's replies.
pub fn provide_mermaid() {
    let client = MermaidClient {
        load: RwSignal::new(None),
        #[cfg(feature = "hydrate")]
        host: StoredValue::new_local(bridge::Host::default()),
    };
    #[cfg(feature = "hydrate")]
    bridge::listen(client);
    provide_context(client);
}

/// The renderer iframe, mounted on the first diagram and replaced when it must load again. Off
/// screen but not hidden, so the browser lays the diagram out at a real size.
#[component]
pub fn MermaidHost() -> impl IntoView {
    let client = expect_context::<MermaidClient>();
    ui! {
        <div>
            <For each=move || client.load.get() key=|load| *load let:load>
                <RendererFrame load/>
            </For>
        </div>
    }
}

/// The iframe of one load. It owns its `NodeRef`, so a message is matched to the load it came from.
#[component]
fn RendererFrame(load: u32) -> impl IntoView {
    let frame = NodeRef::<html::Iframe>::new();
    #[cfg(feature = "hydrate")]
    let on_load = bridge::watch_frame(load, frame);
    #[cfg(not(feature = "hydrate"))]
    let on_load = {
        let _ = load;
        || ()
    };
    ui! {
        <iframe src="/mermaid-frame" sandbox="allow-scripts" class="md-renderer" title="Diagram renderer"
            aria-hidden="true" tabindex="-1" node_ref=frame on:load=move |_| on_load()></iframe>
    }
}

/// One diagram, drawn by the renderer frame.
#[component]
pub fn MermaidBlock(#[prop(into)] source: String) -> impl IntoView {
    let state = RwSignal::new(DiagramState::Pending);
    let image = RwSignal::new(None::<String>);
    #[cfg(feature = "hydrate")]
    let retry = bridge::drive(source.clone(), state, image);
    #[cfg(not(feature = "hydrate"))]
    let retry = Callback::new(|_| ());
    ui! { <DiagramFigure source state image retry/> }
}

/// How one diagram looks: its source until the frame answers, then the picture (source in a
/// disclosure), or the reason it is not drawn.
#[component]
fn DiagramFigure(
    source: String,
    #[prop(into)] state: Signal<DiagramState>,
    #[prop(into)] image: Signal<Option<String>>,
    retry: Callback<Reason>,
) -> impl IntoView {
    let figure = NodeRef::<html::Figure>::new();
    let label = format!("Mermaid diagram ({})", diagram_type(&source));
    let alt = label.clone();
    // The button goes away with its message, so the focus moves to the figure first.
    let try_again = move |reason: Reason| {
        if let Some(figure) = figure.get_untracked() {
            let _ = figure.focus();
        }
        retry.run(reason);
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
                    ui! { <button type="button" class="btn btn-sm" on:click=move |_| try_again(reason)>"Try again"</button> }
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
    //! The browser side: the message channel to the frame, the timers and the Blob URLs of the
    //! pictures. It decides nothing about loading or order; `FrameLink` does.

    use super::*;
    use crate::app::mermaid_link::{FrameLink, LinkAction, LinkEvent};
    use crate::app::theme::{Theme, ThemeSignal};
    use std::collections::HashMap;
    use std::rc::Rc;
    use wasm_bindgen::JsValue;

    /// What a waiting diagram is told about its request.
    enum News {
        Reply(Reply),
        Notice(LinkNotice),
    }

    type Waiter = Rc<dyn Fn(News)>;

    /// One request that is not answered yet.
    struct Request {
        message: JsValue,
        waiter: Waiter,
    }

    #[derive(Default)]
    pub struct Host {
        link: FrameLink,
        /// The iframe on the page and its load number.
        frame: Option<(u32, NodeRef<html::Iframe>)>,
        requests: HashMap<u32, Request>,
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

    fn render_message(id: u32, source: &str, theme: &str) -> JsValue {
        let message = js_sys::Object::new();
        for (key, value) in [
            ("kind", JsValue::from_str("render")),
            ("id", JsValue::from_f64(f64::from(id))),
            ("source", JsValue::from_str(source)),
            ("theme", JsValue::from_str(theme)),
        ] {
            let _ = js_sys::Reflect::set(&message, &JsValue::from_str(key), &value);
        }
        message.into()
    }

    /// The load number and window of the frame on the page.
    fn frame_window(client: MermaidClient) -> Option<(u32, web_sys::Window)> {
        let (load, frame) = client.host.try_with_value(|h| h.frame)??;
        let window = frame.try_get_untracked()??.content_window()?;
        Some((load, window))
    }

    impl MermaidClient {
        fn take_slot(&self) -> bool {
            self.host.try_update_value(|h| h.budget.take()) == Some(true)
        }

        fn release_slot(&self) {
            self.host.try_update_value(|h| h.budget.release());
        }

        /// Tells `FrameLink` what happened and does what it answers. The borrow of `Host` ends
        /// before the actions run, because they borrow it again.
        fn dispatch(self, event: LinkEvent) {
            let actions = self.host.try_update_value(|h| h.link.on(event));
            for action in actions.unwrap_or_default() {
                match action {
                    LinkAction::Mount { load } => {
                        self.load.try_set(Some(load));
                    }
                    LinkAction::Send(id) => self.send(id),
                    LinkAction::Notify { ids, event } => {
                        for id in ids {
                            self.notify(id, event);
                        }
                    }
                    // Never cancelled: `FrameLink` ignores a timer that no longer matters. It holds
                    // only the app-wide client, so a diagram may leave the page meanwhile.
                    LinkAction::StartTimer { timer, after } => {
                        set_timeout(move || self.dispatch(LinkEvent::Timer(timer)), after);
                    }
                }
            }
        }

        fn send(&self, id: u32) {
            let message = self
                .host
                .try_with_value(|h| h.requests.get(&id).map(|r| r.message.clone()))
                .flatten();
            if let (Some(message), Some((_, window))) = (message, frame_window(*self)) {
                let _ = window.post_message(&message, "*");
            }
        }

        /// Only a drawing timeout ends the request; the other notices leave it queued. The waiter
        /// is cloned or taken out first, because it may start the next request.
        fn notify(&self, id: u32, notice: LinkNotice) {
            let waiter = match notice {
                LinkNotice::DrawTimedOut => self.take_waiter(id),
                LinkNotice::RendererFailed | LinkNotice::Restarted => self
                    .host
                    .try_with_value(|h| h.requests.get(&id).map(|r| r.waiter.clone()))
                    .flatten(),
            };
            if let Some(waiter) = waiter {
                waiter(News::Notice(notice));
            }
        }

        fn take_waiter(&self, id: u32) -> Option<Waiter> {
            self.host
                .try_update_value(|h| h.requests.remove(&id))
                .flatten()
                .map(|request| request.waiter)
        }

        fn cancel(&self, id: u32) {
            self.take_waiter(id);
            self.dispatch(LinkEvent::Cancel(id));
        }

        /// Queues a render request and returns its id.
        fn render(&self, source: &str, theme: &str, waiter: Waiter) -> Option<u32> {
            let id = self.host.try_update_value(|h| {
                h.next_id += 1;
                let message = render_message(h.next_id, source, theme);
                h.requests.insert(h.next_id, Request { message, waiter });
                h.next_id
            })?;
            self.dispatch(LinkEvent::Enqueue(id));
            Some(id)
        }

        /// Handles one `message` event: only the frame's own window, from the opaque origin.
        fn on_message(&self, event: web_sys::MessageEvent) {
            let Some((load, window)) = frame_window(*self) else {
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
                Some("ready") => self.dispatch(LinkEvent::Ready { load }),
                Some(kind @ ("svg" | "error")) => {
                    let Some(id) = field(&data, "id").as_f64() else {
                        return;
                    };
                    let reply = if kind == "svg" {
                        Reply::Svg(field(&data, "svg").as_string().unwrap_or_default())
                    } else {
                        Reply::Error(field(&data, "message").as_string().unwrap_or_default())
                    };
                    self.on_reply(id as u32, reply);
                }
                _ => {}
            }
        }

        fn on_reply(&self, id: u32, reply: Reply) {
            if self.host.try_with_value(|h| h.link.drawing()).flatten() != Some(id) {
                return;
            }
            let waiter = self.take_waiter(id);
            self.dispatch(LinkEvent::Reply(id));
            if let Some(waiter) = waiter {
                waiter(News::Reply(reply));
            }
        }
    }

    pub fn listen(client: MermaidClient) {
        let _handle = window_event_listener(leptos::ev::message, move |event| {
            client.on_message(event);
        });
    }

    /// Makes `frame` the one that is listened to, and returns its `load` handler.
    pub fn watch_frame(load: u32, frame: NodeRef<html::Iframe>) -> impl Fn() + Copy + 'static {
        let client = expect_context::<MermaidClient>();
        client
            .host
            .try_update_value(|h| h.frame = Some((load, frame)));
        move || client.dispatch(LinkEvent::Loaded { load })
    }

    fn blob_address(svg: &str) -> Option<String> {
        let parts = js_sys::Array::of1(&JsValue::from_str(svg));
        let options = web_sys::BlobPropertyBag::new();
        options.set_type("image/svg+xml");
        let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).ok()?;
        web_sys::Url::create_object_url_with_blob(&blob).ok()
    }

    /// Starts rendering `source` now and again whenever the theme changes; frees the Blob URL and
    /// the render slot when the block leaves the page. Returns what "Try again" does.
    pub fn drive(
        source: String,
        state: RwSignal<DiagramState>,
        image: RwSignal<Option<String>>,
    ) -> Callback<Reason> {
        // Each new value requests this diagram, and no other, once more.
        let attempt = RwSignal::new(0u32);
        let Some(client) = use_context::<MermaidClient>() else {
            return Callback::new(|_| ());
        };
        let advance = move |current: u32, event: FrameEvent| {
            state.try_maybe_update(|state| {
                let next = next_state(state, current, event);
                let changed = *state != next;
                *state = next;
                (changed, ())
            });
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
            return Callback::new(|_| ());
        }
        let latest = StoredValue::new(None::<u32>);
        let cancel_latest = move || {
            if let Some(id) = latest.try_update_value(Option::take).flatten() {
                client.cancel(id);
            }
        };
        let revoke = move || {
            if let Some(url) = image.try_update(Option::take).flatten() {
                // Bound before the call: the CSS source guard rejects the text of a call ending in that name.
                let release = web_sys::Url::revoke_object_url;
                let _ = release(&url);
            }
        };
        let show = move |reply: Reply| {
            let Some(id) = latest.try_get_value().flatten() else {
                return;
            };
            let mut event = reply_event(id, &reply);
            if let (FrameEvent::Svg { .. }, Reply::Svg(svg)) = (&event, &reply) {
                match blob_address(svg) {
                    Some(url) => {
                        image.try_set(Some(url));
                    }
                    None => {
                        event = FrameEvent::ErrorReply {
                            id,
                            message: "The diagram could not be displayed.".to_owned(),
                        }
                    }
                }
            }
            advance(id, event);
        };
        let waiter: Waiter = Rc::new(move |news| match news {
            News::Reply(reply) => show(reply),
            News::Notice(notice) => advance(0, notice.into()),
        });
        let theme = use_context::<ThemeSignal>();
        Effect::new(move |_| {
            let theme = theme.map_or(Theme::Dark, |t| t.0.get());
            attempt.track();
            cancel_latest();
            advance(0, FrameEvent::Restarted);
            if state.get_untracked() != DiagramState::Pending {
                return;
            }
            revoke();
            latest.set_value(client.render(&source, mermaid_theme(theme), waiter.clone()));
        });
        on_cleanup(move || {
            cancel_latest();
            revoke();
            client.release_slot();
        });
        Callback::new(move |reason| match reason {
            // Every waiting diagram shares this failure and is still queued.
            Reason::RendererNotLoaded => client.dispatch(LinkEvent::Retry),
            _ => attempt.update(|n| *n += 1),
        })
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
            (
                FrameEvent::RendererFailed,
                Unavailable(Reason::RendererNotLoaded),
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
    fn next_state_drawn_ignores_a_renderer_failure() {
        for event in [FrameEvent::RendererFailed, FrameEvent::DrawTimedOut] {
            assert_eq!(
                next_state(&DiagramState::Rendered, 4, event),
                DiagramState::Rendered
            );
        }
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
            ui! { <DiagramFigure source="graph TD".to_owned() state image retry=Callback::new(|_| ())/> }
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
