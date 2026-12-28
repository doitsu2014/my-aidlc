//! The icons of the Assistant page, drawn inline because the page CSP allows no image from a URL.

use crate::app::ui;
use leptos::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Icon {
    Plus,
    Bin,
    Chip,
    Chats,
    Copy,
    Check,
    Cross,
    Warning,
    Down,
    Stop,
    Ask,
    Clock,
    Minus,
    Again,
    Up,
    Picture,
}

impl Icon {
    fn path(self) -> &'static str {
        match self {
            Icon::Plus => "M8 3v10M3 8h10",
            Icon::Bin => "M2.5 4.5h11M6 4.5V3h4v1.5M4 4.5l.6 8.5h6.8l.6-8.5",
            Icon::Chip => "M5.5 5.5h5v5h-5zM6.5 2.5v3M9.5 2.5v3M6.5 10.5v3M9.5 10.5v3M2.5 6.5h3M2.5 9.5h3M10.5 6.5h3M10.5 9.5h3",
            Icon::Chats => "M2.5 3h11v7.5H7L4 13v-2.5H2.5z",
            Icon::Copy => "M5.5 5.5h8v8h-8zM10.5 5.5v-3h-8v8h3",
            Icon::Check => "m3 8.5 3.2 3.2L13 4.8",
            Icon::Cross => "m4 4 8 8M12 4l-8 8",
            Icon::Down => "M8 3v9.5M4 8.8l4 4 4-4",
            Icon::Ask => "M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11M6.5 6.5c0-2 3-2 3 0 0 1.2-1.5 1.2-1.5 2.4M8 11v.1",
            Icon::Clock => "M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11M8 5v3.2l2 1.3",
            Icon::Minus => "M3.5 8h9",
            Icon::Again => "M13 8a5 5 0 1 1-1.6-3.7M13 2.5v3h-3",
            Icon::Up => "M8 13V3.5M4 7.2 8 3.2l4 4",
            Icon::Picture => "M2.5 3h11v10h-11zM5.5 5.5v1M3 11.5l3-3 2 2 2.5-3 3 3.5",
            Icon::Stop => "M4.5 4.5h7v7h-7z",
            Icon::Warning => "M8 2.5 14 13H2zM8 6.5v3M8 11.2v.1",
        }
    }
}

/// Decoration beside words, or in a control that has a name. It is drawn in the browser only: the one
/// drawing in the page the server sends is the logo of the sidebar. One type for every icon keeps the
/// types of the views around it within the compiler's depth limit.
pub(crate) fn icon(icon: Icon) -> AnyView {
    let drawn = RwSignal::new(false);
    Effect::new(move |_| drawn.set(true));
    let fill = match icon {
        Icon::Stop => "currentColor",
        _ => "none",
    };
    let svg = move || {
        drawn
            .get()
            .then(|| ui! { <svg viewBox="0 0 16 16"><path fill=fill d=icon.path()/></svg> })
    };
    ui! { <span class="icon" aria-hidden="true">{svg}</span> }.into_any()
}
