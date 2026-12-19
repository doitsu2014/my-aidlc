//! The Markdown editor. The first render (SSR included) is a plain `<textarea>`; after hydration
//! the vendored CodeMirror + Vim bundle (`/editor.min.js`, global `DtechEditor`) is loaded through
//! the nonce'd `LOADER_JS` and mounted in a shadow root on the always-rendered host. If loading or
//! mounting fails, the textarea stays.

use super::ui;
use leptos::prelude::*;

/// Defines `window.dtechEditorLoad`. A dynamic `import()` is governed by `script-src 'self'` and
/// is not a Trusted Types sink, unlike a `<script>` whose `src` is set from code.
pub const LOADER_JS: &str = "window.dtechEditorLoad=()=>import('/editor.min.js')";

/// A multi-line Markdown editor bound to `value`. `on_write` runs on the Vim `:w`.
#[component]
pub fn MarkdownEditor(
    #[prop(into)] label: String,
    value: RwSignal<String>,
    #[prop(optional, into)] placeholder: Option<String>,
    #[prop(optional)] rows: Option<u32>,
    #[prop(optional)] on_write: Option<Callback<()>>,
) -> impl IntoView {
    let host = NodeRef::<leptos::html::Div>::new();
    let mounted = RwSignal::new(false);
    #[cfg(feature = "hydrate")]
    bundle::mount_on_load(host, value, label.clone(), on_write, mounted);
    #[cfg(not(feature = "hydrate"))]
    let _ = on_write;
    let textarea = move || {
        (!mounted.get()).then(|| {
            ui! {
                <textarea rows=rows.unwrap_or(16) spellcheck="false" class="w-full font-mono" aria-label=label.clone()
                    placeholder=placeholder.clone() prop:value=move || value.get()
                    on:input=move |ev| value.set(event_target_value(&ev))></textarea>
            }
        })
    };
    ui! {
        <div class="flex flex-col">
            {textarea}
            <div data-dtech-editor="" class="w-full min-h-64" hidden=move || !mounted.get() node_ref=host></div>
        </div>
    }
}

/// The bundle glue, in the browser only (like `chart.rs`).
#[cfg(feature = "hydrate")]
mod bundle {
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
        #[wasm_bindgen(method)]
        fn destroy(this: &Handle);
    }

    /// A mounted view and the Rust closures it calls; destroyed when dropped.
    struct Mounted {
        handle: Handle,
        _callbacks: Vec<Closure<dyn Fn(JsValue)>>,
    }

    impl Drop for Mounted {
        fn drop(&mut self) {
            self.handle.destroy();
        }
    }

    fn set(o: &js_sys::Object, key: &str, v: &JsValue) {
        let _ = js_sys::Reflect::set(o, &JsValue::from_str(key), v);
    }

    /// Once the host exists: loads the bundle, then mounts on it. On success `mounted` swaps the
    /// textarea for the host; any error leaves the textarea. The view is destroyed with the component.
    pub(super) fn mount_on_load(
        host: NodeRef<leptos::html::Div>,
        value: RwSignal<String>,
        label: String,
        on_write: Option<Callback<()>>,
        mounted: RwSignal<bool>,
    ) {
        let view = StoredValue::new_local(None::<Mounted>);
        on_cleanup(move || {
            view.try_update_value(Option::take);
        });
        host.on_load(move |el| mount_later(el.into(), value, label, on_write, mounted, view));
    }

    fn mount_later(
        host: JsValue,
        value: RwSignal<String>,
        label: String,
        on_write: Option<Callback<()>>,
        mounted: RwSignal<bool>,
        view: StoredValue<Option<Mounted>, LocalStorage>,
    ) {
        leptos::task::spawn_local(async move {
            let Ok(promise) = load() else { return };
            if JsFuture::from(promise).await.is_err() {
                return;
            }
            let Some(text) = value.try_get_untracked() else {
                return;
            };
            let opts = js_sys::Object::new();
            set(&opts, "value", &JsValue::from_str(&text));
            set(&opts, "vim", &JsValue::TRUE);
            set(&opts, "label", &JsValue::from_str(&label));
            set(&opts, "write", &JsValue::from_bool(on_write.is_some()));
            let on_change = Closure::<dyn Fn(JsValue)>::new(move |t: JsValue| {
                value.try_set(t.as_string().unwrap_or_default());
            });
            set(&opts, "onChange", on_change.as_ref());
            // The owner runs after the bundle's ex handler returns: it may unmount this editor.
            let write = Closure::<dyn Fn(JsValue)>::new(move |_| {
                if let Some(cb) = on_write {
                    set_timeout(move || cb.run(()), Duration::ZERO);
                }
            });
            set(&opts, "onWrite", write.as_ref());
            let Ok(handle) = mount(&host, &opts) else {
                return;
            };
            let done = Mounted {
                handle,
                _callbacks: vec![on_change, write],
            };
            // A component disposed during the load gets its view back here and drops it.
            if view.try_set_value(Some(done)).is_none() {
                mounted.try_set(true);
            }
        });
    }
}
