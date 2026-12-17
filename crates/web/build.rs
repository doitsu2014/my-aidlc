//! Sets the Leptos output name for plain `cargo` builds, and embeds the site that
//! `cargo leptos build` wrote (`target/site/pkg/*`) into the binary as `SITE`.

use std::fmt::Write as _;
use std::path::PathBuf;

include!("site_check.rs");

fn content_type(file: &str) -> Option<&'static str> {
    match file.rsplit_once('.')?.1 {
        "js" => Some("text/javascript; charset=utf-8"),
        "wasm" => Some("application/wasm"),
        "css" => Some("text/css; charset=utf-8"),
        _ => None,
    }
}

fn main() {
    if std::env::var_os("LEPTOS_OUTPUT_NAME").is_none() {
        println!("cargo:rustc-env=LEPTOS_OUTPUT_NAME=dtech-aidlc-web");
    }
    println!("cargo::rustc-check-cfg=cfg(site_embedded)");
    println!("cargo:rerun-if-env-changed=DTECH_AIDLC_WEB_SITE");
    let site = std::env::var_os("DTECH_AIDLC_WEB_SITE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"),
            )
            .join("../../target/site")
        });
    let pkg = site.join("pkg");
    println!("cargo:rerun-if-changed={}", pkg.display());
    let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(&pkg)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .filter(|(name, _)| content_type(name).is_some())
        .collect();
    files.sort();
    let names: Vec<String> = files.iter().map(|(n, _)| n.clone()).collect();
    if !files.is_empty() && !site_complete(&names) {
        println!("cargo:warning=site incomplete: run cargo leptos build --release");
        files.clear();
    }
    let mut out = String::from("pub static SITE: &[(&str, &str, &[u8])] = &[\n");
    for (name, path) in &files {
        let abs = path.canonicalize().unwrap_or_else(|_| path.clone());
        println!("cargo:rerun-if-changed={}", abs.display());
        let _ = writeln!(
            out,
            "    (\"/pkg/{name}\", \"{}\", include_bytes!({:?})),",
            content_type(name).unwrap_or_default(),
            abs.display().to_string()
        );
    }
    out.push_str("];\n");
    if files.is_empty() {
        println!(
            "cargo:warning=site not built: run cargo leptos build --release before cargo install"
        );
    } else {
        println!("cargo:rustc-cfg=site_embedded");
    }
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(out_dir.join("site.rs"), out).expect("OUT_DIR is writable");
}
