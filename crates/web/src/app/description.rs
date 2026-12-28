//! The description of a task: written as Markdown, previewed, and with images.

use super::client;
use super::format::{description_count, description_error};
use super::images::{named_in, Added, Picker, PickerNotes, Place, ACCEPT};
use super::markdown::MarkdownDoc;
use super::ui;
use leptos::prelude::*;

const NOTICE: &str = "The AI sees them when it works on this task. They go to the AI provider unmasked. They are deleted with the task.";
/// Why a form with a description is not saved yet.
pub const ADDING: &str = "An image is still being added. Save when it is in the text.";
const INPUT: &str = "description-images";

/// The editor of a description, which is the child, with its preview and "Add images". The Markdown of
/// an added image goes through `insert` to the cursor of the editor. `adding` is true until it is
/// there: the form around must not save before.
#[component]
pub fn DescriptionField(
    text: RwSignal<String>,
    insert: RwSignal<Vec<String>>,
    adding: RwSignal<bool>,
    children: Children,
) -> impl IntoView {
    let preview = RwSignal::new(false);
    // The images that were added here; the sizes of older ones are known to the server only.
    let added = RwSignal::new(Vec::<Added>::new());
    let there = Signal::derive(move || {
        let named = text.with(|t| {
            let ids = named_in(t);
            let bytes = added.with(|all| {
                let named = all.iter().filter(|a| ids.contains(&a.id.as_str()));
                named.map(|a| a.bytes).sum::<u64>()
            });
            (ids.len(), bytes)
        });
        // The editor has not put these into the text yet.
        (named.0 + insert.with(Vec::len), named.1)
    });
    let done = Callback::new(move |image: Added| {
        insert.update(|all| all.push(format!("{}\n", image.link())));
        added.update(|all| all.push(image));
    });
    let picker = Picker::telling(adding, Place::Description, there, done);
    let tab = move |shows: bool, label: &'static str| {
        ui! { <button type="button" aria-pressed=move || (preview.get() == shows).to_string() on:click=move |_| preview.set(shows)>{label}</button> }
    };
    let doc = move || {
        preview.get().then(|| {
            let shown = text.get();
            let empty = shown.trim().is_empty();
            let empty = empty.then(|| ui! { <p class="m-0 text-muted">"Nothing to preview."</p> });
            ui! { <div id="description-preview" class="desc-preview" tabindex="0" role="region" aria-label="Preview">{empty}<MarkdownDoc text=shown/></div> }
        })
    };
    let count = move || {
        let (n, most) = (there.get().0, Place::Description.most());
        format!("{n} of {most} images. {NOTICE}")
    };
    ui! {
        <div class="desc" on:paste:capture=move |ev| picker.pasted(&ev) on:drop:capture=move |ev| picker.dropped(&ev)
            on:dragover:capture=move |ev| picker.dragged(&ev)>
            <div class="desc-bar">
                <div class="tabs" role="group" aria-label="Description view">{tab(false, "Write")}{tab(true, "Preview")}</div>
                <div class="grow"></div>
                <button type="button" id="description-add" class="btn btn-sm" title="PNG, JPEG or WebP. You can also paste or drop them."
                    on:click=move |_| client::click(INPUT)>"Add images"</button>
                <input type="file" id=INPUT accept=ACCEPT multiple hidden on:change=move |_| picker.picked(INPUT)/>
            </div>
            <div hidden=move || preview.get()>{children()}</div>
            {doc}
            <PickerNotes picker id="description-refused"/>
            <DescriptionCount text/>
            <p id="description-notice" class="m-0 text-xs text-muted">{count}</p>
        </div>
    }
    .into_any()
}

/// How much of the description limit is used, once it matters.
#[component]
fn DescriptionCount(text: RwSignal<String>) -> impl IntoView {
    let over = move || text.with(|t| description_error(t).is_some());
    let count = move || text.with(|t| description_count(t));
    move || {
        count().map(|c| {
            ui! { <p class="m-0 text-xs" class:text-err-text=over class:text-muted=move || !over()>{c}</p> }
        })
    }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::{render, Mode};

    /// AC15: the whole text, because every word of it is a promise.
    #[test]
    fn notice_says_where_the_images_go() {
        let html = render(Mode::Hub, || {
            let text = RwSignal::new("![a](hub-image:7f) ![b](hub-image:8f)".to_owned());
            ui! { <DescriptionField text insert=RwSignal::new(vec![]) adding=RwSignal::new(false)>"Editor"</DescriptionField> }
        });
        assert!(html.contains("2 of 10 images. The AI sees them when it works on this task. They go to the AI provider unmasked. They are deleted with the task."), "{html}");
    }
}
