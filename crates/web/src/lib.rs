//! dtech-aidlc-web: the dashboard and hub board (HTTP on 127.0.0.1), built on dtech-aidlc-core.
//! Feature `ssr`: the server and the server render. Feature `hydrate`: the browser half (wasm).
pub mod app;
#[cfg(feature = "ssr")]
pub mod monitor;

/// The wasm entry: reads the mode the server rendered with, then hydrates the page.
#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    std::panic::set_hook(Box::new(say_where));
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

/// A panic ends the wasm with "unreachable" and no reason. Only the place in the code goes to the
/// console: the message of a panic can hold data of the page.
#[cfg(feature = "hydrate")]
fn say_where(info: &std::panic::PanicHookInfo) {
    if let Some(at) = info.location() {
        let place = format!("panic at {}:{}:{}", at.file(), at.line(), at.column());
        web_sys::console::error_1(&place.into());
    }
}

#[cfg(test)]
mod site_check_tests {
    include!("../site_check.rs");

    /// P3b AC8: a partial `pkg/` is not a site.
    #[test]
    fn site_complete_needs_js_wasm_css() {
        let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(!site_complete(&names(&["a.js"])));
        assert!(!site_complete(&names(&["a.js", "a.wasm"])));
        assert!(site_complete(&names(&["a.js", "a.wasm", "a.css"])));
        assert!(!site_complete(&names(&[])));
    }
}
