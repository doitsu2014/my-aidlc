//! The mockups of a Design. One is shown in two sandboxed frames: the page posts its HTML to
//! `/mockup-frame`, which runs it in an inner frame. Only the page around a frame decides where
//! that frame may go, and `/mockup-frame` allows no address. The token never goes to a frame.

use super::client::{spawn, use_session};
use super::settings::{rows_of, text};
use super::ui;
use leptos::prelude::*;
use serde_json::Value;

/// The outer frame of one mockup. A new one starts the mockup from its beginning.
#[component]
fn MockupFrame(name: String, html: String) -> impl IntoView {
    let frame = NodeRef::<leptos::html::Iframe>::new();
    #[cfg(feature = "hydrate")]
    bridge::feed(frame, html);
    #[cfg(not(feature = "hydrate"))]
    let _ = html;
    ui! {
        <iframe src="/mockup-frame" sandbox="allow-scripts" class="mockup" title=format!("Mockup {name}") node_ref=frame></iframe>
    }
}

#[cfg(feature = "hydrate")]
mod bridge {
    use leptos::prelude::*;
    use wasm_bindgen::JsValue;

    fn message(html: &str) -> JsValue {
        let message = js_sys::Object::new();
        for (key, value) in [("kind", "mockup"), ("html", html)] {
            let _ = js_sys::Reflect::set(&message, &key.into(), &value.into());
        }
        message.into()
    }

    /// Posts `html` to the outer page at its one "ready". A message of the inner frame has another
    /// source, so a mockup cannot ask for anything.
    pub fn feed(frame: NodeRef<leptos::html::Iframe>, html: String) {
        let html = std::cell::Cell::new(Some(html));
        let handle = window_event_listener(leptos::ev::message, move |event| {
            let window = frame.try_get_untracked().flatten();
            let Some(window) = window.and_then(|f| f.content_window()) else {
                return;
            };
            let from_frame = event
                .source()
                .is_some_and(|source| JsValue::from(source) == JsValue::from(window.clone()));
            let kind = js_sys::Reflect::get(&event.data(), &"kind".into()).ok();
            let is_ready = kind.and_then(|k| k.as_string()).as_deref() == Some("ready");
            if !from_frame || event.origin() != "null" || !is_ready {
                return;
            }
            if let Some(html) = html.take() {
                // The frame has no origin that could be named; it can only be the outer page.
                let _ = window.post_message(&message(&html), "*");
            }
        });
        on_cleanup(move || handle.remove());
    }
}

/// The list after it was read again: what a failed read had shown before stays.
fn reread(
    before: Option<Result<Value, String>>,
    got: Result<Value, String>,
) -> Result<Value, String> {
    match (before, got) {
        (Some(Ok(kept)), Err(_)) => Ok(kept),
        (_, got) => got,
    }
}

/// The mockups of the Design, each opened on request; nothing without one. `loads` counts the
/// loads of the page: a file can be replaced while the count stays the same.
#[component]
pub fn Mockups(
    id: String,
    #[prop(into)] count: Signal<u64>,
    loads: RwSignal<u32>,
) -> impl IntoView {
    let session = use_session();
    let base = StoredValue::new(format!("/api/intents/{id}/mockups"));
    let list = RwSignal::new(None::<Result<Value, String>>);
    // The mockup on the page: its name, then its HTML.
    let shown = RwSignal::new(None::<String>);
    let page = RwSignal::new(None::<Result<String, String>>);
    // An open mockup starts again when it is drawn again, so not at each change of the count.
    let has_mockups = Memo::new(move |_| count.get() > 0);
    Effect::new(move |_| {
        loads.track();
        if count.get() == 0 {
            return;
        }
        // Read here: another stage may be open before the task starts, and then `base` is gone.
        let Some(path) = base.try_get_value() else {
            return;
        };
        spawn(async move {
            let got = session.get(&path).await.map_err(|e| e.to_string());
            let Some(before) = list.try_get_untracked() else {
                return;
            };
            let now = Some(reread(before.clone(), got));
            // The same buttons stay, with the focus on them.
            if now != before {
                list.set(now);
            }
        });
    });
    let toggle = move |name: String| {
        page.set(None);
        if shown.get_untracked().as_ref() == Some(&name) {
            return shown.set(None);
        }
        shown.set(Some(name.clone()));
        let path = base.with_value(|b| format!("{b}/{name}"));
        spawn(async move {
            let got = session.get(&path).await;
            if shown.try_get_untracked().flatten() == Some(name) {
                page.try_set(Some(
                    got.map(|v| text(&v["html"])).map_err(|e| e.to_string()),
                ));
            }
        });
    };
    let buttons = move || {
        match list.get()? {
        Err(e) => Some(ui! { <p class="m-0 text-sm err" role="alert">{format!("Could not load the mockups: {e}")}</p> }.into_any()),
        Ok(v) => Some(
            rows_of(&v["mockups"])
                .into_iter()
                .map(|m| {
                    let name = text(&m["name"]);
                    if m["too_large"] == true {
                        return ui! { <p class="m-0 text-xs text-muted">{format!("{name} is larger than 2 MB and is not previewed.")}</p> }.into_any();
                    }
                    let (label, is_open, pressed) = (name.clone(), name.clone(), name);
                    ui! {
                        <button type="button" class="btn btn-sm" aria-expanded=move || (shown.get().as_ref() == Some(&is_open)).to_string()
                            on:click=move |_| toggle(pressed.clone())>{format!("Preview {label}")}</button>
                    }
                    .into_any()
                })
                .collect_view()
                .into_any(),
        ),
    }
    };
    let preview = move || {
        let name = shown.get()?;
        Some(match page.get() {
            None => ui! { <p class="m-0 label">"Loading the mockup…"</p> }.into_any(),
            Some(Ok(html)) => ui! { <MockupFrame name html/> }.into_any(),
            Some(Err(e)) => {
                ui! { <p class="m-0 text-sm err" role="alert">{format!("Could not load: {e}")}</p> }
                    .into_any()
            }
        })
    };
    move || {
        has_mockups.get().then(|| ui! {
            <section class="flex flex-col gap-3" aria-label="Mockups">
                <h3 class="card-title m-0">"Mockups"</h3>
                <p class="m-0 text-sm text-muted">"A mockup runs in a closed frame. It cannot read this page or reach the hub or the network, so a mockup that needs the network or storage does not work here."</p>
                <div class="flex flex-wrap gap-2">{buttons}</div>
                {preview}
            </section>
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reread_keeps_the_list_when_the_hub_does_not_answer() {
        let list = || json!({"mockups": [{"name": "a.html"}]});
        let failed = || Err("Monitor not reachable".to_owned());
        assert_eq!(reread(Some(Ok(list())), failed()), Ok(list()));
        assert_eq!(reread(None, failed()), failed());
        assert_eq!(reread(Some(failed()), Ok(list())), Ok(list()));
    }
}
