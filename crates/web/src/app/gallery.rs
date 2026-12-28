//! Every image a stage left: four small ones under its report, all of them in a dialog, and one
//! enlarged. Images from before the last return are in their own group, and files that are too
//! large to show are named.

use super::client::{focus, revoke_blob, spawn, use_session};
use super::format::{megabytes, next_tab};
use super::palette::next_tick;
use super::settings::{rows_of, text};
use super::stage_cards::counted;
use super::{ui, Modal};
use leptos::prelude::*;
use serde_json::Value;

/// How many images are under a report.
const STRIP: usize = 4;
/// How many images the dialog loads at a time.
const PAGE: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Image {
    key: String,
    path: String,
    /// When it was written: a new picture under the same name is another image.
    at: String,
}

/// The images of a stage as the hub lists them.
#[derive(Clone, Debug, Default, PartialEq)]
struct Images {
    current: Vec<Image>,
    older: Vec<Image>,
    /// Path and size.
    too_large: Vec<(String, u64)>,
    limit: u64,
    others: u64,
    stopped: bool,
}

impl Images {
    fn read(v: &Value) -> Self {
        let group = |name: &str| {
            let image = |i: &Value| Image {
                key: text(&i["key"]),
                path: text(&i["path"]),
                at: text(&i["at"]),
            };
            rows_of(&v[name]).iter().map(image).collect()
        };
        let large = |i: &Value| (text(&i["path"]), i["size"].as_u64().unwrap_or(0));
        Images {
            current: group("current"),
            older: group("older"),
            too_large: rows_of(&v["too_large"]).iter().map(large).collect(),
            limit: v["limit"].as_u64().unwrap_or(0),
            others: v["others"].as_u64().unwrap_or(0),
            stopped: v["stopped"] == true,
        }
    }

    /// Every image that can be enlarged, in the order of the dialog.
    fn shown(&self) -> impl DoubleEndedIterator<Item = &Image> {
        self.current.iter().chain(&self.older)
    }

    /// The key `by` steps after `key`; the ends meet. `None` when the image is gone.
    fn step(&self, key: &str, by: isize) -> Option<String> {
        let all: Vec<&Image> = self.shown().collect();
        let at = all.iter().position(|i| i.key == key)?;
        let next = (at as isize + by).rem_euclid(all.len() as isize);
        Some(all[next as usize].key.clone())
    }

    /// "2 of 63", and that an image is an old one.
    fn place(&self, key: &str) -> String {
        let total = self.current.len() + self.older.len();
        match self.shown().position(|i| i.key == key) {
            Some(at) if at >= self.current.len() => {
                format!("{} of {total}, from before the last return", at + 1)
            }
            Some(at) => format!("{} of {total}", at + 1),
            None => "This image is no longer there.".to_owned(),
        }
    }
}

/// What the card's data counts: every image, also old and too large ones.
pub fn total(counts: &Value) -> u64 {
    ["current", "older", "too_large"]
        .iter()
        .filter_map(|k| counts[*k].as_u64())
        .sum()
}

/// One image through a Blob URL: an `<img>` cannot send the token.
#[component]
fn Picture(path: String, alt: String) -> impl IntoView {
    let session = use_session();
    let url = RwSignal::new(None::<Result<String, String>>);
    Effect::new(move |_| {
        let path = path.clone();
        spawn(async move {
            let got = session.blob(&path).await.map_err(|e| e.to_string());
            // It was closed meanwhile: nothing shows the picture, so free it.
            if let Some(Some(Ok(unused))) = url.try_set(Some(got)) {
                revoke_blob(&unused);
            }
        });
    });
    on_cleanup(move || {
        if let Some(Some(Ok(u))) = url.try_get_untracked() {
            revoke_blob(&u);
        }
    });
    move || match url.get() {
        None => ui! { <span class="text-xs text-muted">"Loading…"</span> }.into_any(),
        Some(Ok(src)) => ui! { <img src=src alt=alt.clone()/> }.into_any(),
        Some(Err(e)) => {
            ui! { <span class="text-xs err">{format!("Could not load: {e}")}</span> }.into_any()
        }
    }
}

/// A group of the dialog: a grid that is one stop of the Tab key, with the arrow keys inside.
#[component]
fn Group(
    name: &'static str,
    base: StoredValue<String>,
    #[prop(into)] images: Signal<Vec<Image>>,
    enlarge: Callback<String>,
) -> impl IntoView {
    let limit = RwSignal::new(PAGE);
    let at = RwSignal::new(0usize);
    let loaded = Memo::new(move |_| images.with(|all| all.len().min(limit.get())));
    // The list can get shorter: one cell stays the stop of the Tab key.
    let current = move || at.get().min(loaded.get().saturating_sub(1));
    let cell = move |i: usize| format!("gallery-{name}-{i}");
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        let now = untrack(current);
        let next = next_tab(now, &ev.key(), loaded.get_untracked());
        if next != now {
            ev.prevent_default();
            at.set(next);
            focus(&cell(next));
        }
    };
    let more = move |_| {
        let first_new = loaded.get_untracked();
        limit.update(|n| *n += PAGE);
        at.set(first_new);
        next_tick(move || focus(&cell(first_new)));
    };
    let cells = move || {
        let all = images.get();
        all.into_iter()
            .take(limit.get())
            .enumerate()
            .collect::<Vec<_>>()
    };
    let rest = move || images.with(Vec::len) - loaded.get();
    ui! {
        <div class="gallery" role="group" aria-label=move || format!("{} images", name) on:keydown=on_key>
            <For each=cells key=|cell| cell.clone() let:item>
                {
                    let (i, image) = item;
                    let path = base.with_value(|b| format!("{b}/{}", image.key));
                    let (key, label) = (image.key, image.path.clone());
                    ui! {
                        <button type="button" id=cell(i) aria-label=format!("Enlarge {label}") title=label.clone()
                            tabindex=move || if current() == i { "0" } else { "-1" }
                            on:click=move |_| { at.set(i); enlarge.run(key.clone()); }>
                            <span class="pic"><Picture path alt=String::new()/></span>
                            <span class="name">{image.path}</span>
                        </button>
                    }
                }
            </For>
        </div>
        <Show when=move || { rest() > 0 }>
            <div><button type="button" class="btn btn-sm" on:click=more>{move || format!("Show {} more", rest().min(PAGE))}</button></div>
        </Show>
    }
}

/// The images of `stage`: `counts` is `proof.images` of its card, and the list is read again when
/// they change.
#[component]
pub fn Gallery(id: String, stage: String, #[prop(into)] counts: Signal<Value>) -> impl IntoView {
    let session = use_session();
    let base = StoredValue::new(format!("/api/intents/{id}/proof/{stage}"));
    let folder = StoredValue::new(format!("proof/{stage}/"));
    let images = RwSignal::new(Images::default());
    let error = RwSignal::new(None::<String>);
    let open = RwSignal::new(false);
    let large = RwSignal::new(None::<String>);
    let count = Memo::new(move |_| counts.with(total));
    let asked = StoredValue::new(0u32);
    let counted_images = Memo::new(move |_| counts.get());
    Effect::new(move |_| {
        counted_images.track();
        open.track();
        if count.get() == 0 {
            return;
        }
        let number = asked.try_update_value(|n| {
            *n += 1;
            *n
        });
        // Read here: another stage may be open before the task starts, and then `base` is gone.
        let Some(path) = base.try_get_value() else {
            return;
        };
        spawn(async move {
            let got = session.get(&path).await;
            if number.is_none() || asked.try_get_value() != number {
                return;
            }
            match got {
                Ok(v) => {
                    images.set(Images::read(&v));
                    error.set(None);
                }
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    });
    let picture = move |image: Image| {
        let path = base.with_value(|b| format!("{b}/{}", image.key));
        ui! { <figure><span class="pic"><Picture path alt=image.path.clone()/></span><figcaption title=image.path.clone()>{image.path.clone()}</figcaption></figure> }
    };
    let strip =
        Memo::new(move |_| images.with(|all| all.shown().take(STRIP).cloned().collect::<Vec<_>>()));
    let failed = move || {
        error.get().map(|e| ui! { <p class="m-0 text-sm err" role="alert">{format!("Could not load the images: {e}")}</p> })
    };
    let view_all = move || match count.get() {
        1 => "View 1 image".to_owned(),
        n => format!("View all {n} images"),
    };
    let title = format!("{} images", capitalized(&stage));
    let enlarge = Callback::new(move |key: String| large.set(Some(key)));
    let close = Callback::new(move |()| open.set(false));
    ui! {
        <Show when=move || { count.get() > 0 }>
            <section class="flex flex-col gap-3" aria-label="Images">
                <div class="flex flex-wrap items-center gap-2">
                    <h3 class="card-title m-0 flex-1">"Images"</h3>
                    <button type="button" id="gallery-open" class="btn btn-sm" on:click=move |_| open.set(true)>{view_all}</button>
                </div>
                {failed}
                <div class="thumbs"><For each=move || strip.get() key=|i| i.clone() let:image>{picture(image)}</For></div>
            </section>
        </Show>
        <Modal title open wide=true cancel=close>
            <div class="modal-bd">
                {failed}
                <Groups images folder base enlarge/>
            </div>
            <div class="modal-ft"><button type="button" class="btn" on:click=move |_| close.run(())>"Close"</button></div>
        </Modal>
        <Enlarged images base large/>
    }
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|c| c.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default()
}

/// What the dialog lists: this run, before the last return, too large, and what it leaves out.
#[component]
fn Groups(
    images: RwSignal<Images>,
    folder: StoredValue<String>,
    base: StoredValue<String>,
    enlarge: Callback<String>,
) -> impl IntoView {
    let current = Signal::derive(move || images.with(|i| i.current.clone()));
    let older = Signal::derive(move || images.with(|i| i.older.clone()));
    let has_older = Memo::new(move |_| older.with(|o| !o.is_empty()));
    let too_large = move || {
        images.with(|all| {
            let limit = megabytes(all.limit);
            let line = |(path, size): &(String, u64)| {
                let file = folder.with_value(|f| format!("{f}{path}"));
                ui! {
                    <p class="m-0 text-sm break-words">
                        {format!("{path}, {}. The page shows images up to {limit}. The file is in ", megabytes(*size))}<code>{file}</code>"."
                    </p>
                }
            };
            (!all.too_large.is_empty()).then(|| {
                ui! {
                    <h3 class="eyebrow m-0">{format!("Too large to show: {}", all.too_large.len())}</h3>
                    {all.too_large.iter().map(line).collect_view()}
                }
            })
        })
    };
    let left_out = move || {
        images.with(|all| {
            let others = (all.others > 0).then(|| format!("{} not shown: not an image.", counted(all.others, "file")));
            let stopped = all.stopped.then(|| "The list stops at 4 folder levels and 5,000 files, so the folder may hold more images.".to_owned());
            [stopped, others]
                .into_iter()
                .flatten()
                .map(|line| ui! { <p class="m-0 text-xs text-muted">{line}</p> })
                .collect_view()
        })
    };
    ui! {
        <h3 class="eyebrow m-0">{move || format!("This run: {}", current.with(Vec::len))}</h3>
        <Group name="current" base images=current enlarge/>
        <Show when=move || has_older.get()>
            <h3 class="eyebrow m-0">{move || format!("From before the last return: {}", older.with(Vec::len))}</h3>
            <p class="m-0 text-sm text-muted">"These do not show the current version."</p>
            <Group name="older" base images=older enlarge/>
        </Show>
        {too_large}
        {left_out}
    }
}

/// One image over the dialog, with Previous, Next and the arrow keys.
#[component]
fn Enlarged(
    images: RwSignal<Images>,
    base: StoredValue<String>,
    large: RwSignal<Option<String>>,
) -> impl IntoView {
    let step = move |by: isize| {
        let next = large.with_untracked(|key| {
            let key = key.as_ref()?;
            images.with_untracked(|all| all.step(key, by))
        });
        if next.is_some() {
            large.set(next);
        }
    };
    let on_key = move |ev: leptos::ev::KeyboardEvent| match ev.key().as_str() {
        "ArrowLeft" => step(-1),
        "ArrowRight" => step(1),
        _ => {}
    };
    let image = Memo::new(move |_| {
        let key = large.get()?;
        images.with(|all| all.shown().find(|i| i.key == key).cloned())
    });
    let title = Signal::derive(move || image.get().map_or("Image".to_owned(), |i| i.path));
    let place = move || {
        let key = large.get().unwrap_or_default();
        images.with(|all| all.place(&key))
    };
    let picture = move || {
        image.get().map(|i| {
            let path = base.with_value(|b| format!("{b}/{}", i.key));
            ui! { <Picture path alt=i.path/> }
        })
    };
    let close = Callback::new(move |()| large.set(None));
    ui! {
        <Modal title open=Signal::derive(move || large.with(Option::is_some)) wide=true cancel=close>
            <div class="modal-form" on:keydown=on_key>
                <div class="modal-bd enlarged">{picture}</div>
                <div class="modal-ft">
                    <button type="button" class="btn" on:click=move |_| step(-1)>"Previous"</button>
                    <span class="flex-1 text-sm text-muted text-center" role="status">{place}</span>
                    <button type="button" class="btn" on:click=move |_| step(1)>"Next"</button>
                    <button type="button" class="btn" on:click=move |_| close.run(())>"Close"</button>
                </div>
            </div>
        </Modal>
    }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::{render, Mode};
    use serde_json::json;

    fn images() -> Images {
        let image = |k: &str| json!({"key": k, "path": format!("{k}.png"), "size": 9, "at": "2026-12-21T14:02:00.000Z"});
        Images::read(
            &json!({"current": [image("a"), image("b")], "older": [image("c")],
            "too_large": [{"key": "d", "path": "phone/full.png", "size": 26 * 1024 * 1024}],
            "limit": 20 * 1024 * 1024, "others": 1, "stopped": true}),
        )
    }

    #[test]
    fn step_goes_through_both_groups_and_wraps() {
        let all = images();
        assert_eq!(all.step("b", 1).as_deref(), Some("c"));
        assert_eq!(all.step("c", 1).as_deref(), Some("a"));
        assert_eq!(all.step("a", -1).as_deref(), Some("c"));
        assert_eq!(all.step("gone", 1), None);
        assert_eq!(all.place("a"), "1 of 3");
        assert_eq!(all.place("c"), "3 of 3, from before the last return");
    }

    #[test]
    fn groups_name_what_is_old_too_large_and_left_out() {
        let html = render(Mode::Hub, || {
            let images = RwSignal::new(images());
            let folder = StoredValue::new("proof/build/".to_owned());
            let base = StoredValue::new("/api/x".to_owned());
            ui! { <Groups images folder base enlarge=Callback::new(|_| ())/> }
        });
        for part in [
            "This run: 2",
            "From before the last return: 1",
            "These do not show the current version.",
            "phone/full.png, 26 MB. The page shows images up to 20 MB.",
            "proof/build/phone/full.png",
            "The list stops at 4 folder levels and 5,000 files",
            "1 file not shown: not an image.",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
        assert_eq!(html.matches("aria-label=\"Enlarge ").count(), 3, "{html}");
        assert_eq!(html.matches("tabindex=\"0\"").count(), 2, "{html}");
    }

    #[test]
    fn gallery_offers_all_images_or_nothing() {
        let html = |counts: Value| {
            render(Mode::Hub, move || {
                let counts = Signal::stored(counts);
                ui! { <Gallery id="i".to_owned() stage="build".to_owned() counts/> }
            })
        };
        let some = html(json!({"current": 60, "older": 3, "too_large": 1}));
        assert!(some.contains("View all 64 images"), "{some}");
        assert!(!html(json!({"current": 0})).contains("<button"));
    }
}
