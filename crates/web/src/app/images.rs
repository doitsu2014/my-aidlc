//! Images that a person adds to a message or a description: picked, pasted or dropped, checked and
//! made smaller here, then uploaded. The server checks them again (`images.rs` in `core`).

// Files are read in the browser only; the server's build has the checks for their tests.
#![cfg_attr(not(feature = "hydrate"), allow(dead_code))]

use super::client::{revoke_blob, spawn, use_session, Session};
use super::format::capitalised;
use super::settings::text;
use super::ui;
use leptos::prelude::*;
use serde_json::Value;

/// As the server checks it.
const MAX_BYTES: u64 = 5 * 1024 * 1024;
const MAX_SIDE: u32 = 2_000;
/// All images of one description.
const DESCRIPTION_BYTES: u64 = 20 * 1024 * 1024;

/// What the file picker offers; the first bytes of a file decide.
pub const ACCEPT: &str = "image/png,image/jpeg,image/webp";
const LINK: &str = "hub-image:";

/// What images are added to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Message,
    Description,
}

impl Place {
    pub fn most(self) -> usize {
        match self {
            Place::Message => 5,
            Place::Description => 10,
        }
    }

    fn words(self) -> &'static str {
        match self {
            Place::Message => "a message",
            Place::Description => "a description",
        }
    }

    #[cfg(feature = "hydrate")]
    fn route(self) -> &'static str {
        match self {
            Place::Message => "/api/images/chat",
            Place::Description => "/api/images/task",
        }
    }
}

/// An image the hub has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub id: String,
    pub name: String,
    pub bytes: u64,
    /// The new sides, when it was larger.
    pub smaller: Option<(u32, u32)>,
    /// It was so tall that small text may be lost.
    pub blurred: bool,
}

impl Added {
    /// An image of a stored message.
    pub fn stored(image: &Value) -> Added {
        Added {
            id: text(&image["id"]),
            name: text(&image["name"]),
            bytes: image["bytes"].as_u64().unwrap_or_default(),
            smaller: None,
            blurred: false,
        }
    }

    /// What a person should know about the picture that was uploaded.
    fn note(&self) -> Option<String> {
        let (width, height) = self.smaller?;
        let blurred = match self.blurred {
            true => " Small text may be unreadable. Crop the image instead.",
            false => "",
        };
        let name = &self.name;
        Some(format!(
            "{name} was made smaller, to {width}x{height}.{blurred}"
        ))
    }

    /// The Markdown of this image in a description.
    pub fn link(&self) -> String {
        let special = |c: char| c.is_control() || "[]()\\`*_<>!".contains(c);
        let name: String = self
            .name
            .chars()
            .map(|c| if special(c) && c != '_' { '-' } else { c })
            .collect();
        format!("![{name}]({LINK}{})", self.id)
    }
}

/// The id in the target of a Markdown image that is stored in the hub.
pub fn hub_image_id(target: &str) -> Option<&str> {
    let id = target.strip_prefix(LINK)?;
    let valid = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    ((1..=64).contains(&id.len()) && id.chars().all(valid)).then_some(id)
}

/// The ids of the images a description names, each once.
pub fn named_in(description: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for (at, link) in description.match_indices("](hub-image:") {
        let id = description[at + link.len()..].split_once(')');
        if let Some((id, _)) = id.filter(|(id, _)| !found.contains(id)) {
            found.push(id);
        }
    }
    found
}

/// The type by the first bytes, as the server decides it.
fn image_type(head: &[u8]) -> Option<&'static str> {
    match head {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// The sides a picture gets when it is wider or higher than the limit.
fn fit(width: u32, height: u32) -> Option<(u32, u32)> {
    let longest = width.max(height);
    if longest <= MAX_SIDE {
        return None;
    }
    let scaled = |side: u32| {
        let side = f64::from(side) * f64::from(MAX_SIDE) / f64::from(longest);
        (side.round() as u32).max(1)
    };
    Some((scaled(width), scaled(height)))
}

/// Whether a tall picture lost more than half of its size.
fn is_blurred(width: u32, height: u32) -> bool {
    height > width && height > 2 * MAX_SIDE
}

fn wrong_type(name: &str) -> String {
    format!("{name}: only PNG, JPEG and WebP can be added.")
}

fn too_large(name: &str, bytes: u64) -> String {
    // Rounded up: a file just over the limit is not "5.0 MB".
    let tenths = (bytes * 10).div_ceil(1024 * 1024);
    let (whole, tenth) = (tenths / 10, tenths % 10);
    format!("{name}: {whole}.{tenth} MB. One image can be 5 MB at most.")
}

fn too_many(name: &str, place: Place) -> String {
    let (words, most) = (place.words(), place.most());
    format!("{name}: {words} can have {most} images at most.")
}

/// Adds files one after the other: the hub takes two uploads at once, from every page together.
#[derive(Clone, Copy)]
pub struct Picker {
    session: Session,
    place: Place,
    /// How many images there are, and their bytes as far as they are known.
    there: Signal<(usize, u64)>,
    done: Callback<Added>,
    refused: RwSignal<Vec<String>>,
    notes: RwSignal<Vec<String>>,
    pub adding: RwSignal<bool>,
    #[cfg(feature = "hydrate")]
    waiting: StoredValue<std::collections::VecDeque<web_sys::File>, LocalStorage>,
}

impl Picker {
    pub fn new(place: Place, there: Signal<(usize, u64)>, done: Callback<Added>) -> Picker {
        Picker::telling(RwSignal::new(false), place, there, done)
    }

    /// A picker that says in `adding`, a signal of the form around it, whether it still works.
    pub fn telling(
        adding: RwSignal<bool>,
        place: Place,
        there: Signal<(usize, u64)>,
        done: Callback<Added>,
    ) -> Picker {
        Picker {
            session: use_session(),
            place,
            there,
            done,
            refused: RwSignal::new(vec![]),
            notes: RwSignal::new(vec![]),
            adding,
            #[cfg(feature = "hydrate")]
            waiting: StoredValue::new_local(Default::default()),
        }
    }

    /// Forgets what was said about the last files.
    pub fn clear(self) {
        self.refused.set(vec![]);
        self.notes.set(vec![]);
    }

    /// The files of the file input `id`, which is empty afterwards: the same file can be picked again.
    pub fn picked(self, id: &str) {
        #[cfg(feature = "hydrate")]
        self.add(browser::picked(id));
        #[cfg(not(feature = "hydrate"))]
        let _ = id;
    }

    /// Takes pasted images. Text wins: some programs put a picture of copied text beside it.
    pub fn pasted(self, ev: &leptos::ev::ClipboardEvent) {
        #[cfg(feature = "hydrate")]
        if let Some(data) = ev.clipboard_data() {
            let has_text = data.get_data("text/plain").is_ok_and(|t| !t.is_empty());
            self.take(
                ev,
                if has_text {
                    vec![]
                } else {
                    browser::files(data.files())
                },
            );
        }
        #[cfg(not(feature = "hydrate"))]
        let _ = ev;
    }

    pub fn dropped(self, ev: &leptos::ev::DragEvent) {
        #[cfg(feature = "hydrate")]
        if let Some(data) = ev.data_transfer() {
            self.take(ev, browser::files(data.files()));
        }
        #[cfg(not(feature = "hydrate"))]
        let _ = ev;
    }

    /// Without this the browser opens a dropped file in place of the page.
    pub fn dragged(self, ev: &leptos::ev::DragEvent) {
        #[cfg(feature = "hydrate")]
        if ev.data_transfer().is_some_and(|d| browser::has_files(&d)) {
            ev.prevent_default();
        }
        #[cfg(not(feature = "hydrate"))]
        let _ = ev;
    }

    /// Adds `files` and keeps the event away from the editor; an event without files stays its own.
    #[cfg(feature = "hydrate")]
    fn take(self, ev: &web_sys::Event, files: Vec<web_sys::File>) {
        if !files.is_empty() {
            ev.prevent_default();
            ev.stop_propagation();
            self.add(files);
        }
    }

    #[cfg(feature = "hydrate")]
    fn add(self, files: Vec<web_sys::File>) {
        if files.is_empty() {
            return;
        }
        self.waiting.update_value(|w| w.extend(files));
        if self.adding.get_untracked() {
            return;
        }
        self.clear();
        self.adding.set(true);
        spawn(async move {
            while let Some(file) = self.waiting.try_update_value(|w| w.pop_front()).flatten() {
                match self.upload(&file).await {
                    Ok(added) => {
                        if let Some(note) = added.note() {
                            self.notes.try_update(|all| all.push(note));
                        }
                        self.done.try_run(added);
                    }
                    Err(why) => {
                        self.refused.try_update(|all| all.push(why));
                    }
                }
            }
            self.adding.try_set(false);
        });
    }

    #[cfg(feature = "hydrate")]
    async fn upload(self, file: &web_sys::File) -> Result<Added, String> {
        let name = file.name();
        let picture = browser::prepare(file).await?;
        // After the checks of the file itself: they say more.
        let (count, bytes) = self.there.try_get_untracked().unwrap_or_default();
        if count >= self.place.most() {
            return Err(too_many(&name, self.place));
        }
        let size = picture.blob.size() as u64;
        if self.place == Place::Description && bytes + size > DESCRIPTION_BYTES {
            return Err(format!(
                "{name}: the images of a description can have 20 MB at most."
            ));
        }
        let route = self.place.route();
        let stored = self.session.upload(route, &name, &picture.blob).await;
        let stored = stored.map_err(|e| format!("{name}: {e}"))?;
        Ok(Added {
            smaller: picture.smaller,
            blurred: picture.blurred,
            ..Added::stored(&stored)
        })
    }
}

/// Which files were not added and why, and what was made smaller.
#[component]
pub fn PickerNotes(picker: Picker, id: &'static str) -> impl IntoView {
    let refused = move || {
        let all = picker.refused.get();
        // With all of them at once, so that it is read out once.
        (!all.is_empty() && !picker.adding.get()).then(|| {
            let heading = match all.len() {
                1 => "1 file was not added.".to_owned(),
                n => format!("{n} files were not added."),
            };
            let lines = all.into_iter().map(|l| ui! { <div>{l}</div> }).collect_view();
            ui! {
                <div id=id class="callout err" role="alert">
                    <div class="min-w-0"><b>{heading}</b>{lines}<div>"Your text and the other images are still here."</div></div>
                </div>
            }
        })
    };
    let notes = move || {
        let all = picker.notes.get().into_iter();
        all.map(|n| ui! { <div>{n}</div> }).collect_view()
    };
    let adding = move || picker.adding.get().then_some("Adding the image…");
    ui! {
        {refused}
        <div class="img-notes" role="status">{adding}{notes}</div>
    }
}

/// An image of the hub through a Blob URL: an `<img>` cannot send the token.
#[component]
pub fn HubImage(#[prop(into)] id: String, #[prop(into)] name: String) -> impl IntoView {
    let session = use_session();
    let url = RwSignal::new(None::<Result<String, String>>);
    Effect::new(move |_| {
        let path = format!("/api/images/{id}");
        spawn(async move {
            let got = session.blob(&path).await.map_err(|e| e.to_string());
            // Nothing shows the picture any more, so free it.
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
    let body = move || {
        match url.get() {
        None => ui! { <span class="text-xs text-muted">"Loading…"</span> }.into_any(),
        Some(Ok(src)) => ui! { <img src=src alt=name.clone()/> }.into_any(),
        Some(Err(e)) => {
            ui! { <span class="text-xs text-err-text">{format!("{name} could not be loaded: {e}")}</span> }
                .into_any()
        }
    }
    };
    ui! { <span class="hub-img">{body}</span> }
}

/// Small pictures with their names; with `remove`, each has a button.
#[component]
pub fn Thumbs(
    images: Vec<Added>,
    #[prop(optional)] remove: Option<Callback<String>>,
) -> impl IntoView {
    let thumbs = images
        .into_iter()
        .map(|i| {
            let button = remove.map(|remove| {
                let id = i.id.clone();
                let label = format!("Remove {}", i.name);
                ui! { <button type="button" class="btn img-remove" aria-label=label on:click=move |_| remove.run(id.clone())>"✕"</button> }
            });
            let caption = match i.smaller {
                Some(_) => format!("{}, made smaller", i.name),
                None => i.name.clone(),
            };
            ui! {
                <li class="img-thumb">
                    <HubImage id=i.id name=i.name/>
                    <small title=caption.clone()>{caption.clone()}</small>
                    {button}
                </li>
            }
        })
        .collect_view();
    ui! { <ul class="img-strip" aria-label="Images">{thumbs}</ul> }
}

/// What the intent page says when the model of the stage does not, or may not, see the images of
/// the task: the heading, then the reason around the model's name.
fn unseen(intent: &Value) -> Option<[String; 4]> {
    let images = &intent["task_images"];
    let count = images["count"].as_u64().filter(|n| *n > 0)?;
    let which = match count {
        1 => "this task's image".to_owned(),
        n => format!("the {n} images of this task"),
    };
    let stage = capitalised(&text(&intent["stage"]));
    let model = text(&images["model"]);
    match images["support"].as_str()? {
        "no" => Some([
            format!("The AI does not see {which}."),
            format!("{stage} runs on "),
            model,
            ", which cannot see images. Describe what they show in the text, or use another profile.".to_owned(),
        ]),
        "unknown" => Some([
            format!("The AI may not see {which}."),
            "It is not known whether ".to_owned(),
            model,
            " can see images.".to_owned(),
        ]),
        _ => None,
    }
}

#[component]
pub fn UnseenImages(intent: Memo<Value>) -> impl IntoView {
    let words = Memo::new(move |_| intent.with(unseen));
    move || {
        words.get().map(|[heading, before, model, after]| {
            ui! { <div id="task-images-unseen" class="callout warn"><div class="min-w-0 [overflow-wrap:anywhere]"><b>{heading}</b>" "{before}<code>{model}</code>{after}</div></div> }
        })
    }
}

#[cfg(feature = "hydrate")]
mod browser {
    use super::{fit, image_type, is_blurred, too_large, wrong_type, MAX_BYTES};
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{Blob, DataTransfer, File, FileList};

    /// What is uploaded of a file.
    pub(super) struct Picture {
        pub blob: Blob,
        pub smaller: Option<(u32, u32)>,
        pub blurred: bool,
    }

    pub(super) fn files(list: Option<FileList>) -> Vec<File> {
        let list = list.into_iter();
        list.flat_map(|l| (0..l.length()).filter_map(move |i| l.get(i)))
            .collect()
    }

    pub(super) fn has_files(data: &DataTransfer) -> bool {
        data.types().includes(&JsValue::from_str("Files"), 0)
    }

    pub(super) fn picked(id: &str) -> Vec<File> {
        let input = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id(id))
            .and_then(|e| e.dyn_into::<web_sys::HtmlInputElement>().ok());
        let Some(input) = input else { return vec![] };
        let found = files(input.files());
        input.set_value("");
        found
    }

    /// Checks a file and makes a picture that is too wide or too high smaller.
    pub(super) async fn prepare(file: &File) -> Result<Picture, String> {
        let name = file.name();
        let unreadable = |_: JsValue| format!("{name}: cannot be read as an image.");
        let head = file.slice_with_i32_and_i32(0, 12).map_err(unreadable)?;
        let head = JsFuture::from(head.array_buffer()).await;
        let head = js_sys::Uint8Array::new(&head.map_err(unreadable)?).to_vec();
        let kind = image_type(&head).ok_or_else(|| wrong_type(&name))?;
        let small_enough = |blob: &Blob| match blob.size() as u64 {
            bytes if bytes > MAX_BYTES => Err(too_large(&name, bytes)),
            _ => Ok(()),
        };
        small_enough(file)?;
        let bitmap = decode(file).await.map_err(unreadable)?;
        let (width, height) = (bitmap.width(), bitmap.height());
        let smaller = fit(width, height);
        let blob = match smaller {
            Some(sides) => redraw(&bitmap, sides, kind).await.map_err(unreadable),
            None => Ok(file.clone().unchecked_into()),
        };
        bitmap.close();
        let blob = blob?;
        small_enough(&blob)?;
        Ok(Picture {
            blob,
            smaller,
            blurred: is_blurred(width, height),
        })
    }

    async fn decode(file: &File) -> Result<web_sys::ImageBitmap, JsValue> {
        let window = web_sys::window().ok_or(JsValue::NULL)?;
        JsFuture::from(window.create_image_bitmap_with_blob(file)?)
            .await?
            .dyn_into()
    }

    async fn redraw(
        bitmap: &web_sys::ImageBitmap,
        (width, height): (u32, u32),
        kind: &str,
    ) -> Result<Blob, JsValue> {
        let document = web_sys::window()
            .and_then(|w| w.document())
            .ok_or(JsValue::NULL)?;
        let canvas: web_sys::HtmlCanvasElement = document.create_element("canvas")?.dyn_into()?;
        canvas.set_width(width);
        canvas.set_height(height);
        let context: web_sys::CanvasRenderingContext2d =
            canvas.get_context("2d")?.ok_or(JsValue::NULL)?.dyn_into()?;
        // The default makes the text of a screenshot hard to read.
        js_sys::Reflect::set(&context, &"imageSmoothingQuality".into(), &"high".into())?;
        let (w, h) = (f64::from(width), f64::from(height));
        context.draw_image_with_image_bitmap_and_dw_and_dh(bitmap, 0.0, 0.0, w, h)?;
        let written = js_sys::Promise::new(&mut |resolve, reject| {
            if let Err(e) = canvas.to_blob_with_type(&resolve, kind) {
                let _ = reject.call1(&JsValue::NULL, &e);
            }
        });
        JsFuture::from(written).await?.dyn_into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fit_keeps_the_ratio_at_the_limit() {
        assert_eq!(fit(5000, 2000), Some((2000, 800)));
        assert_eq!(fit(1000, 8000), Some((250, 2000)));
        assert_eq!(fit(9000, 1), Some((2000, 1)));
        assert_eq!(fit(2000, 2000), None);
        assert!(is_blurred(1000, 8000) && !is_blurred(5000, 2000) && !is_blurred(900, 2500));
    }

    #[test]
    fn refusals_name_the_file_and_the_limit() {
        assert_eq!(
            wrong_type("logo.svg"),
            "logo.svg: only PNG, JPEG and WebP can be added."
        );
        assert_eq!(
            too_large("scan.png", 7_549_747),
            "scan.png: 7.2 MB. One image can be 5 MB at most."
        );
        assert!(too_large("a.png", MAX_BYTES + 1).contains("5.1 MB"));
        assert_eq!(
            too_many("shot-6.png", Place::Message),
            "shot-6.png: a message can have 5 images at most."
        );
        assert!(too_many("x", Place::Description).contains("a description can have 10 images"));
    }

    /// The page and the server say the same.
    #[cfg(feature = "ssr")]
    #[test]
    fn limits_equal_those_of_the_server() {
        use dtech_aidlc_core::images as server;
        assert_eq!(MAX_BYTES, server::MAX_BYTES as u64);
        assert_eq!(MAX_SIDE, server::MAX_SIDE);
        assert_eq!(Place::Message.most(), server::PER_MESSAGE);
        assert_eq!(Place::Description.most(), server::PER_TASK);
        assert_eq!(DESCRIPTION_BYTES, server::OWNER_BYTES);
        for head in [
            &b"\x89PNG\r\n\x1a\n0000"[..],
            b"\xff\xd8\xff\xe000000000",
            b"RIFF0000WEBP",
            b"GIF89a000000",
            b"<svg xmlns=0",
        ] {
            assert_eq!(image_type(head), server::image_type(head));
        }
    }

    #[test]
    fn link_is_read_back_by_the_page_and_the_server() {
        let added = Added {
            id: "7f3a".into(),
            name: "a [1](x)_y.png".into(),
            bytes: 1,
            smaller: None,
            blurred: false,
        };
        let link = added.link();
        assert_eq!(link, "![a -1--x-_y.png](hub-image:7f3a)");
        let twice = format!("{link} and {link}, ![x](y)");
        assert_eq!(named_in(&twice), ["7f3a"]);
        #[cfg(feature = "ssr")]
        assert_eq!(dtech_aidlc_core::images::named_in(&twice)[0].0, "7f3a");
    }

    #[test]
    fn note_says_what_a_tall_picture_loses() {
        let note = |blurred| {
            Added {
                id: "a".into(),
                name: "a.png".into(),
                bytes: 1,
                smaller: Some((2000, 800)),
                blurred,
            }
            .note()
            .unwrap()
        };
        assert_eq!(note(false), "a.png was made smaller, to 2000x800.");
        assert!(note(true).ends_with("Small text may be unreadable. Crop the image instead."));
    }

    /// AC12
    #[test]
    fn unseen_images_name_the_stage_and_the_model() {
        let words = |count: u64, support: &str| {
            let intent = json!({"stage": "build", "task_images": {"count": count, "model": "m-1", "support": support}});
            unseen(&intent).map(|w| w.concat())
        };
        assert_eq!(
            words(1, "no").unwrap(),
            "The AI does not see this task's image.Build runs on m-1, which cannot see images. Describe what they show in the text, or use another profile."
        );
        assert_eq!(
            words(2, "unknown").unwrap(),
            "The AI may not see the 2 images of this task.It is not known whether m-1 can see images."
        );
        assert_eq!(words(1, "yes"), None);
        assert_eq!(unseen(&json!({"stage": "build"})), None);
    }
}
