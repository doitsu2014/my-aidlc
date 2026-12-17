/// Whether `names` (the files in `target/site/pkg`) hold a whole site: at least one `.js`,
/// one `.wasm` and one `.css`. Shared by `build.rs` and the crate's tests through `include!`.
pub fn site_complete(names: &[String]) -> bool {
    ["js", "wasm", "css"].iter().all(|ext| names.iter().any(|n| n.rsplit_once('.').is_some_and(|(_, e)| e == *ext)))
}
