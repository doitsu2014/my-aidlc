//! Embedded asset parity checks for shipped harness bundles.

use dtech_aidlc::{harness_commands, scope};
use std::fs;
use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn bundled_harness_manifests_reference_embedded_files() {
    for harness in ["claude", "deepseek"] {
        let manifest = harness_commands::harness_manifest(harness).unwrap();
        let file_names: Vec<&str> = manifest["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["source"].as_str().unwrap())
            .collect();
        for file in file_names {
            let source = format!("harness/{harness}/{file}");
            assert!(
                scope::embedded_asset(&source).is_some(),
                "missing embedded {source}"
            );
        }
        for contract in ["delegation-policy.md", "delegation-result-contract.md"] {
            let source = format!("harness/{harness}/skills/aidlc/{contract}");
            let embedded = scope::embedded_asset(&source).expect("delegation asset embedded");
            let disk = fs::read(repo().join(&source)).expect("delegation source exists");
            assert_eq!(embedded, disk.as_slice(), "{source} differs from embedded");
            assert!(!embedded.is_empty(), "{source} must not be empty");
        }
    }
}
