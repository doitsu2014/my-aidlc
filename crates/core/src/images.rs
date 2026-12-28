//! Images of Assistant messages and task descriptions. The files are in
//! `<home>/images/<hub fingerprint>/` (`drafts/`, `chats/<chat>/`, `tasks/<task>/`), outside the hub
//! folder, so git never sees them; the rows are in the machine database.
//!
//! Files and rows stay together by two rules: a file moves before its row is committed, and moves
//! back when that fails; and [`sweep`] removes at start what has no partner.

use crate::ask::{refuse, Refused};
use crate::{db, home, session_usage, util};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const MAX_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_SIDE: u32 = 2_000;
pub const PER_MESSAGE: usize = 5;
pub const PER_CHAT: usize = 20;
pub const PER_TASK: usize = 10;
/// The most bytes of all images of one chat or one task.
pub const OWNER_BYTES: u64 = 20 * 1024 * 1024;
pub const DRAFTS: i64 = 100;
const DRAFT_MS: i64 = 24 * 60 * 60_000;
const NAME_CHARS: usize = 100;
/// How a description names an image: `![name](hub-image:<id>)`.
const LINK: &str = "](hub-image:";

/// The image type of `bytes` by its first bytes. SVG is not one: it can carry script.
pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(PNG) {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// What the header of an image says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Info {
    pub media_type: &'static str,
    pub width: u32,
    pub height: u32,
}

/// Reads type and size of a complete image. The error is the reason, without the file's name.
pub fn inspect(bytes: &[u8]) -> Result<Info, String> {
    if bytes.len() > MAX_BYTES {
        return Err("is larger than 5 MiB, the limit for one image".into());
    }
    let media_type = image_type(bytes)
        .ok_or("is not a PNG, JPEG or WebP image; only these types can be added")?;
    let size = match media_type {
        "image/png" => png_size(bytes),
        "image/jpeg" => jpeg_size(bytes),
        _ => webp_size(bytes),
    };
    let (width, height) = size
        .filter(|(w, h)| *w > 0 && *h > 0)
        .ok_or("is not a complete image")?;
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!(
            "is {width}x{height} pixels; the limit is 2,000 pixels for each side"
        ));
    }
    Ok(Info {
        media_type,
        width,
        height,
    })
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn le(bytes: &[u8]) -> u32 {
    bytes.iter().rev().fold(0, |n, b| (n << 8) | u32::from(*b))
}

/// Walks the chunks to `IEND`, so a file that was cut off is found.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let size = (be32(bytes, 16)?, be32(bytes, 20)?);
    let (mut at, mut data) = (PNG.len(), false);
    loop {
        let length = usize::try_from(be32(bytes, at)?).ok()?;
        let end = at.checked_add(length)?.checked_add(12)?;
        let kind = bytes.get(at..end)?.get(4..8)?;
        data |= kind == b"IDAT";
        if kind == b"IEND" {
            return data.then_some(size);
        }
        at = end;
    }
}

/// Walks the segments to the end marker; the size is in the first frame header.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let (mut at, mut size, mut scanned) = (2, None, false);
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        match marker {
            0xff => {
                at += 1;
                continue;
            }
            0xd9 => return size.filter(|_| scanned),
            0x01 | 0xd0..=0xd7 => {
                at += 2;
                continue;
            }
            _ => {}
        }
        let b = bytes.get(at + 2..at + 4)?;
        let length = usize::from(b[0]) << 8 | usize::from(b[1]);
        let segment = bytes.get(at + 4..at + 2 + length)?;
        let frame = matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc);
        if frame && size.is_none() {
            let n =
                |i: usize| Some(u32::from(*segment.get(i)?) << 8 | u32::from(*segment.get(i + 1)?));
            size = Some((n(3)?, n(1)?));
        }
        at += 2 + length;
        if marker == 0xda {
            scanned = true;
            // The picture data: a real marker is 0xff and neither 0x00 nor a restart.
            while !(*bytes.get(at)? == 0xff && !matches!(*bytes.get(at + 1)?, 0 | 0xd0..=0xd7)) {
                at += 1;
            }
        }
    }
}

/// Reads the first chunk, and checks that every chunk is there.
fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let total = usize::try_from(le(bytes.get(4..8)?)).ok()?.checked_add(8)?;
    let bytes = bytes.get(..total)?;
    let (mut at, mut size, mut picture) = (12, None, false);
    while at < bytes.len() {
        let kind = bytes.get(at..at + 4)?;
        let length = usize::try_from(le(bytes.get(at + 4..at + 8)?)).ok()?;
        let data = bytes.get(at + 8..(at + 8).checked_add(length)?)?;
        picture |= matches!(kind, b"VP8 " | b"VP8L" | b"ANMF");
        let found = match kind {
            b"VP8 " if data.get(3..6)? == b"\x9d\x01\x2a" => {
                Some((le(data.get(6..8)?) & 0x3fff, le(data.get(8..10)?) & 0x3fff))
            }
            b"VP8L" if data.first() == Some(&0x2f) => {
                let n = le(data.get(1..5)?);
                Some(((n & 0x3fff) + 1, ((n >> 14) & 0x3fff) + 1))
            }
            b"VP8X" => Some((le(data.get(4..7)?) + 1, le(data.get(7..10)?) + 1)),
            _ => None,
        };
        size = size.or(found);
        at += 8 + length + length % 2;
    }
    size.filter(|_| picture)
}

/// A stored image.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub id: String,
    pub name: String,
    pub media_type: String,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    kind: String,
    owner: String,
}

impl Image {
    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "name": self.name, "type": self.media_type,
            "width": self.width, "height": self.height, "bytes": self.bytes})
    }

    /// Its file. `claude` tells an image by the extension, so the file has one.
    pub fn path(&self, hub: &Path) -> Result<PathBuf, String> {
        let extension = match self.media_type.as_str() {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            _ => "webp",
        };
        let folder = match self.kind.as_str() {
            "chat" => owner_folder(hub, Owner::Chat(&self.owner))?,
            "task" => owner_folder(hub, Owner::Task(&self.owner))?,
            _ => folder(hub)?.join("drafts"),
        };
        Ok(folder.join(format!("{}.{extension}", self.id)))
    }
}

/// Whose images they are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Owner<'a> {
    Chat(&'a str),
    Task(&'a str),
}

impl<'a> Owner<'a> {
    fn parts(self) -> (&'static str, &'static str, &'a str) {
        match self {
            Owner::Chat(id) => ("chat", "chats", id),
            Owner::Task(id) => ("task", "tasks", id),
        }
    }
}

fn unavailable(e: impl std::fmt::Display) -> Refused {
    refuse(500, "images_unavailable", format!("images: {e}"))
}

/// The folder of the hub's images.
fn folder(hub: &Path) -> Result<PathBuf, String> {
    let name = util::fingerprint(db::key(hub).as_bytes()).replace(':', "-");
    Ok(home::dir()?.join("images").join(name))
}

/// The folder of a chat's or task's images.
pub fn owner_folder(hub: &Path, owner: Owner) -> Result<PathBuf, String> {
    let (_, folder_name, id) = owner.parts();
    // It becomes a folder name.
    if !util::valid_id(id) {
        return Err(format!("{id} is not a valid id"));
    }
    Ok(folder(hub)?.join(folder_name).join(id))
}

fn make_folder(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

fn clean_name(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_CHARS)
        .collect();
    let kept = kept.trim();
    if kept.is_empty() {
        "image".to_owned()
    } else {
        kept.to_owned()
    }
}

/// Checks and stores an uploaded image that no message or task names yet, and deletes the expired
/// ones, which would count toward the limit. Nothing is kept or deleted when it is refused.
pub fn store_draft(hub: &Path, name: &str, bytes: &[u8], now_ms: i64) -> Result<Image, Refused> {
    let name = clean_name(name);
    let info = inspect(bytes).map_err(|why| {
        let (status, code) = if bytes.len() > MAX_BYTES {
            (413, "image_too_large")
        } else {
            (400, "invalid_image")
        };
        refuse(status, code, format!("{name} {why}."))
    })?;
    let mut random = [0u8; 16];
    util::os_random(&mut random).map_err(unavailable)?;
    let image = Image {
        id: util::hex(&random),
        name,
        media_type: info.media_type.to_owned(),
        bytes: bytes.len() as u64,
        width: info.width,
        height: info.height,
        kind: "draft".into(),
        owner: String::new(),
    };
    let mut c = db::open_default().map_err(unavailable)?;
    // The write lock also keeps `sweep` away from a file whose row is not there yet.
    let tx = db::immediate(&mut c).map_err(unavailable)?;
    let key = db::key(hub);
    let expired = delete_expired_drafts(&tx, hub, now_ms)?;
    let drafts: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM images WHERE hub = ?1 AND kind = 'draft'",
            [&key],
            |r| r.get(0),
        )
        .map_err(unavailable)?;
    if drafts >= DRAFTS {
        return Err(refuse(
            409,
            "too_many_drafts",
            format!(
                "{} was not added: {DRAFTS} images are waiting to be sent or saved, the limit. They are deleted after 24 hours.",
                image.name
            ),
        ));
    }
    let path = image.path(hub).map_err(unavailable)?;
    let write = || {
        make_folder(path.parent().expect("in a folder"))?;
        write_new(&path, bytes)
    };
    let stored = write().map_err(unavailable).and_then(|()| {
        tx.execute(
            "INSERT INTO images(id, hub, kind, owner, name, type, bytes, width, height, at_ms)
             VALUES(?1, ?2, 'draft', '', ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                image.id,
                key,
                image.name,
                image.media_type,
                image.bytes as i64,
                image.width,
                image.height,
                now_ms
            ],
        )
        .map_err(unavailable)?;
        tx.commit().map_err(unavailable)
    });
    if let Err(e) = stored {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    expired.keep();
    Ok(image)
}

/// Deletes the rows of the drafts that are too old, in `tx`; their files go with [`Moves::keep`].
fn delete_expired_drafts(tx: &Connection, hub: &Path, now_ms: i64) -> Result<Moves, Refused> {
    let mut moves = Moves::default();
    let expired = select(
        tx,
        &format!("SELECT {COLUMNS} FROM images WHERE hub = ?1 AND kind = 'draft' AND at_ms <= ?2"),
        &[&db::key(hub), &(now_ms - DRAFT_MS)],
    )?;
    for image in expired {
        delete_row(tx, hub, &image.id)?;
        moves.dropped.push(image.path(hub).map_err(unavailable)?);
    }
    Ok(moves)
}

const COLUMNS: &str =
    "images.id, images.name, images.type, images.bytes, images.width, images.height, images.kind, images.owner";

fn from_row(r: &rusqlite::Row) -> rusqlite::Result<Image> {
    Ok(Image {
        id: r.get(0)?,
        name: r.get(1)?,
        media_type: r.get(2)?,
        bytes: r.get::<_, i64>(3)?.max(0) as u64,
        width: r.get(4)?,
        height: r.get(5)?,
        kind: r.get(6)?,
        owner: r.get(7)?,
    })
}

fn find(c: &Connection, hub: &Path, id: &str) -> Result<Option<Image>, Refused> {
    c.query_row(
        &format!("SELECT {COLUMNS} FROM images WHERE hub = ?1 AND id = ?2"),
        params![db::key(hub), id],
        from_row,
    )
    .optional()
    .map_err(unavailable)
}

fn select(
    c: &Connection,
    sql: &str,
    values: &[&dyn rusqlite::ToSql],
) -> Result<Vec<Image>, Refused> {
    let mut st = c.prepare(sql).map_err(unavailable)?;
    let rows = st.query_map(values, from_row).map_err(unavailable)?;
    rows.collect::<Result<_, _>>().map_err(unavailable)
}

/// The image's type and bytes.
pub fn read(hub: &Path, id: &str) -> Result<(String, Vec<u8>), Refused> {
    let missing = || refuse(404, "no_image", "This image does not exist any more.");
    let c = db::open_default().map_err(unavailable)?;
    let image = find(&c, hub, id)?.ok_or_else(missing)?;
    let bytes = std::fs::read(image.path(hub).map_err(unavailable)?).map_err(|_| missing())?;
    Ok((image.media_type, bytes))
}

/// Files that moved for rows that are not committed yet. Dropped before [`Moves::keep`], it moves
/// them back.
#[must_use = "the files move back unless it is kept after the commit"]
#[derive(Default)]
pub struct Moves {
    moved: Vec<(PathBuf, PathBuf)>,
    /// Files whose rows are deleted in the same transaction.
    dropped: Vec<PathBuf>,
}

impl Moves {
    /// Call it once the transaction is committed.
    pub fn keep(mut self) {
        self.moved.clear();
        for file in std::mem::take(&mut self.dropped) {
            // A file that stays has no row any more: `sweep` removes it.
            if let Err(e) = std::fs::remove_file(&file) {
                eprintln!("images: cannot delete {}: {e}", file.display());
            }
        }
    }
}

impl Drop for Moves {
    fn drop(&mut self) {
        for (from, to) in self.moved.drain(..).rev() {
            if let Err(e) = std::fs::rename(&to, &from) {
                eprintln!("images: cannot move {} back: {e}", to.display());
            }
        }
    }
}

/// Gives a draft to `owner`: the file now, the row with `tx`.
fn take(
    tx: &Connection,
    hub: &Path,
    image: &Image,
    owner: Owner,
    moves: &mut Moves,
) -> Result<(), Refused> {
    let (kind, _, id) = owner.parts();
    let mut owned = image.clone();
    (owned.kind, owned.owner) = (kind.to_owned(), id.to_owned());
    let from = image.path(hub).map_err(unavailable)?;
    let to = owned.path(hub).map_err(unavailable)?;
    make_folder(to.parent().expect("in a folder")).map_err(unavailable)?;
    std::fs::rename(&from, &to).map_err(unavailable)?;
    moves.moved.push((from, to));
    tx.execute(
        "UPDATE images SET kind = ?3, owner = ?4 WHERE hub = ?1 AND id = ?2",
        params![db::key(hub), image.id, kind, id],
    )
    .map(drop)
    .map_err(unavailable)
}

/// The images `ids`, each a draft or already an image of `owner`; another one is refused as `names`
/// calls it.
fn usable(
    c: &Connection,
    hub: &Path,
    owner: Owner,
    ids: &[(String, String)],
) -> Result<Vec<Image>, Refused> {
    let (kind, _, owner_id) = owner.parts();
    ids.iter()
        .map(|(id, name)| {
            find(c, hub, id)?
                .filter(|i| i.kind == "draft" || (i.kind == kind && i.owner == owner_id))
                .ok_or_else(|| {
                    refuse(
                        400,
                        "unknown_image",
                        format!(
                            "The image {name} is not there any more. Remove it and add it again."
                        ),
                    )
                })
        })
        .collect()
}

/// The images of every message of the chat, one entry per use: `claude` sends each again.
fn sent(c: &Connection, hub: &Path, chat: &str) -> Result<Vec<Image>, Refused> {
    select(
        c,
        &format!(
            "SELECT {COLUMNS} FROM assistant_messages m
             JOIN message_images u ON u.message = m.id JOIN images ON images.id = u.image
             WHERE m.hub = ?1 AND m.chat = ?2 ORDER BY m.id, u.position"
        ),
        &[&db::key(hub), &chat],
    )
}

/// Whether the chat already holds images.
pub fn chat_has_images(hub: &Path, chat: &str) -> Result<bool, Refused> {
    let c = db::open_default().map_err(unavailable)?;
    Ok(!sent(&c, hub, chat)?.is_empty())
}

/// Checks the limits of one more message with `ids` in `chat` (`None`: a new one).
pub fn check_message(hub: &Path, chat: Option<&str>, ids: &[String]) -> Result<(), Refused> {
    let c = db::open_default().map_err(unavailable)?;
    checked_message(&c, hub, chat, ids).map(drop)
}

fn checked_message(
    c: &Connection,
    hub: &Path,
    chat: Option<&str>,
    ids: &[String],
) -> Result<Vec<Image>, Refused> {
    if ids.len() > PER_MESSAGE {
        let extra = find(c, hub, &ids[PER_MESSAGE])?.map_or("One image".into(), |i| i.name);
        return Err(refuse(
            400,
            "too_many_images",
            format!("{extra} is too many: a message has at most {PER_MESSAGE} images."),
        ));
    }
    let named: Vec<_> = ids.iter().map(|i| (i.clone(), i.clone())).collect();
    let new = usable(c, hub, Owner::Chat(chat.unwrap_or_default()), &named)?;
    let old = chat.map_or(Ok(Vec::new()), |chat| sent(c, hub, chat))?;
    let full = |limit: &str| {
        refuse(
            409,
            "chat_full",
            format!("A chat holds at most {limit}. Start a new chat to send more images."),
        )
    };
    if !new.is_empty() && old.len() + new.len() > PER_CHAT {
        return Err(full(&format!("{PER_CHAT} images")));
    }
    let bytes: u64 = old.iter().chain(&new).map(|i| i.bytes).sum();
    if !new.is_empty() && bytes > OWNER_BYTES {
        return Err(full("20 MiB of images"));
    }
    Ok(new)
}

/// Binds `ids` to the message in the open transaction `tx`, after the limits are checked again.
pub fn bind_message(
    tx: &Connection,
    hub: &Path,
    chat: &str,
    message: i64,
    ids: &[String],
) -> Result<Moves, Refused> {
    let mut moves = Moves::default();
    let images = checked_message(tx, hub, Some(chat), ids)?;
    let mut taken = HashSet::new();
    for (position, image) in images.iter().enumerate() {
        if image.kind == "draft" && taken.insert(&image.id) {
            take(tx, hub, image, Owner::Chat(chat), &mut moves)?;
        }
        tx.execute(
            "INSERT INTO message_images(message, image, position) VALUES(?1, ?2, ?3)",
            params![message, image.id, position as i64],
        )
        .map_err(unavailable)?;
    }
    Ok(moves)
}

/// The images of one message, in their order.
pub fn of_message(c: &Connection, hub: &Path, message: i64) -> Result<Vec<Image>, Refused> {
    select(
        c,
        &format!(
            "SELECT {COLUMNS} FROM message_images u JOIN images ON images.id = u.image
             WHERE images.hub = ?1 AND u.message = ?2 ORDER BY u.position"
        ),
        &[&db::key(hub), &message],
    )
}

/// The `(id, name)` of every image a description names, each once.
pub fn named_in(text: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for (at, _) in text.match_indices(LINK) {
        let Some((id, _)) = text[at + LINK.len()..].split_once(')') else {
            continue;
        };
        let Some((_, name)) = text[..at].rsplit_once("![") else {
            continue;
        };
        if !found.iter().any(|(known, _)| known == id) {
            found.push((id.to_owned(), name.to_owned()));
        }
    }
    found
}

/// Makes the images of `task` those that `text` names, in the open transaction `tx`.
pub fn bind_task(tx: &Connection, hub: &Path, task: &str, text: &str) -> Result<Moves, Refused> {
    let mut moves = Moves::default();
    let named = named_in(text);
    let owner = Owner::Task(task);
    if let Some((_, name)) = named.get(PER_TASK) {
        return Err(refuse(
            400,
            "too_many_images",
            format!("The image {name} is too many: a description has at most {PER_TASK} images."),
        ));
    }
    let images = usable(tx, hub, owner, &named)?;
    if images.iter().map(|i| i.bytes).sum::<u64>() > OWNER_BYTES {
        let message = "The images of a description have at most 20 MiB together.";
        return Err(refuse(400, "too_many_images", message));
    }
    for image in images.iter().filter(|i| i.kind == "draft") {
        take(tx, hub, image, owner, &mut moves)?;
    }
    for old in of_task_in(tx, hub, task)? {
        if images.iter().any(|i| i.id == old.id) {
            continue;
        }
        delete_row(tx, hub, &old.id)?;
        moves.dropped.push(old.path(hub).map_err(unavailable)?);
    }
    Ok(moves)
}

fn delete_row(c: &Connection, hub: &Path, id: &str) -> Result<(), Refused> {
    c.execute("DELETE FROM message_images WHERE image = ?1", [id])
        .map_err(unavailable)?;
    c.execute(
        "DELETE FROM images WHERE hub = ?1 AND id = ?2",
        params![db::key(hub), id],
    )
    .map(drop)
    .map_err(unavailable)
}

fn owned(c: &Connection, hub: &Path, owner: Owner) -> Result<Vec<Image>, Refused> {
    let (kind, _, id) = owner.parts();
    select(
        c,
        &format!("SELECT {COLUMNS} FROM images WHERE hub = ?1 AND kind = ?2 AND owner = ?3 ORDER BY at_ms, rowid"),
        &[&db::key(hub), &kind, &id],
    )
}

fn of_task_in(c: &Connection, hub: &Path, task: &str) -> Result<Vec<Image>, Refused> {
    owned(c, hub, Owner::Task(task))
}

/// The images of a task's description.
pub fn of_task(hub: &Path, task: &str) -> Result<Vec<Image>, Refused> {
    of_task_in(&db::open_default().map_err(unavailable)?, hub, task)
}

/// Deletes all images of a chat or task, the files first: when that fails, the rows still say what
/// is left.
pub fn delete_owner(hub: &Path, owner: Owner) -> Result<(), Refused> {
    let mut c = db::open_default().map_err(unavailable)?;
    let tx = db::immediate(&mut c).map_err(unavailable)?;
    let folder = owner_folder(hub, owner).map_err(unavailable)?;
    match std::fs::remove_dir_all(&folder) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(unavailable(format!("{}: {e}", folder.display())));
        }
        _ => {}
    }
    for image in owned(&tx, hub, owner)? {
        delete_row(&tx, hub, &image.id)?;
    }
    tx.commit().map_err(unavailable)
}

/// A stage session that could read a task's images, with the folders it really used.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub task: String,
    pub session: String,
    pub config: PathBuf,
    pub tmp: PathBuf,
}

/// Records a session, so that its copies of the images can be found when the task is deleted.
pub fn record_session(hub: &Path, s: &Session) -> Result<(), String> {
    let text = |p: &Path| {
        p.to_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{} is not UTF-8", p.display()))
    };
    db::open_default()?
        .execute(
            "INSERT OR REPLACE INTO image_sessions(hub, task, session, config, tmp)
             VALUES(?1, ?2, ?3, ?4, ?5)",
            params![
                db::key(hub),
                s.task,
                s.session,
                text(&s.config)?,
                text(&s.tmp)?
            ],
        )
        .map(drop)
        .map_err(|e| format!("cannot record the session of the images: {e}"))
}

/// The recorded sessions of `task`.
pub fn sessions(hub: &Path, task: &str) -> Result<Vec<Session>, String> {
    let c = db::open_default()?;
    let read = || {
        let mut st = c.prepare(
            "SELECT task, session, config, tmp FROM image_sessions WHERE hub = ?1 AND task = ?2",
        )?;
        let rows = st.query_map(params![db::key(hub), task], |r| {
            Ok(Session {
                task: r.get(0)?,
                session: r.get(1)?,
                config: PathBuf::from(r.get::<_, String>(2)?),
                tmp: PathBuf::from(r.get::<_, String>(3)?),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
    };
    read().map_err(db::s)
}

/// Call it only once the session's files are gone.
pub fn forget_session(hub: &Path, s: &Session) -> Result<(), String> {
    db::open_default()?
        .execute(
            "DELETE FROM image_sessions WHERE hub = ?1 AND task = ?2 AND session = ?3",
            params![db::key(hub), s.task, s.session],
        )
        .map(drop)
        .map_err(db::s)
}

/// Deletes what a deleted task leaves: its images and what Claude Code kept of the sessions that
/// could read them. What cannot be deleted is named, and [`sweep`] tries it again.
pub fn forget_task(hub: &Path, task: &str) -> Vec<String> {
    let mut failed = Vec::new();
    if let Err(e) = delete_owner(hub, Owner::Task(task)) {
        failed.push(e.message);
    }
    let recorded = sessions(hub, task).unwrap_or_else(|e| {
        failed.push(e);
        Vec::new()
    });
    for s in &recorded {
        // Claude Code uses `/tmp` for some files whatever `TMPDIR` says.
        let tmps = [s.tmp.clone(), PathBuf::from("/tmp")];
        let gone = session_usage::delete_session_files(&s.config, &tmps, &s.session)
            .and_then(|()| forget_session(hub, s));
        if let Err(e) = gone {
            failed.push(format!("session {}: {e}", s.session));
        }
    }
    failed
}

/// The tasks with a recorded session that are deleted.
fn deleted_tasks(hub: &Path) -> Result<Vec<String>, String> {
    let c = db::open_default()?;
    let read = || {
        let mut st = c.prepare(
            "SELECT DISTINCT s.task FROM image_sessions s JOIN tasks t
               ON t.hub = s.hub AND t.id = s.task
             WHERE s.hub = ?1 AND json_valid(t.json) AND json_extract(t.json, '$.deleted') IS 1",
        )?;
        let rows = st.query_map([db::key(hub)], |r| r.get(0))?;
        rows.collect::<Result<Vec<String>, _>>()
    };
    read().map_err(db::s)
}

/// The clean-up at start: old drafts, images whose chat or task is gone (the retry of a failed
/// deletion), files without a row and rows without a file.
pub fn sweep(hub: &Path, now_ms: i64) -> Result<(), String> {
    let of = |e: Refused| e.message;
    let mut c = db::open_default()?;
    let tx = db::immediate(&mut c).map_err(db::s)?;
    let key = db::key(hub);
    let gone = select(
        &tx,
        &format!(
            "SELECT {COLUMNS} FROM images WHERE hub = ?1 AND (
               (kind = 'draft' AND at_ms <= ?2)
               OR (kind = 'chat' AND NOT EXISTS(SELECT 1 FROM assistant_chats c
                     WHERE c.hub = images.hub AND c.id = images.owner))
               OR (kind = 'task' AND NOT EXISTS(SELECT 1 FROM tasks t
                     WHERE t.hub = images.hub AND t.id = images.owner
                       AND NOT (json_valid(t.json) AND json_extract(t.json, '$.deleted') IS 1))))"
        ),
        &[&key, &(now_ms - DRAFT_MS)],
    )
    .map_err(of)?;
    for image in &gone {
        let path = image.path(hub)?;
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                // The row stays, so the next start tries again.
                eprintln!("images: cannot delete {}: {e}", path.display());
            }
            _ => delete_row(&tx, hub, &image.id).map_err(of)?,
        }
    }
    let all = select(
        &tx,
        &format!("SELECT {COLUMNS} FROM images WHERE hub = ?1"),
        &[&key],
    )
    .map_err(of)?;
    let mut known = HashSet::new();
    for image in &all {
        let path = image.path(hub)?;
        if path.is_file() {
            known.insert(path);
        } else {
            delete_row(&tx, hub, &image.id).map_err(of)?;
        }
    }
    let root = folder(hub)?;
    remove_unknown(&root.join("drafts"), &known);
    for group in ["chats", "tasks"] {
        for owner in entries(&root.join(group)) {
            remove_unknown(&owner, &known);
            // Only an empty folder goes.
            let _ = std::fs::remove_dir(&owner);
        }
    }
    tx.commit().map_err(db::s)?;
    for task in deleted_tasks(hub)? {
        for e in forget_task(hub, &task) {
            eprintln!("images: task {task}: {e}");
        }
    }
    Ok(())
}

/// The content of a real folder. A link is not followed: files behind it are not the hub's.
fn entries(folder: &Path) -> Vec<PathBuf> {
    if !std::fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
        return vec![];
    }
    let read = std::fs::read_dir(folder).into_iter().flatten().flatten();
    read.map(|e| e.path()).collect()
}

fn remove_unknown(folder: &Path, known: &HashSet<PathBuf>) {
    for file in entries(folder).iter().filter(|f| !known.contains(*f)) {
        if let Err(e) = std::fs::remove_file(file) {
            eprintln!("images: cannot delete {}: {e}", file.display());
        }
    }
}

/// A PNG of equally wide bands of these colours, left to right, for the picture of an AI Test. Its
/// data is not compressed, so no crate is needed.
pub fn bands_png(colours: &[[u8; 3]]) -> Vec<u8> {
    const BAND: usize = 64;
    const HEIGHT: usize = 96;
    let mut row = vec![0]; // Filter: none.
    for colour in colours {
        row.extend(std::iter::repeat_n(colour, BAND).flatten());
    }
    let raw = row.repeat(HEIGHT);
    let mut data = vec![0x78, 0x01];
    let blocks = raw.chunks(usize::from(u16::MAX));
    let last = blocks.len() - 1;
    for (i, block) in blocks.enumerate() {
        let len = u16::try_from(block.len()).expect("a chunk of at most u16::MAX");
        data.push(u8::from(i == last));
        data.extend(len.to_le_bytes());
        data.extend((!len).to_le_bytes());
        data.extend(block);
    }
    data.extend(adler32(&raw).to_be_bytes());
    let size = |n: usize| u32::try_from(n).expect("a small picture").to_be_bytes();
    // 8 bits per channel, RGB.
    let head = [
        &size(colours.len() * BAND)[..],
        &size(HEIGHT),
        &[8, 2, 0, 0, 0],
    ]
    .concat();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, body) in [(b"IHDR", &head), (b"IDAT", &data), (b"IEND", &vec![])] {
        let named = [&kind[..], body].concat();
        png.extend(size(body.len()));
        png.extend(&named);
        png.extend(crc32(&named).to_be_bytes());
    }
    png
}

fn adler32(bytes: &[u8]) -> u32 {
    let (a, b) = bytes.iter().fold((1u32, 0u32), |(a, b), x| {
        let a = (a + u32::from(*x)) % 65_521;
        (a, (b + a) % 65_521)
    });
    b << 16 | a
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |crc, x| {
        (0..8).fold(crc ^ u32::from(*x), |c, _| {
            (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())
        })
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A complete PNG header of the given size, with `extra` bytes of made-up picture data.
    pub(crate) fn png(width: u32, height: u32, extra: usize) -> Vec<u8> {
        let mut out = PNG.to_vec();
        let mut chunk = |kind: &[u8], data: &[u8]| {
            out.extend((data.len() as u32).to_be_bytes());
            out.extend(kind);
            out.extend(data);
            out.extend([0; 4]);
        };
        let mut header = width.to_be_bytes().to_vec();
        header.extend(height.to_be_bytes());
        header.extend([8, 2, 0, 0, 0]);
        chunk(b"IHDR", &header);
        chunk(b"IDAT", &vec![7; extra]);
        chunk(b"IEND", &[]);
        out
    }

    fn jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut out = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2, 0xff, 0xc2, 0, 9, 8];
        out.extend(height.to_be_bytes());
        out.extend(width.to_be_bytes());
        out.extend([1, 0]);
        out.extend([
            0xff, 0xda, 0, 3, 1, 5, 0xff, 0, 6, 0xff, 0xd0, 7, 0xff, 0xd9,
        ]);
        out
    }

    fn webp(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = b"RIFF".to_vec();
        out.extend((data.len() as u32 + 12).to_le_bytes());
        out.extend(b"WEBP");
        out.extend(kind);
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    fn hub(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-images-{name}-{}", util::uniq()));
        std::fs::create_dir_all(d.join(".dtech-aidlc")).unwrap();
        d
    }

    fn files(folder: &Path) -> usize {
        entries(folder)
            .iter()
            .map(|p| if p.is_dir() { files(p) } else { 1 })
            .sum()
    }

    fn stored(hub: &Path) -> usize {
        files(&folder(hub).unwrap())
    }

    fn task(hub: &Path, id: &str) {
        db::open_default()
            .unwrap()
            .execute(
                "INSERT INTO tasks(hub, id, n, json) VALUES(?1, ?2, 1, '{}')",
                params![db::key(hub), id],
            )
            .unwrap();
    }

    fn link(i: &Image) -> String {
        format!("![{}](hub-image:{})", i.name, i.id)
    }

    fn bind(hub: &Path, task: &str, text: &str) -> Result<(), Refused> {
        let mut c = db::open_default().unwrap();
        let tx = db::immediate(&mut c).unwrap();
        let moves = bind_task(&tx, hub, task, text)?;
        tx.commit().unwrap();
        moves.keep();
        Ok(())
    }

    #[test]
    fn inspect_reads_every_type() {
        let info = |media_type, width, height| {
            Ok(Info {
                media_type,
                width,
                height,
            })
        };
        assert_eq!(inspect(&png(3, 4, 10)), info("image/png", 3, 4));
        assert_eq!(inspect(&jpeg(640, 480)), info("image/jpeg", 640, 480));
        let lossy = [0, 0, 0, 0x9d, 1, 0x2a, 5, 0, 6, 0];
        assert_eq!(inspect(&webp(b"VP8 ", &lossy)), info("image/webp", 5, 6));
        // 14 bits each, minus one: 7x8.
        let bits = 6u32 | (7 << 14);
        let lossless = [&[0x2f][..], &bits.to_le_bytes(), &[0]].concat();
        assert_eq!(inspect(&webp(b"VP8L", &lossless)), info("image/webp", 7, 8));
        let mut extended = webp(b"VP8X", &[0, 0, 0, 0, 8, 0, 0, 9, 0, 0]);
        let picture = webp(b"VP8 ", &lossy);
        extended.extend(&picture[12..]);
        let length = extended.len() as u32 - 8;
        extended[4..8].copy_from_slice(&length.to_le_bytes());
        assert_eq!(inspect(&extended), info("image/webp", 9, 10));
    }

    #[test]
    fn inspect_refuses_wrong_truncated_and_large() {
        for wrong in [&b"<svg/>"[..], b"GIF89a", b"<html>", b""] {
            assert!(inspect(wrong).unwrap_err().contains("PNG, JPEG or WebP"));
        }
        let lossy = webp(b"VP8 ", &[0, 0, 0, 0x9d, 1, 0x2a, 5, 0, 6, 0]);
        for whole in [png(3, 4, 10), jpeg(5, 6), lossy] {
            for length in 12..whole.len() {
                assert!(inspect(&whole[..length]).is_err(), "{length}");
            }
        }
        assert!(inspect(&png(2_000, 1, 1)).is_ok());
        assert!(inspect(&png(2_001, 1, 1)).unwrap_err().contains("2,000"));
        assert!(inspect(&png(0, 1, 1)).is_err());
        let frame = png(1, 1, 0).len();
        assert!(inspect(&png(1, 1, MAX_BYTES - frame)).is_ok());
        let error = inspect(&png(1, 1, MAX_BYTES - frame + 1)).unwrap_err();
        assert!(error.contains("5 MiB"), "{error}");
    }

    #[test]
    fn refused_upload_keeps_nothing() {
        let hub = hub("refused");
        let e = store_draft(&hub, "a\n.png", b"<html>", 1).unwrap_err();
        assert_eq!((e.status, e.code), (400, "invalid_image"));
        assert!(e.message.starts_with("a.png is not a PNG"), "{}", e.message);
        assert_eq!(stored(&hub), 0);
    }

    #[cfg(unix)]
    #[test]
    fn stored_file_is_private_and_reads_back() {
        use std::os::unix::fs::PermissionsExt;
        let hub = hub("private");
        let bytes = png(3, 4, 99);
        let image = store_draft(&hub, "shot.png", &bytes, 1).unwrap();
        assert_eq!(read(&hub, &image.id).unwrap(), ("image/png".into(), bytes));
        let path = image.path(&hub).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&path), mode(path.parent().unwrap())), (0o600, 0o700));
        let other = super::tests::hub("other");
        assert_eq!(read(&other, &image.id).unwrap_err().status, 404);
    }

    #[test]
    fn failed_commit_moves_the_file_back() {
        let hub = hub("back");
        task(&hub, "t-0001");
        let image = store_draft(&hub, "a.png", &png(1, 1, 1), 1).unwrap();
        let mut c = db::open_default().unwrap();
        let tx = db::immediate(&mut c).unwrap();
        let moves = bind_task(&tx, &hub, "t-0001", &link(&image)).unwrap();
        assert!(!image.path(&hub).unwrap().exists());
        drop(tx);
        drop(moves);
        assert!(image.path(&hub).unwrap().is_file());
        assert_eq!(of_task(&hub, "t-0001").unwrap(), []);
        assert!(read(&hub, &image.id).is_ok());
    }

    #[test]
    fn sweep_removes_old_drafts_and_orphans() {
        let hub = hub("sweep");
        for id in ["t-0001", "t-0002"] {
            task(&hub, id);
        }
        let add = |at| store_draft(&hub, "a.png", &png(1, 1, 1), at).unwrap();
        let (old, new, kept, orphan, lost) = (add(1), add(2), add(1), add(1), add(2));
        bind(&hub, "t-0001", &link(&kept)).unwrap();
        bind(&hub, "t-0002", &link(&orphan)).unwrap();
        db::open_default()
            .unwrap()
            .execute(
                "UPDATE tasks SET json = '{\"deleted\":true}' WHERE hub = ?1 AND id = 't-0002'",
                [db::key(&hub)],
            )
            .unwrap();
        std::fs::remove_file(lost.path(&hub).unwrap()).unwrap();
        let stray = folder(&hub).unwrap().join("drafts/stray.png");
        std::fs::write(&stray, "x").unwrap();

        sweep(&hub, DRAFT_MS + 1).unwrap();

        let there = |i: &Image| read(&hub, &i.id).is_ok();
        assert_eq!(
            [&old, &new, &kept, &orphan, &lost].map(there),
            [false, true, true, false, false]
        );
        assert_eq!(stored(&hub), 2);
        assert!(!stray.exists());
    }

    #[cfg(unix)]
    #[test]
    fn sweep_deletes_nothing_behind_a_link() {
        let hub = hub("sweep-link");
        let outside = hub.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("mine.txt"), "x").unwrap();
        let chats = folder(&hub).unwrap().join("chats");
        std::fs::create_dir_all(&chats).unwrap();
        std::os::unix::fs::symlink(&outside, chats.join("c-1")).unwrap();

        sweep(&hub, 1).unwrap();

        assert!(outside.join("mine.txt").is_file());
    }

    #[test]
    fn hundred_drafts_is_the_limit() {
        let hub = hub("hundred");
        let add = || store_draft(&hub, "a.png", &png(1, 1, 1), 1);
        for _ in 0..DRAFTS {
            add().unwrap();
        }
        let e = add().unwrap_err();
        assert_eq!(e.code, "too_many_drafts");
        assert!(e.message.contains("100"), "{}", e.message);
        assert_eq!(stored(&hub), 100);
    }

    #[test]
    fn expired_drafts_do_not_count_toward_the_limit() {
        let hub = hub("expired");
        let add = |at| store_draft(&hub, "a.png", &png(1, 1, 1), at);
        let old = add(1).unwrap();
        for _ in 1..DRAFTS {
            add(2).unwrap();
        }
        // One millisecond too early: refused, and the old one stays.
        assert_eq!(add(DRAFT_MS).unwrap_err().code, "too_many_drafts");
        assert!(read(&hub, &old.id).is_ok());

        let new = add(DRAFT_MS + 1).unwrap();

        assert!(read(&hub, &new.id).is_ok());
        assert_eq!(read(&hub, &old.id).unwrap_err().status, 404);
        assert_eq!(stored(&hub), 100);
    }

    #[test]
    fn sessions_are_recorded_per_task() {
        let hub = hub("sessions");
        let s = |task: &str| Session {
            task: task.into(),
            session: format!("s-{task}"),
            config: "/c".into(),
            tmp: "/t".into(),
        };
        record_session(&hub, &s("t-0001")).unwrap();
        record_session(&hub, &s("t-0002")).unwrap();
        record_session(&hub, &s("t-0001")).unwrap();
        assert_eq!(sessions(&hub, "t-0001").unwrap(), [s("t-0001")]);
        forget_session(&hub, &s("t-0001")).unwrap();
        assert_eq!(sessions(&hub, "t-0001").unwrap(), []);
        assert_eq!(sessions(&hub, "t-0002").unwrap().len(), 1);
    }

    #[test]
    fn bands_png_is_a_whole_picture() {
        // The check values of both sums.
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(adler32(b"123456789"), 0x091e_01de);
        let png = bands_png(&[[255, 0, 0], [0, 255, 0], [0, 0, 255]]);
        let info = inspect(&png).unwrap();
        assert_eq!((info.width, info.height), (192, 96));
    }
}
