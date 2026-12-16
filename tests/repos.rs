//! `.dtech-aidlc/repos.json` load and list.
mod common;
use common::*;
use dtech_aidlc_core::repos;
use serde_json::json;

#[test]
fn missing_file_is_an_empty_list() {
    let root = tmp();
    assert_eq!(repos::list(&root).unwrap(), json!([]));
}

#[test]
fn valid_file_lists_name_and_url() {
    let root = tmp();
    std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
    std::fs::write(
        repos::path(&root),
        r#"{"repos":[{"name":"other","url":"git@github.com:org/other.git"}]}"#,
    )
    .unwrap();
    assert_eq!(
        repos::list(&root).unwrap(),
        json!([{"name":"other","url":"git@github.com:org/other.git"}])
    );
}

#[test]
fn duplicate_name_is_an_error() {
    let root = tmp();
    std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
    std::fs::write(
        repos::path(&root),
        r#"{"repos":[{"name":"a","url":"u1"},{"name":"a","url":"u2"}]}"#,
    )
    .unwrap();
    let err = repos::list(&root).unwrap_err();
    assert!(err.contains("repos.json"), "{err}");
    assert!(err.contains("duplicate"), "{err}");
}

#[test]
fn non_object_file_is_an_error() {
    let root = tmp();
    std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
    std::fs::write(repos::path(&root), "[1]").unwrap();
    let err = repos::list(&root).unwrap_err();
    assert!(err.contains("repos.json"), "{err}");
}

#[test]
fn schema_boundaries_are_validated() {
    let root = tmp();
    std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
    for invalid in [
        "{", r#"{}"#, r#"{"repos":{}}"#, r#"{"repos":[null]}"#,
        r#"{"repos":[{"url":"u"}]}"#, r#"{"repos":[{"name":1,"url":"u"}]}"#,
        r#"{"repos":[{"name":"a"}]}"#, r#"{"repos":[{"name":"a","url":1}]}"#,
    ] {
        std::fs::write(repos::path(&root), invalid).unwrap();
        assert!(repos::list(&root).unwrap_err().contains("repos.json"), "{invalid}");
    }
    std::fs::write(repos::path(&root), r#"{"repos":[{"name":"a","url":"u","extra":true}]}"#).unwrap();
    assert_eq!(repos::list(&root).unwrap(), json!([{"name":"a","url":"u"}]));
}

#[test]
fn cli_lists_repos_and_reports_invalid_files() {
    let root = tmp();
    let (ok, out, _) = cli(&root, &["repos"]);
    assert!(ok);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap(), json!([]));
    std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
    std::fs::write(repos::path(&root), r#"{"repos":[{"name":"other","url":"git@github.com:org/other.git"}]}"#).unwrap();
    let (ok, out, _) = cli(&root, &["repos"]);
    assert!(ok);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap(), json!([{"name":"other","url":"git@github.com:org/other.git"}]));
    std::fs::write(repos::path(&root), "{").unwrap();
    let (ok, _, err) = cli(&root, &["repos"]);
    assert!(!ok);
    assert!(err.contains("repos.json"), "{err}");
}

#[test]
fn empty_name_or_url_is_an_error() {
    let root = tmp();
    std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
    std::fs::write(
        repos::path(&root),
        r#"{"repos":[{"name":"","url":"https://example.com/x.git"}]}"#,
    )
    .unwrap();
    assert!(repos::list(&root).unwrap_err().contains("repos.json"));
    std::fs::write(
        repos::path(&root),
        r#"{"repos":[{"name":"x","url":""}]}"#,
    )
    .unwrap();
    assert!(repos::list(&root).unwrap_err().contains("repos.json"));
}
