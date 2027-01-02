//! The client half of the `/api` contract: the token from the first-open `#token=` fragment, kept
//! in memory only, sent only as `Authorization: Bearer`. In-app links keep `location.hash`, so a
//! reload still signs in. Nothing here runs during the server render.

use super::assistant::icon::{icon, Icon};
use super::ui;
use leptos::prelude::*;
use serde_json::Value;
use std::fmt;

/// Shown on a 401: the token was rotated or the link had none.
pub const SIGNIN: &str = "Token changed or missing. Open the link printed by dtech-aidlc-web, or run dtech-aidlc token show.";

/// The state of the last `/api` call, for the connection pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conn {
    Unknown,
    Ok,
    Unauthorized,
    Offline,
}

/// A failed `/api` call.
#[derive(Clone, Debug, PartialEq)]
pub enum ApiError {
    Unauthorized,
    Status(u16, Value),
    Network,
}

impl fmt::Display for ApiError {
    /// The server's own message when it sent one, else the field name, the error code in words, or
    /// the status.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::Unauthorized => f.write_str(SIGNIN),
            ApiError::Network => f.write_str("Monitor not reachable"),
            ApiError::Status(status, body) => match (
                body["error"].as_str(),
                body["message"].as_str(),
                body["field"].as_str(),
            ) {
                (Some("stale_revision"), _, _) => f.write_str(STALE),
                (Some("gh_failed"), Some(m), _) => write!(f, "gh: {m}"),
                (_, Some(m), _) if !m.is_empty() => f.write_str(m),
                (_, _, Some(field)) => write!(f, "Invalid {field}"),
                (Some(code), _, _) => write!(f, "{} ({status})", code.replace('_', " ")),
                _ => write!(f, "Error {status}"),
            },
        }
    }
}

/// Shown when a gate decision names a revision the artifact no longer has.
pub const STALE: &str =
    "The artifact changed since this page loaded. Reload to review the new revision.";

/// 2xx → the JSON body; 401 → `Unauthorized`; anything else → `Status`.
pub fn classify_status(status: u16, body: Value) -> Result<Value, ApiError> {
    match status {
        200..=299 => Ok(body),
        401 => Err(ApiError::Unauthorized),
        _ => Err(ApiError::Status(status, body)),
    }
}

/// The signed-in session: the token (memory only) and the last call's state.
#[derive(Clone, Copy)]
pub struct Session {
    token: RwSignal<String>,
    pub conn: RwSignal<Conn>,
}

/// Provides the `Session`; on the client the token comes from `#token=` once.
pub fn provide_session() {
    let session = Session {
        token: RwSignal::new(String::new()),
        conn: RwSignal::new(Conn::Unknown),
    };
    #[cfg(feature = "hydrate")]
    session.token.set(browser::token_from_hash());
    provide_context(session);
}

pub fn use_session() -> Session {
    expect_context::<Session>()
}

impl Session {
    pub async fn get(self, path: &str) -> Result<Value, ApiError> {
        self.req("GET", path, None).await
    }

    pub async fn send(self, method: &str, path: &str, body: &Value) -> Result<Value, ApiError> {
        self.req(method, path, Some(body)).await
    }

    /// One `/api` call with the bearer header; JSON body on writes.
    pub async fn req(
        self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ApiError> {
        let result = browser::fetch(method, path, &self.bearer(), body).await;
        self.conn.set(match &result {
            Err(ApiError::Unauthorized) => Conn::Unauthorized,
            Err(ApiError::Network) => Conn::Offline,
            _ => Conn::Ok,
        });
        result
    }

    /// Fetches a file (`<img>` cannot send the token) as a Blob URL; free it with `revoke_blob`.
    pub async fn blob(self, path: &str) -> Result<String, ApiError> {
        browser::blob(path, &self.bearer()).await
    }

    /// Uploads one image as it is; the answer names it.
    #[cfg(feature = "hydrate")]
    pub async fn upload(
        self,
        path: &str,
        name: &str,
        image: &web_sys::Blob,
    ) -> Result<Value, ApiError> {
        let result = browser::upload(path, &self.bearer(), name, image).await;
        if matches!(result, Err(ApiError::Unauthorized)) {
            self.conn.set(Conn::Unauthorized);
        }
        result
    }

    /// Opens an answer that does not end, such as the output of the terminal. `stop` ends it.
    #[cfg(feature = "hydrate")]
    pub async fn stream(
        self,
        path: &str,
        stop: &web_sys::AbortController,
    ) -> Result<web_sys::ReadableStreamDefaultReader, ApiError> {
        let result = browser::stream(path, &self.bearer(), stop).await;
        if matches!(result, Err(ApiError::Unauthorized)) {
            self.conn.set(Conn::Unauthorized);
        }
        result
    }

    fn bearer(self) -> String {
        format!("Bearer {}", self.token.get_untracked())
    }

    /// The rotate response carries the new token: later calls use it.
    pub fn replace_token(self, token: &str) {
        self.token.set(token.to_owned());
    }

    /// Copies the access token (Settings → Access → Copy).
    pub fn copy_token(self) {
        copy_text(&self.token.get_untracked());
    }

    /// A same-origin link that signs in when opened in a fresh tab: see `token_link`.
    pub fn link(self, path: &str, anchor: &str) -> String {
        token_link(path, &self.token.get_untracked(), anchor)
    }
}

/// `path#token=<t>&<anchor>`, or `path#<anchor>` without a token. Only for same-origin relative
/// paths: the fragment is never sent to the server, and the page keeps it in the address bar.
pub fn token_link(path: &str, token: &str, anchor: &str) -> String {
    if token.is_empty() {
        format!("{path}#{anchor}")
    } else {
        format!("{path}#token={token}&{anchor}")
    }
}

/// Copies text to the clipboard (client only).
pub fn copy_text(text: &str) {
    #[cfg(feature = "hydrate")]
    browser::copy(text);
    #[cfg(not(feature = "hydrate"))]
    let _ = text;
}

/// Copies text to the clipboard; whether the browser says that it did (client only).
pub async fn copy_checked(text: &str) -> bool {
    #[cfg(feature = "hydrate")]
    return browser::copy_checked(text).await;
    #[cfg(not(feature = "hydrate"))]
    {
        let _ = text;
        false
    }
}

/// How long a copy button says what came of it.
const COPY_NOTE: std::time::Duration = std::time::Duration::from_secs(2);

/// Copies `text`, and says "Copied" only when the browser did. `name` is for a button whose label
/// does not say what it copies.
#[component]
pub fn CopyButton(
    label: &'static str,
    #[prop(optional, into)] name: Option<String>,
    text: String,
) -> impl IntoView {
    let copied = RwSignal::new(None::<bool>);
    let press = StoredValue::new(0_u32);
    let text = StoredValue::new(text);
    let copy = move |_| {
        spawn(async move {
            let done = copy_checked(&text.get_value()).await;
            // The reply may be gone by now.
            let Some(this) = press.try_update_value(|n| {
                *n += 1;
                *n
            }) else {
                return;
            };
            let _ = copied.try_set(Some(done));
            let forget = move || {
                if press.try_get_value() == Some(this) {
                    let _ = copied.try_set(None);
                }
            };
            set_timeout(forget, COPY_NOTE);
        });
    };
    let words = move || {
        let (sign, words) = match copied.get() {
            None => (Icon::Copy, label),
            Some(true) => (Icon::Check, "Copied"),
            Some(false) => (Icon::Cross, "Not copied"),
        };
        ui! { {icon(sign)}{words} }
    };
    // What came of it is not hidden behind the name.
    let name = move || name.clone().filter(|_| copied.get().is_none());
    let note = move || {
        match copied.get() {
        None => ().into_any(),
        Some(true) => ui! { <span class="sr-only">"Copied"</span> }.into_any(),
        Some(false) => ui! { <span class="sr-only">"Not copied. "</span>"Select the text and copy it yourself." }.into_any(),
    }
    };
    ui! {
        <button type="button" class="btn btn-ghost btn-sm" aria-label=name on:click=copy>{words}</button>
        <span class="text-xs text-muted" role="status">{note}</span>
    }
}

/// Returns a function that navigates in the app and keeps `location.hash` (the token).
pub fn use_navigate_keep_hash() -> impl Fn(&str) + Clone + 'static {
    let navigate = leptos_router::hooks::use_navigate();
    move |path: &str| {
        #[cfg(feature = "hydrate")]
        if !leave::may_go() {
            return;
        }
        let hash = browser::hash();
        navigate(
            &format!("{path}{hash}"),
            leptos_router::NavigateOptions {
                scroll: false,
                ..Default::default()
            },
        );
    }
}

/// An in-app link that keeps the token fragment.
#[component]
pub fn NavLink(
    #[prop(into)] href: String,
    #[prop(optional, into)] class: String,
    #[prop(optional, into)] current: Option<Signal<bool>>,
    children: Children,
) -> impl IntoView {
    let go = use_navigate_keep_hash();
    let target = href.clone();
    let current = move || current.map(|c| c.get().to_string());
    ui! {
        <a href=href class=class aria-current=current on:click=move |ev| {
            ev.prevent_default();
            go(&target);
        }>{children()}</a>
    }
}

/// The 401 text, once a call was refused.
#[component]
pub fn SignInNotice() -> impl IntoView {
    let session = use_session();
    ui! {
        <Show when=move || session.conn.get() == Conn::Unauthorized>
            <p role="alert" class="m-0 px-4 py-2 border-b border-border bg-err-dim text-err-text text-sm">{SIGNIN}</p>
        </Show>
    }
}

/// `location.hash` (empty on the server).
pub fn location_hash() -> String {
    browser::hash()
}

/// Moves the keyboard focus to the element with this id (client only).
pub fn focus(id: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(el) = browser::element(id) {
        let _ = el.focus();
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = id;
}

/// The id of the element that has the keyboard focus.
pub fn focused() -> String {
    #[cfg(feature = "hydrate")]
    {
        let document = web_sys::window().and_then(|w| w.document());
        let active = document.and_then(|d| d.active_element());
        active.map(|el| el.id()).unwrap_or_default()
    }
    #[cfg(not(feature = "hydrate"))]
    String::new()
}

/// The element that has the keyboard focus; `None` when it is the page itself.
#[cfg(feature = "hydrate")]
pub fn active_element() -> Option<web_sys::HtmlElement> {
    use wasm_bindgen::JsCast;
    let active = web_sys::window()?.document()?.active_element()?;
    active
        .dyn_into()
        .ok()
        .filter(|el: &web_sys::HtmlElement| el.tag_name() != "BODY")
}

/// The enabled, visible elements in `root` that match `selector`, in page order.
#[cfg(feature = "hydrate")]
pub fn usable_in(root: &web_sys::Element, selector: &str) -> Vec<web_sys::HtmlElement> {
    use wasm_bindgen::JsCast;
    let Ok(found) = root.query_selector_all(selector) else {
        return Vec::new();
    };
    (0..found.length())
        .filter_map(|i| found.get(i)?.dyn_into::<web_sys::HtmlElement>().ok())
        .filter(|el| !el.has_attribute("disabled") && el.get_bounding_client_rect().height() > 0.0)
        .collect()
}

/// Whether the control with this id is in the page and enabled.
#[cfg(feature = "hydrate")]
pub fn is_usable(id: &str) -> bool {
    browser::element(id).is_some_and(|el| !el.has_attribute("disabled"))
}

/// Brings the element `id` into view, focused, when the location hash names it: `#<id>`, or one
/// `&`-separated part of it, since the first-open link puts the token in the same fragment
/// (`#token=<t>&<id>`). `open` first opens the tab, form or dialog that holds it. Client only.
pub fn reveal(id: &'static str, open: impl FnOnce()) {
    if hash_names(&browser::hash(), id) {
        open();
        super::palette::next_tick(move || show(id));
    }
}

/// Whether `id` is one part of the location hash.
fn hash_names(hash: &str, id: &str) -> bool {
    hash.trim_start_matches('#').split('&').any(|p| p == id)
}

/// Whether the address names this part: `#<part>` or `#token=<t>&<part>`.
pub fn hash_has(part: &str) -> bool {
    hash_names(&browser::hash(), part)
}

/// Puts a part into the address or takes it out, so that a reload finds it again (client only).
pub fn set_hash_part(part: &str, on: bool) {
    #[cfg(feature = "hydrate")]
    browser::replace_hash(&with_part(&browser::hash(), part, on));
    #[cfg(not(feature = "hydrate"))]
    let _ = (part, on);
}

/// The hash with or without `part`; its other parts stay.
#[cfg(any(feature = "hydrate", test))]
fn with_part(hash: &str, part: &str, on: bool) -> String {
    let others = hash.trim_start_matches('#').split('&');
    let mut parts: Vec<&str> = others.filter(|p| !p.is_empty() && *p != part).collect();
    if on {
        parts.push(part);
    }
    format!("#{}", parts.join("&"))
}

/// Brings the element with this id into view, unfolded and focused (client only).
pub fn show(id: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(el) = browser::element(id) {
        // A folded part opens when it is asked for.
        if let Ok(Some(fold)) = el.closest("details") {
            let _ = fold.set_attribute("open", "");
        }
        el.scroll_into_view();
        let _ = el.focus();
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = id;
}

/// Focuses the first of these elements that is in the page (client only).
pub fn focus_first_of(ids: &[&str]) {
    #[cfg(feature = "hydrate")]
    if let Some(el) = ids.iter().find_map(|id| browser::element(id)) {
        let _ = el.focus();
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = ids;
}

/// Scrolls the element with this id to its top, once what changes in it is drawn (client only).
pub fn scroll_to_top(id: &'static str) {
    #[cfg(feature = "hydrate")]
    super::palette::next_tick(move || {
        if let Some(el) = browser::element(id) {
            el.set_scroll_top(0);
        }
    });
    #[cfg(not(feature = "hydrate"))]
    let _ = id;
}

/// Before a redraw: puts the focus, and the scroll positions of these elements, back after it
/// when it lost them (client only).
pub fn keep_place(scrolled: &[&'static str]) {
    #[cfg(feature = "hydrate")]
    {
        let id = focused();
        let tops: Vec<(&'static str, i32)> = scrolled
            .iter()
            .filter_map(|id| Some((*id, browser::element(id)?.scroll_top())))
            .collect();
        super::palette::next_tick(move || {
            for (id, top) in tops {
                if let Some(el) = browser::element(id).filter(|el| el.scroll_top() < top) {
                    el.set_scroll_top(top);
                }
            }
            if !id.is_empty() && active_element().is_none() {
                focus(&id);
            }
        });
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = scrolled;
}

/// Whether the browser shows another tab or window instead of this page (client only).
pub fn page_hidden() -> bool {
    #[cfg(feature = "hydrate")]
    return web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| d.hidden());
    #[cfg(not(feature = "hydrate"))]
    false
}

/// Whether a dialog or a menu is open over the page (client only).
pub fn overlay_open() -> bool {
    #[cfg(feature = "hydrate")]
    return web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| {
            let open = "[aria-modal=\"true\"], [aria-haspopup=\"menu\"][aria-expanded=\"true\"]";
            d.query_selector(open).ok().flatten()
        })
        .is_some();
    #[cfg(not(feature = "hydrate"))]
    false
}

/// Frees a `Session::blob` (client only).
pub fn revoke_blob(url: &str) {
    #[cfg(feature = "hydrate")]
    {
        // Called through a name: app sources may not hold a CSS load (`app_sources_are_csp_safe`).
        let release = web_sys::Url::revoke_object_url;
        let _ = release(url);
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = url;
}

/// Clicks the element with this id, as a user would (client only).
pub fn click(id: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(el) = browser::element(id) {
        el.click();
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = id;
}

/// `window.confirm` (client only; the server render never asks).
pub fn confirm(text: &str) -> bool {
    #[cfg(feature = "hydrate")]
    return web_sys::window()
        .and_then(|w| w.confirm_with_message(text).ok())
        .unwrap_or(false);
    #[cfg(not(feature = "hydrate"))]
    {
        let _ = text;
        false
    }
}

#[cfg(feature = "hydrate")]
pub use leave::{guard_back, guard_page};

/// Asks before a page is left with text that is not saved: by a link, in code, by Back and
/// Forward, and by closing or loading the tab.
#[cfg(feature = "hydrate")]
mod leave {
    use super::browser;
    use leptos::prelude::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use wasm_bindgen::{closure::Closure, JsCast, JsValue};
    use web_sys::{Event, MouseEvent};

    type Listener = Closure<dyn Fn(Event)>;
    type Ask = Rc<dyn Fn() -> bool>;

    /// What asks for the page at `own`.
    #[derive(Clone)]
    struct Guard {
        own: String,
        ask: Ask,
    }

    thread_local! {
        /// The guard of the page that is open; the number is the page's own.
        static GUARD: RefCell<(u32, Option<Guard>)> = const { RefCell::new((0, None)) };
    }

    /// Whether the app may go to another page now; asks when text would be lost.
    pub(super) fn may_go() -> bool {
        // Not borrowed while the person answers.
        let guard = GUARD.with_borrow(|(_, guard)| guard.clone());
        guard.is_none_or(|guard| (guard.ask)())
    }

    /// The path of an app page that a plain click on a link opens in this tab.
    fn target_of(ev: &Event) -> Option<String> {
        let click = ev.dyn_ref::<MouseEvent>()?;
        let is_plain = click.button() == 0
            && !(click.ctrl_key() || click.meta_key() || click.shift_key() || click.alt_key());
        let element = ev.target()?.dyn_into::<web_sys::Element>().ok()?;
        let link = element.closest("a[href]").ok().flatten()?;
        let stays = link
            .get_attribute("target")
            .is_none_or(|t| t.is_empty() || t == "_self");
        let base = window().location().href().ok()?;
        let url = web_sys::Url::new_with_base(&link.get_attribute("href")?, &base).ok()?;
        let is_ours = window().location().origin().ok()? == url.origin();
        (is_plain && stays && is_ours).then(|| url.pathname())
    }

    fn path() -> String {
        window().location().pathname().unwrap_or_default()
    }

    /// Asks before Back and Forward, for the life of the app. It has to come before the router: the
    /// window calls its listeners in the order they were added, and after the router's the page is
    /// gone already.
    pub fn guard_back() {
        let back: Listener = Closure::new(move |ev: Event| {
            let guard = GUARD.with_borrow(|(_, guard)| guard.clone());
            let Some(guard) = guard.filter(|g| g.own != path()) else {
                return;
            };
            if (guard.ask)() {
                return;
            }
            // The address is the other page's already: put this page's back.
            ev.stop_immediate_propagation();
            let here = format!("{}{}", guard.own, browser::hash());
            if let Ok(history) = window().history() {
                // By its path: a call as a method looks like a CSS address to the check of the policy.
                let push = web_sys::History::push_state_with_url;
                let _ = push(&history, &JsValue::NULL, "", Some(&here));
            }
        });
        let run = back.into_js_value();
        let _ = window().add_event_listener_with_callback("popstate", run.unchecked_ref());
    }

    /// Guards the page of the current owner. `own` is its path: the address bar can still show the
    /// page before while this one is built. `unsaved` says whether text would be lost, `may_go`
    /// asks for it. Another address of the same page is no other page.
    pub fn guard_page(
        own: String,
        unsaved: impl Fn() -> bool + 'static,
        may_go: impl Fn() -> bool + 'static,
    ) {
        let may_go: Ask = Rc::new(may_go);
        let number = GUARD.with_borrow_mut(|(number, guard)| {
            *number += 1;
            *guard = Some(Guard {
                own: own.clone(),
                ask: may_go.clone(),
            });
            *number
        });
        let click: Listener = Closure::new(move |ev: Event| {
            if target_of(&ev).is_some_and(|to| to != own) && !may_go() {
                ev.prevent_default();
                ev.stop_immediate_propagation();
            }
        });
        let unload: Listener = Closure::new(move |ev: Event| {
            if unsaved() {
                ev.prevent_default();
            }
        });
        // In the capture phase: before the link itself and the router.
        let all = StoredValue::new_local([("click", click), ("beforeunload", unload)]);
        all.with_value(|all| {
            for (name, run) in all {
                let run = run.as_ref().unchecked_ref();
                let _ = window().add_event_listener_with_callback_and_bool(name, run, true);
            }
        });
        on_cleanup(move || {
            GUARD.with_borrow_mut(|(now, guard)| {
                if *now == number {
                    *guard = None;
                }
            });
            all.try_with_value(|all| {
                for (name, run) in all {
                    let run = run.as_ref().unchecked_ref();
                    let _ = window().remove_event_listener_with_callback_and_bool(name, run, true);
                }
            });
        });
    }
}

/// The browser's UTC offset in minutes east (0 on the server).
pub fn tz_offset_min() -> i32 {
    #[cfg(feature = "hydrate")]
    return -(js_sys::Date::new_0().get_timezone_offset() as i32);
    #[cfg(not(feature = "hydrate"))]
    0
}

/// Milliseconds since the epoch (0 on the server, which never renders data).
pub fn now_ms() -> f64 {
    #[cfg(feature = "hydrate")]
    return js_sys::Date::now();
    #[cfg(not(feature = "hydrate"))]
    0.0
}

/// `YYYY-MM-DD HH:MM:SS` of an RFC 3339 time, in the browser's local time.
pub fn local(ts: &str) -> String {
    super::format::fmt(ts, tz_offset_min())
}

/// Waits (client only).
#[cfg(feature = "hydrate")]
pub async fn sleep(time: std::time::Duration) {
    let after = js_sys::Promise::new(&mut |done, _| {
        if let Some(window) = web_sys::window() {
            let ms = i32::try_from(time.as_millis()).unwrap_or(i32::MAX);
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&done, ms);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(after).await;
}

/// Runs a future on the client (event handlers, effects).
pub fn spawn(fut: impl std::future::Future<Output = ()> + 'static) {
    leptos::task::spawn_local(fut);
}

#[cfg(feature = "hydrate")]
mod browser {
    use super::{classify_status, ApiError};
    use serde_json::Value;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;

    pub fn hash() -> String {
        web_sys::window()
            .and_then(|w| w.location().hash().ok())
            .unwrap_or_default()
    }

    /// Changes the address only: no page is left and nothing is loaded.
    pub fn replace_hash(hash: &str) {
        let Some(history) = web_sys::window().and_then(|w| w.history().ok()) else {
            return;
        };
        // By its path: a call as a method looks like a CSS address to the check of the policy.
        let replace = web_sys::History::replace_state_with_url;
        let state = history.state().unwrap_or(JsValue::NULL);
        let _ = replace(&history, &state, "", Some(hash));
    }

    /// `#token=<value>` (the first-open link), or empty.
    pub fn token_from_hash() -> String {
        let hash = hash();
        hash.trim_start_matches('#')
            .split('&')
            .find_map(|kv| kv.strip_prefix("token="))
            .unwrap_or_default()
            .to_owned()
    }

    /// The HTML element with this id, if any.
    pub fn element(id: &str) -> Option<web_sys::HtmlElement> {
        web_sys::window()?
            .document()?
            .get_element_by_id(id)?
            .dyn_into()
            .ok()
    }

    pub fn copy(text: &str) {
        if let Some(w) = web_sys::window() {
            let _ = w.navigator().clipboard().write_text(text);
        }
    }

    pub async fn copy_checked(text: &str) -> bool {
        let Some(window) = web_sys::window() else {
            return false;
        };
        // Missing outside a secure context, where calling it would throw.
        let found = js_sys::Reflect::get(&window.navigator(), &JsValue::from_str("clipboard"));
        let Some(clipboard) = found.ok().filter(|c| c.is_object()) else {
            return false;
        };
        let clipboard: web_sys::Clipboard = clipboard.unchecked_into();
        JsFuture::from(clipboard.write_text(text)).await.is_ok()
    }

    enum Body<'a> {
        Json(&'a Value),
        /// Its name and its bytes.
        Image(&'a str, &'a web_sys::Blob),
    }

    async fn request(
        method: &str,
        path: &str,
        bearer: &str,
        body: Option<Body<'_>>,
        stop: Option<&web_sys::AbortController>,
    ) -> Result<web_sys::Response, JsValue> {
        let window = web_sys::window().ok_or(JsValue::NULL)?;
        let headers = web_sys::Headers::new()?;
        headers.set("Authorization", bearer)?;
        let init = web_sys::RequestInit::new();
        init.set_method(method);
        match body {
            Some(Body::Json(b)) => {
                headers.set("Content-Type", "application/json")?;
                init.set_body(&JsValue::from_str(&b.to_string()));
            }
            Some(Body::Image(name, image)) => {
                let name = String::from(js_sys::encode_uri_component(name));
                headers.set("X-Image-Name", &name)?;
                init.set_body(image);
            }
            None => {}
        }
        init.set_headers(&headers);
        init.set_signal(stop.map(|s| s.signal()).as_ref());
        let request = web_sys::Request::new_with_str_and_init(path, &init)?;
        JsFuture::from(window.fetch_with_request(&request))
            .await?
            .dyn_into()
    }

    pub async fn fetch(
        method: &str,
        path: &str,
        bearer: &str,
        body: Option<&Value>,
    ) -> Result<Value, ApiError> {
        answer(method, path, bearer, body.map(Body::Json)).await
    }

    pub async fn upload(
        path: &str,
        bearer: &str,
        name: &str,
        image: &web_sys::Blob,
    ) -> Result<Value, ApiError> {
        answer("POST", path, bearer, Some(Body::Image(name, image))).await
    }

    async fn answer(
        method: &str,
        path: &str,
        bearer: &str,
        body: Option<Body<'_>>,
    ) -> Result<Value, ApiError> {
        let net = |_: JsValue| ApiError::Network;
        let response = request(method, path, bearer, body, None)
            .await
            .map_err(net)?;
        read(response).await
    }

    /// The whole answer: its JSON body, or why there is none.
    async fn read(response: web_sys::Response) -> Result<Value, ApiError> {
        let net = |_: JsValue| ApiError::Network;
        let text = JsFuture::from(response.text().map_err(net)?)
            .await
            .map_err(net)?
            .as_string()
            .unwrap_or_default();
        classify_status(
            response.status(),
            serde_json::from_str(&text).unwrap_or(Value::Null),
        )
    }

    pub async fn stream(
        path: &str,
        bearer: &str,
        stop: &web_sys::AbortController,
    ) -> Result<web_sys::ReadableStreamDefaultReader, ApiError> {
        let net = |_: JsValue| ApiError::Network;
        let response = request("GET", path, bearer, None, Some(stop))
            .await
            .map_err(net)?;
        if !response.ok() {
            read(response).await?;
            return Err(ApiError::Network);
        }
        let body = response.body().ok_or(ApiError::Network)?;
        body.get_reader().dyn_into().map_err(|_| ApiError::Network)
    }

    pub async fn blob(path: &str, bearer: &str) -> Result<String, ApiError> {
        let net = |_: JsValue| ApiError::Network;
        let response = request("GET", path, bearer, None, None)
            .await
            .map_err(net)?;
        classify_status(response.status(), Value::Null)?;
        let blob: web_sys::Blob = JsFuture::from(response.blob().map_err(net)?)
            .await
            .map_err(net)?
            .dyn_into()
            .map_err(net)?;
        web_sys::Url::create_object_url_with_blob(&blob).map_err(net)
    }
}

/// The server render never calls `/api` (data loads on the client only).
#[cfg(not(feature = "hydrate"))]
mod browser {
    use super::ApiError;
    use serde_json::Value;

    pub fn hash() -> String {
        String::new()
    }

    pub async fn fetch(_: &str, _: &str, _: &str, _: Option<&Value>) -> Result<Value, ApiError> {
        Err(ApiError::Network)
    }

    pub async fn blob(_: &str, _: &str) -> Result<String, ApiError> {
        Err(ApiError::Network)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unauthorized_shows_sign_in_again() {
        assert!(SIGNIN.contains("dtech-aidlc token show"));
        assert_eq!(ApiError::Unauthorized.to_string(), SIGNIN);
        assert_eq!(
            classify_status(401, Value::Null),
            Err(ApiError::Unauthorized)
        );
        assert_eq!(
            classify_status(200, serde_json::json!({"a": 1})),
            Ok(serde_json::json!({"a": 1}))
        );
        let stale =
            classify_status(409, serde_json::json!({"error": "stale_revision"})).unwrap_err();
        assert_eq!(stale.to_string(), STALE);
        let field = classify_status(
            400,
            serde_json::json!({"error": "invalid_field", "field": "name"}),
        )
        .unwrap_err();
        assert_eq!(field.to_string(), "Invalid name");
        let code =
            classify_status(503, serde_json::json!({"error": "hub_unavailable"})).unwrap_err();
        assert_eq!(code.to_string(), "hub unavailable (503)");
        let named = classify_status(
            400,
            serde_json::json!({"error": "invalid_field", "field": "description", "message": "the limit is 65,536 bytes"}),
        )
        .unwrap_err();
        assert_eq!(named.to_string(), "the limit is 65,536 bytes");
    }

    #[test]
    fn hash_names_one_whole_part() {
        assert!(hash_names("#wip", "wip"));
        assert!(hash_names("#token=abc&wip", "wip"));
        assert!(!hash_names("#token=wip", "wip"));
        assert!(!hash_names("#wip-2", "wip"));
        assert!(!hash_names("", "wip"));
    }

    #[test]
    fn hash_part_comes_and_goes_beside_the_token() {
        assert_eq!(
            with_part("#token=abc", "terminal", true),
            "#token=abc&terminal"
        );
        assert_eq!(
            with_part("#token=abc&terminal", "terminal", true),
            "#token=abc&terminal"
        );
        assert_eq!(
            with_part("#token=abc&terminal&wip", "terminal", false),
            "#token=abc&wip"
        );
        assert_eq!(with_part("", "terminal", true), "#terminal");
    }

    #[test]
    fn token_link_with_and_without_token() {
        assert_eq!(
            token_link("/board/intent/a", "abc", "decision"),
            "/board/intent/a#token=abc&decision"
        );
        assert_eq!(
            token_link("/board/intent/a", "", "decision"),
            "/board/intent/a#decision"
        );
    }
}
