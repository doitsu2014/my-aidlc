//! dtech-aidlc-web: the dashboard and hub board (HTTP on 127.0.0.1), built on dtech-aidlc-core.
//! Feature `ssr`: the server and the server render. Feature `hydrate`: the browser half (wasm).
pub mod app;
#[cfg(feature = "ssr")]
pub mod monitor;

/// The wasm entry: reads the mode the server rendered with, then hydrates the page.
#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    let mode = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.query_selector("meta[name=dtech-mode]").ok().flatten())
        .and_then(|m| m.get_attribute("content"))
        .map_or(app::Mode::Repo, |c| app::Mode::parse(&c));
    leptos::mount::hydrate_body(move || {
        leptos::prelude::provide_context(mode);
        leptos::prelude::view! { <app::App/> }
    });
}
