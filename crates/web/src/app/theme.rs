//! The colour theme (Graphite dark, Porcelain light): `data-theme` on `<html>`, kept in one
//! browser-storage key. This is the only file in `src/app` allowed to use browser storage, and
//! only for `THEME_KEY` (the storage guard test in `monitor/http.rs` checks it).

use super::ui;
use leptos::prelude::*;

pub const THEME_KEY: &str = "dtech-aidlc.theme";

/// Runs before first paint (inline, with this response's nonce): only the exact value
/// `light` changes anything; a missing, blocked or odd value keeps dark.
pub const PRE_HYDRATE_JS: &str = "try{if(localStorage.getItem('dtech-aidlc.theme')==='light')document.documentElement.setAttribute('data-theme','light')}catch(e){}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
}

impl Theme {
    pub fn as_str(self) -> &'static str {
        match self {
            Theme::Dark => "dark",
            Theme::Light => "light",
        }
    }

    /// The stored or applied value: `light` is Light, anything else is Dark.
    pub fn parse(stored: Option<&str>) -> Theme {
        if stored == Some("light") {
            Theme::Light
        } else {
            Theme::Dark
        }
    }

    pub fn toggled(self) -> Theme {
        match self {
            Theme::Dark => Theme::Light,
            Theme::Light => Theme::Dark,
        }
    }
}

/// The theme in use, shared by the switch, the palette and the Monitor charts.
#[derive(Clone, Copy)]
pub struct ThemeSignal(pub RwSignal<Theme>);

/// Provides `ThemeSignal`. It starts Dark, as the server render does; after hydration it takes
/// the theme the pre-hydrate script already applied, so the first client render matches SSR.
pub fn provide_theme() {
    let theme = RwSignal::new(Theme::Dark);
    provide_context(ThemeSignal(theme));
    #[cfg(feature = "hydrate")]
    Effect::new(move |_| {
        let applied = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.document_element())
            .and_then(|el| el.get_attribute("data-theme"));
        theme.set(Theme::parse(applied.as_deref()));
    });
}

/// Applies `theme`: `data-theme` first (so the charts read the new colours), then the stored
/// choice, then the signal. A storage error (private mode) keeps the choice until a reload.
pub fn apply(ThemeSignal(signal): ThemeSignal, theme: Theme) {
    #[cfg(feature = "hydrate")]
    {
        if let Some(el) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.document_element())
        {
            let _ = el.set_attribute("data-theme", theme.as_str());
        }
        store(theme);
    }
    signal.set(theme);
}

/// The Dark / Light switch in the sidebar.
#[component]
pub fn ThemeSwitch() -> impl IntoView {
    let shared = expect_context::<ThemeSignal>();
    let ThemeSignal(current) = shared;
    let button = move |id: &'static str, label: &'static str, theme: Theme| {
        ui! {
            <button id=id type="button" aria-pressed=move || (current.get() == theme).to_string()
                on:click=move |_| apply(shared, theme)>{label}</button>
        }
    };
    ui! {
        <div class="seg" role="group" aria-label="Theme">
            {button("theme-dark", "Dark", Theme::Dark)}
            {button("theme-light", "Light", Theme::Light)}
        </div>
    }
}

/// On one line on purpose: the storage guard checks that each storage line names `THEME_KEY`.
#[cfg(feature = "hydrate")]
#[rustfmt::skip]
fn store(theme: Theme) { if let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) { let _ = s.set_item(THEME_KEY, theme.as_str()); } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_light_is_light() {
        assert_eq!(Theme::parse(Some("light")), Theme::Light);
    }

    #[test]
    fn parse_dark_none_or_other_is_dark() {
        for stored in [Some("dark"), None, Some("x"), Some("Light")] {
            assert_eq!(Theme::parse(stored), Theme::Dark, "{stored:?}");
        }
    }

    #[test]
    fn as_str_round_trips() {
        for t in [Theme::Dark, Theme::Light] {
            assert_eq!(Theme::parse(Some(t.as_str())), t);
            assert_eq!(t.toggled().toggled(), t);
        }
    }
}
