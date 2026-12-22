//! The App Hub logo: the artwork of `.github/logo.svg`, drawn inline because the page CSP allows no
//! image from a URL. `logo_matches_github_logo_svg` keeps the two the same.

use super::ui;
use leptos::prelude::*;

/// Decoration beside the hub's name, so it has no name of its own.
#[component]
pub fn Logo() -> impl IntoView {
    ui! {
        <svg class="logo" viewBox="0 0 128 128" aria-hidden="true">
            <rect width="128" height="128" rx="28" fill="#111827"/>
            <path d="M109 110 C109 123 19 123 19 110" fill="none" stroke="#6b7280" stroke-width="2.5" stroke-linecap="round"/>
            <path d="M15 113 L19 107 L23 113 Z" fill="#6b7280"/>
            <line x1="13" y1="100" x2="115" y2="100" stroke="#374151" stroke-width="2"/>
            <g fill="none" stroke="#f74c00" stroke-width="5" stroke-linecap="round" stroke-linejoin="round">
            <path d="M40 64 L24 76 L19 92"/>
            <path d="M47 69 L38 80 L37 92"/>
            <path d="M56 72 L54 82 L55 92"/>
            <path d="M72 72 L74 82 L73 92"/>
            <path d="M81 69 L90 80 L91 92"/>
            <path d="M88 64 L104 76 L109 92"/>
            <path d="M36 52 L20 40"/>
            <path d="M92 52 L108 40"/>
            <path d="M57 44 L54 30"/>
            <path d="M71 44 L74 30"/>
            </g>
            <circle cx="18" cy="35" r="11" fill="#f74c00"/>
            <circle cx="110" cy="35" r="11" fill="#f74c00"/>
            <path d="M18 36 L5 27 L12 20 Z" fill="#111827"/>
            <path d="M110 36 L123 27 L116 20 Z" fill="#111827"/>
            <ellipse cx="64" cy="56" rx="32" ry="18" fill="#f74c00"/>
            <ellipse cx="53" cy="48" rx="9" ry="4" fill="#ffffff" fill-opacity="0.25"/>
            <circle cx="54" cy="27" r="6" fill="#ffffff"/>
            <circle cx="74" cy="27" r="6" fill="#ffffff"/>
            <circle cx="55.5" cy="29" r="3" fill="#111827"/>
            <circle cx="75.5" cy="29" r="3" fill="#111827"/>
            <path d="M57 60 Q64 66 71 60" fill="none" stroke="#111827" stroke-width="2.5" stroke-linecap="round"/>
            <rect x="13" y="93" width="12" height="13" rx="3" fill="#5fe08a"/>
            <rect x="31" y="93" width="12" height="13" rx="3" fill="#7c8cff"/>
            <rect x="49" y="93" width="12" height="13" rx="3" fill="#2fd4c0"/>
            <rect x="67" y="93" width="12" height="13" rx="3" fill="#ff8a3d"/>
            <rect x="85" y="93" width="12" height="13" rx="3" fill="#ff6fb5"/>
            <rect x="103" y="93" width="12" height="13" rx="3" fill="#ffd166"/>
        </svg>
    }
    .into_any()
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::{render, Mode};
    use std::collections::BTreeMap;

    const FILE: &str = include_str!("../../../../.github/logo.svg");

    /// The drawn elements in order: the name (`/g` where the group ends) and the attributes. Left
    /// out are the `<svg>` and `<title>` tags and the class the `ui!` macro adds.
    fn shapes(svg: &str) -> Vec<(String, BTreeMap<String, String>)> {
        svg.split('<')
            .skip(1)
            .filter_map(|tag| {
                let tag = tag.split('>').next()?.trim_end_matches('/');
                let (name, mut rest) = tag.split_once(' ').unwrap_or((tag, ""));
                if matches!(name, "svg" | "title" | "!") || (name.starts_with('/') && name != "/g")
                {
                    return None;
                }
                let mut attrs = BTreeMap::new();
                while let Some((key, tail)) = rest.split_once("=\"") {
                    let (value, tail) = tail.split_once('"')?;
                    attrs.insert(key.trim().to_owned(), value.to_owned());
                    rest = tail;
                }
                attrs.remove("class");
                Some((name.to_owned(), attrs))
            })
            .collect()
    }

    /// AC28: same shapes, order, geometry and colours as the file.
    #[test]
    fn logo_matches_github_logo_svg() {
        let html = render(Mode::Hub, || ui! { <Logo/> });
        let (drawn, file) = (shapes(&html), shapes(FILE));
        assert_eq!(drawn, file);
        assert!(file.len() > 30, "{}", file.len());
        assert_eq!(file[0].1["fill"], "#111827");
        for svg in [html.as_str(), FILE] {
            assert!(svg.contains("viewBox=\"0 0 128 128\""), "{svg}");
        }
        assert!(html.contains("aria-hidden=\"true\""), "{html}");
    }
}
