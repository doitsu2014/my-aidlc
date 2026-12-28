//! The Markdown editor. The first render (SSR included) is a plain `<textarea>`; after hydration
//! the vendored CodeMirror + Vim bundle (`/editor.min.js`, global `DtechEditor`) is loaded through
//! the nonce'd `LOADER_JS` and mounted in a shadow root on the always-rendered host. If loading or
//! mounting fails, the textarea stays.

use super::ui;
use leptos::prelude::*;

/// Defines `window.dtechEditorLoad`. A dynamic `import()` is governed by `script-src 'self'` and
/// is not a Trusted Types sink, unlike a `<script>` whose `src` is set from code.
pub const LOADER_JS: &str = "window.dtechEditorLoad=()=>import('/editor.min.js')";

/// Which Vim ex commands an editor answers: `:w`/`:wq`/`:x` need `write`, `:q`/`:q!` need `quit`.
/// The owner's callbacks are the flags (spec D-g), so the two can never disagree.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ex {
    pub write: bool,
    pub quit: bool,
}

impl Ex {
    /// The frame's `data-ex` value.
    pub fn attr(self) -> &'static str {
        match (self.write, self.quit) {
            (false, false) => "",
            (true, false) => "w",
            (false, true) => "q",
            (true, true) => "wq",
        }
    }
}

/// The status pill for a mode the bundle reports: its class and text. Anything else is Plain.
fn pill(mode: &str) -> (&'static str, &'static str) {
    match mode {
        "normal" => ("mode normal", "NORMAL"),
        "insert" => ("mode insert", "INSERT"),
        "replace" => ("mode insert", "REPLACE"),
        "visual" => ("mode visual", "VISUAL"),
        _ => ("", "Plain"),
    }
}

/// The editor body's minimum height for a textarea of `rows` rows.
fn min_height(rows: u32) -> &'static str {
    match rows {
        0..=4 => "min-h-24",
        5..=8 => "min-h-40",
        _ => "min-h-64",
    }
}

/// What the status line shows, as the mounted editor reports it.
#[derive(Clone, Copy)]
struct Status {
    mode: RwSignal<String>,
    pending: RwSignal<String>,
    line_col: RwSignal<(u32, u32)>,
}

/// A multi-line Markdown editor bound to `value`. `on_write` runs on the Vim `:w`, `:wq` and `:x`;
/// `on_quit` on `:q` (`false`) and `:q!` (`true`). Without a callback the command does nothing.
/// `error` is shown on the status line as the owner words it (`E: …`). `large` gives a document
/// editor (task content): about half the viewport high and resizable. Every editor can expand to
/// fill the window (the bar's Expand button) and back.
#[component]
pub fn MarkdownEditor(
    #[prop(into)] label: String,
    value: RwSignal<String>,
    #[prop(optional, into)] id: Option<String>,
    #[prop(optional, into)] placeholder: Option<String>,
    #[prop(optional)] max_length: Option<u32>,
    #[prop(optional)] rows: Option<u32>,
    #[prop(optional)] on_write: Option<Callback<()>>,
    #[prop(optional)] on_quit: Option<Callback<bool>>,
    #[prop(optional)] error: Option<Signal<Option<String>>>,
    #[prop(optional)] large: bool,
    /// Texts to put at the cursor; the editor takes them out.
    #[prop(optional)]
    insert: Option<RwSignal<Vec<String>>>,
) -> impl IntoView {
    let rows = rows.unwrap_or(16);
    let expanded = RwSignal::new(false);
    let ex = Ex {
        write: on_write.is_some(),
        quit: on_quit.is_some(),
    };
    let vim =
        use_context::<super::theme::VimSignal>().map_or_else(|| RwSignal::new(false), |v| v.0);
    let host = NodeRef::<leptos::html::Div>::new();
    let area = NodeRef::<leptos::html::Textarea>::new();
    let (mounted, failed) = (RwSignal::new(false), RwSignal::new(false));
    let status = Status {
        mode: RwSignal::new(String::new()),
        pending: RwSignal::new(String::new()),
        line_col: RwSignal::new((1, 1)),
    };
    #[cfg(feature = "hydrate")]
    bundle::mount_on_load(bundle::Parts {
        host,
        area,
        value,
        vim,
        mounted,
        failed,
        status,
        label: label.clone(),
        placeholder: placeholder.clone(),
        max_length,
        ex,
        on_write,
        on_quit,
        insert,
    });
    #[cfg(not(feature = "hydrate"))]
    let _ = (on_write, on_quit, insert);
    let shown = move || {
        pill(&if mounted.get() {
            status.mode.get()
        } else {
            String::new()
        })
    };
    let host_id = id.clone();
    let bar_label = label.clone();
    let textarea = move || {
        (!mounted.get()).then(|| {
            ui! {
                <textarea id=id.clone() rows=rows maxlength=max_length spellcheck="false" class="w-full font-mono" aria-label=label.clone()
                    placeholder=placeholder.clone() node_ref=area prop:value=move || value.get()
                    on:input=move |ev| value.set(event_target_value(&ev))></textarea>
            }
        })
    };
    let toggle = move |_| {
        let on = !vim.get_untracked();
        vim.set(on);
        super::theme::set_vim_pref(on);
    };
    let body_class = if large { "ed-fill" } else { min_height(rows) };
    let count = move || {
        let v = value.get();
        let lines = v.lines().count().max(1);
        format!(
            "{lines} {} · {} chars",
            if lines == 1 { "line" } else { "lines" },
            v.chars().count()
        )
    };
    ui! {
        <div class="ed" class:ed-lg=large class:ed-full=move || expanded.get() data-ex=ex.attr()>
            <div class="ed-bar">
                <span>{bar_label}</span>
                <div class="grow"></div>
                <button type="button" class="ed-expand" aria-pressed=move || expanded.get().to_string()
                    title=move || if expanded.get() { "Back to the form" } else { "Expand to fill the window" }
                    on:click=move |_| expanded.update(|e| *e = !*e)>
                    {move || if expanded.get() { "⤡ Collapse" } else { "⤢ Expand" }}
                </button>
                <span class="vim">
                    <button type="button" role="switch" class="switch" class:on=move || vim.get() aria-checked=move || vim.get().to_string()
                        aria-label="Vim mode" disabled=move || failed.get() on:click=toggle></button>
                    "VIM"
                </span>
            </div>
            <div class="ed-body">
                {textarea}
                <div data-dtech-editor="" class=body_class hidden=move || !mounted.get()
                    id=move || mounted.get().then(|| host_id.clone()).flatten() node_ref=host></div>
            </div>
            <div class="ed-status">
                <span class=move || shown().0>{move || shown().1}</span>
                <span class="sr-only" aria-live="polite">{move || shown().1}</span>
                {move || {
                    let p = status.pending.get();
                    (!p.is_empty()).then(|| ui! { <span class="cmd">{p}</span> })
                }}
                {move || error.and_then(|e| e.get()).map(|e| ui! { <span class="text-err-text">{e}</span> })}
                <div class="grow"></div>
                <span class="ed-count">{count}</span>
                <span>{move || { let (l, c) = status.line_col.get(); format!("{l}:{c}") }}</span>
            </div>
        </div>
    }
}

/// The bundle glue, in the browser only (like `chart.rs`).
#[cfg(feature = "hydrate")]
mod bundle {
    use super::{Ex, Status};
    use leptos::prelude::*;
    use std::time::Duration;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(catch, js_namespace = window, js_name = dtechEditorLoad)]
        fn load() -> Result<js_sys::Promise, JsValue>;
        type Handle;
        #[wasm_bindgen(catch, js_namespace = DtechEditor, js_name = mount)]
        fn mount(host: &JsValue, opts: &JsValue) -> Result<Handle, JsValue>;
        #[wasm_bindgen(method, js_name = setVim)]
        fn set_vim(this: &Handle, on: bool);
        #[wasm_bindgen(method, js_name = setValue)]
        fn set_value(this: &Handle, text: &str);
        #[wasm_bindgen(method, js_name = getValue)]
        fn get_value(this: &Handle) -> String;
        #[wasm_bindgen(method)]
        fn insert(this: &Handle, text: &str);
        #[wasm_bindgen(method)]
        fn destroy(this: &Handle);
    }

    /// Everything the mount needs from the component.
    pub(super) struct Parts {
        pub host: NodeRef<leptos::html::Div>,
        pub area: NodeRef<leptos::html::Textarea>,
        pub value: RwSignal<String>,
        pub vim: RwSignal<bool>,
        pub mounted: RwSignal<bool>,
        pub failed: RwSignal<bool>,
        pub status: Status,
        pub label: String,
        pub placeholder: Option<String>,
        pub max_length: Option<u32>,
        pub ex: Ex,
        pub on_write: Option<Callback<()>>,
        pub on_quit: Option<Callback<bool>>,
        pub insert: Option<RwSignal<Vec<String>>>,
    }

    type StatusFn = dyn Fn(JsValue, JsValue, JsValue, JsValue);

    /// A mounted view and the Rust closures it calls; destroyed when dropped.
    struct Mounted {
        handle: Handle,
        _callbacks: Vec<Closure<dyn Fn(JsValue)>>,
        _status: Closure<StatusFn>,
    }

    impl Drop for Mounted {
        fn drop(&mut self) {
            self.handle.destroy();
        }
    }

    type View = StoredValue<Option<Mounted>, LocalStorage>;

    fn set(o: &js_sys::Object, key: &str, v: &JsValue) {
        let _ = js_sys::Reflect::set(o, &JsValue::from_str(key), v);
    }

    /// Once the host exists: loads the bundle, then mounts on it. On success `mounted` swaps the
    /// textarea for the host; any error leaves the textarea and disables the switch. Outside
    /// changes to `value` and the Vim switch follow the mounted view. The view is destroyed with
    /// the component.
    pub(super) fn mount_on_load(parts: Parts) {
        let view: View = StoredValue::new_local(None);
        on_cleanup(move || {
            view.try_update_value(Option::take);
        });
        let (value, vim) = (parts.value, parts.vim);
        Effect::new(move |_| {
            let text = value.get();
            view.try_with_value(|m| {
                if let Some(m) = m.as_ref().filter(|m| m.handle.get_value() != text) {
                    m.handle.set_value(&text);
                }
            });
        });
        Effect::new(move |prev: Option<bool>| {
            let on = vim.get();
            if prev.is_some_and(|p| p != on) {
                view.try_with_value(|m| m.as_ref().map(|m| m.handle.set_vim(on)));
            }
            on
        });
        if let Some(insert) = parts.insert {
            let area = parts.area;
            Effect::new(move |_| {
                if insert.with(Vec::is_empty) {
                    return;
                }
                for text in insert.try_update(std::mem::take).unwrap_or_default() {
                    let mounted = view
                        .try_with_value(|m| m.as_ref().map(|m| m.handle.insert(&text)).is_some());
                    if mounted != Some(true) {
                        insert_plain(area, value, &text);
                    }
                }
            });
        }
        let host = parts.host;
        let parts = StoredValue::new_local(Some(parts));
        host.on_load(move |el| {
            if let Some(parts) = parts.try_update_value(Option::take).flatten() {
                mount_later(el.into(), parts, view);
            }
        });
    }

    /// The textarea's selection, if it has focus: the editor takes both over (R4).
    fn focused_selection(area: NodeRef<leptos::html::Textarea>) -> Option<(u32, u32)> {
        let t = area.get_untracked()?;
        let active = document().active_element()?;
        if !active.is_same_node(Some(&t)) {
            return None;
        }
        let from = t.selection_start().ok().flatten()?;
        Some((from, t.selection_end().ok().flatten().unwrap_or(from)))
    }

    /// Puts `text` at the cursor of the textarea, or at the end when there is none.
    fn insert_plain(area: NodeRef<leptos::html::Textarea>, value: RwSignal<String>, text: &str) {
        let at = area
            .get_untracked()
            .and_then(|t| t.selection_start().ok().flatten());
        value.update(|v| {
            // The browser counts UTF-16 units.
            let mut units = 0;
            let at = v.char_indices().find_map(|(byte, c)| {
                let here = units >= at.unwrap_or(u32::MAX);
                units += c.len_utf16() as u32;
                here.then_some(byte)
            });
            v.insert_str(at.unwrap_or(v.len()), text);
        });
    }

    fn mount_later(host: JsValue, p: Parts, view: View) {
        leptos::task::spawn_local(async move {
            let loaded = match load() {
                Ok(promise) => JsFuture::from(promise).await.is_ok(),
                Err(_) => false,
            };
            let Some(text) = p.value.try_get_untracked() else {
                return;
            };
            if !loaded {
                p.failed.try_set(true);
                return;
            }
            let opts = js_sys::Object::new();
            set(&opts, "value", &JsValue::from_str(&text));
            set(&opts, "vim", &JsValue::from_bool(p.vim.get_untracked()));
            set(&opts, "label", &JsValue::from_str(&p.label));
            if let Some(ph) = &p.placeholder {
                set(&opts, "placeholder", &JsValue::from_str(ph));
            }
            if let Some(max) = p.max_length {
                set(&opts, "maxLength", &JsValue::from(max));
            }
            set(&opts, "write", &JsValue::from_bool(p.ex.write));
            set(&opts, "quit", &JsValue::from_bool(p.ex.quit));
            if let Some((from, to)) = focused_selection(p.area) {
                set(&opts, "selFrom", &JsValue::from(from));
                set(&opts, "selTo", &JsValue::from(to));
                set(&opts, "focus", &JsValue::TRUE);
            }
            let value = p.value;
            let on_change = Closure::<dyn Fn(JsValue)>::new(move |t: JsValue| {
                value.try_set(t.as_string().unwrap_or_default());
            });
            set(&opts, "onChange", on_change.as_ref());
            // The owner runs after the bundle's ex handler returns: it may unmount this editor.
            let on_write = p.on_write;
            let write = Closure::<dyn Fn(JsValue)>::new(move |_| {
                if let Some(cb) = on_write {
                    set_timeout(move || cb.run(()), Duration::ZERO);
                }
            });
            set(&opts, "onWrite", write.as_ref());
            let on_quit = p.on_quit;
            let quit = Closure::<dyn Fn(JsValue)>::new(move |force: JsValue| {
                let force = force.is_truthy();
                if let Some(cb) = on_quit {
                    set_timeout(move || cb.run(force), Duration::ZERO);
                }
            });
            set(&opts, "onQuit", quit.as_ref());
            let s = p.status;
            let status = Closure::<StatusFn>::new(
                move |mode: JsValue, pending: JsValue, line: JsValue, col: JsValue| {
                    let n = |v: JsValue| v.as_f64().map_or(1, |f| f as u32);
                    s.mode.try_set(mode.as_string().unwrap_or_default());
                    s.pending.try_set(pending.as_string().unwrap_or_default());
                    s.line_col.try_set((n(line), n(col)));
                },
            );
            set(&opts, "onStatus", status.as_ref());
            let Ok(handle) = mount(&host, &opts) else {
                p.failed.try_set(true);
                return;
            };
            let done = Mounted {
                handle,
                _callbacks: vec![on_change, write, quit],
                _status: status,
            };
            // A component disposed during the load gets its view back here and drops it.
            if view.try_set_value(Some(done)).is_none() {
                p.mounted.try_set(true);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ex_attr_maps_flags() {
        let ex = |write, quit| Ex { write, quit }.attr();
        assert_eq!(ex(false, false), "");
        assert_eq!(ex(true, false), "w");
        assert_eq!(ex(false, true), "q");
        assert_eq!(ex(true, true), "wq");
    }

    #[test]
    fn pill_names_vim_modes_and_plain() {
        assert_eq!(pill("normal"), ("mode normal", "NORMAL"));
        assert_eq!(pill("insert"), ("mode insert", "INSERT"));
        assert_eq!(pill("visual"), ("mode visual", "VISUAL"));
        assert_eq!(pill("plain"), ("", "Plain"));
        assert_eq!(pill(""), ("", "Plain"));
    }
}
