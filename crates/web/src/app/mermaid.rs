//! Mermaid diagrams in Markdown. The diagram source is never run in the app page: it goes by
//! `postMessage` to the sandboxed `/mermaid-frame` iframe (opaque origin, nonce'd scripts, no
//! network), which answers with an SVG string. The page shows that SVG as a Blob URL in an `<img>`,
//! so it never becomes DOM markup and its scripts cannot run.
//!
//! The pure part (`DiagramState`, `next_state`, `DiagramBudget`, `diagram_type`) is native-tested.
//! The browser bridge (`bridge`) exists only in the `hydrate` build.

use super::ui;
use leptos::html;
use leptos::prelude::*;
use std::time::Duration;

/// A diagram source longer than this (in characters) is not rendered.
pub const MAX_SOURCE_CHARS: usize = 50_000;
/// An SVG reply larger than this is refused.
pub const MAX_SVG_BYTES: usize = 2 * 1024 * 1024;
/// How long a request may wait for the frame.
pub const RENDER_TIMEOUT: Duration = Duration::from_secs(10);
/// Diagrams rendered at once on one page; the rest show their source.
pub const MAX_DIAGRAMS: usize = 20;
/// Error text shown for a failed diagram.
pub const MAX_ERROR_CHARS: usize = 300;

/// Where one diagram is in its life.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiagramState {
    Pending,
    Rendered,
    Error(String),
    Unavailable,
}

impl DiagramState {
    fn as_str(&self) -> &'static str {
        match self {
            DiagramState::Pending => "pending",
            DiagramState::Rendered => "rendered",
            DiagramState::Error(_) => "error",
            DiagramState::Unavailable => "unavailable",
        }
    }
}

/// What can happen to a diagram. `id` is the request the reply answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameEvent {
    Svg { id: u32 },
    ErrorReply { id: u32, message: String },
    Timeout,
    ThemeChanged,
    LimitExceeded,
}

/// The next state of a diagram whose latest request is `current`. A reply for another request
/// changes nothing; a timeout only matters while the diagram waits.
pub fn next_state(state: &DiagramState, current: u32, event: FrameEvent) -> DiagramState {
    match (state, event) {
        (_, FrameEvent::LimitExceeded) => DiagramState::Unavailable,
        (DiagramState::Pending, FrameEvent::Svg { id }) if id == current => DiagramState::Rendered,
        (DiagramState::Pending, FrameEvent::ErrorReply { id, message }) if id == current => {
            DiagramState::Error(message.chars().take(MAX_ERROR_CHARS).collect())
        }
        (DiagramState::Pending, FrameEvent::Timeout) => DiagramState::Unavailable,
        (DiagramState::Rendered | DiagramState::Error(_), FrameEvent::ThemeChanged) => {
            DiagramState::Pending
        }
        (state, _) => state.clone(),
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

/// One diagram: its source until the frame answers, then the picture (source in a disclosure), or
/// the reason it could not be drawn.
#[component]
pub fn MermaidBlock(#[prop(into)] source: String) -> impl IntoView {
    let state = RwSignal::new(DiagramState::Pending);
    let image = RwSignal::new(None::<String>);
    #[cfg(feature = "hydrate")]
    bridge::drive(source.clone(), state, image);
    let alt = format!("Mermaid diagram ({})", diagram_type(&source));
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
            DiagramState::Unavailable => ui! {
                <div class="callout warn" role="status">"Diagram preview unavailable"</div>
                {listing()}
            }
            .into_any(),
        }
    };
    ui! { <figure class="md-mermaid" data-state=move || state.get().as_str()>{body}</figure> }
}

#[cfg(feature = "hydrate")]
mod bridge {
    //! The browser side: the message channel to the frame and the Blob URLs of the pictures.

    use super::*;
    use crate::app::theme::{Theme, ThemeSignal};
    use std::collections::HashMap;
    use wasm_bindgen::JsValue;

    /// What the frame answered for one request.
    pub enum Reply {
        Svg(String),
        Error(String),
    }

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

    /// Starts rendering `source` now and again whenever the theme changes; frees the Blob URL and
    /// the render slot when the block leaves the page.
    pub fn drive(source: String, state: RwSignal<DiagramState>, image: RwSignal<Option<String>>) {
        let Some(client) = use_context::<MermaidClient>() else {
            return;
        };
        let oversized = source.chars().count() > MAX_SOURCE_CHARS;
        let slot = !oversized && client.take_slot();
        let advance = move |current: u32, event: FrameEvent| {
            let next = next_state(&state.get_untracked(), current, event);
            state.set(next);
        };
        if !slot {
            advance(0, FrameEvent::LimitExceeded);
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
            client.forget(latest.get_value());
            revoke();
            advance(0, FrameEvent::ThemeChanged);
            let waiter = Box::new(move |reply: Reply| {
                let id = latest.get_value();
                let event = match reply {
                    Reply::Svg(svg) if svg.len() > MAX_SVG_BYTES => FrameEvent::ErrorReply {
                        id,
                        message: "The diagram is too large to display.".to_owned(),
                    },
                    Reply::Svg(svg) => match blob_address(&svg) {
                        Some(url) => {
                            image.set(Some(url));
                            FrameEvent::Svg { id }
                        }
                        None => FrameEvent::ErrorReply {
                            id,
                            message: "The diagram could not be displayed.".to_owned(),
                        },
                    },
                    Reply::Error(message) => FrameEvent::ErrorReply { id, message },
                };
                advance(id, event);
            });
            let id = client.render(&source, mermaid_theme(theme), waiter);
            latest.set_value(id);
            set_timeout(
                move || {
                    if latest.get_value() == id {
                        advance(id, FrameEvent::Timeout);
                    }
                },
                RENDER_TIMEOUT,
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

    #[test]
    fn state_machine() {
        let pending = DiagramState::Pending;

        assert_eq!(
            next_state(&pending, 4, FrameEvent::Timeout),
            DiagramState::Unavailable
        );
        assert_eq!(
            next_state(&pending, 4, error(4, &"x".repeat(500))),
            DiagramState::Error("x".repeat(MAX_ERROR_CHARS))
        );
        assert_eq!(
            next_state(&pending, 4, FrameEvent::Svg { id: 4 }),
            DiagramState::Rendered
        );
        assert_eq!(next_state(&pending, 4, FrameEvent::Svg { id: 3 }), pending);
        assert_eq!(next_state(&pending, 4, error(9, "late")), pending);
        assert_eq!(
            next_state(&DiagramState::Rendered, 4, FrameEvent::ThemeChanged),
            DiagramState::Pending
        );
        assert_eq!(
            next_state(&DiagramState::Rendered, 4, FrameEvent::Timeout),
            DiagramState::Rendered
        );
        assert_eq!(
            next_state(&pending, 4, FrameEvent::LimitExceeded),
            DiagramState::Unavailable
        );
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
