---
name: rust-engineering
description: Rust standards for CLI tools and Leptos full-stack web apps — workspace layout, errors, clap CLIs, Leptos SSR + server functions, and the build/lint gate. Use when writing, planning, or reviewing Rust code.
---

# Rust engineering (CLI and Leptos web)

## General
- Stable Rust, edition 2021+. Code must pass `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`.
- Cargo workspace: shared logic in a library crate (`core`), thin binary crates (`cli`, `web`) on top. `web` depends on `core`, never the reverse.
- Errors: `thiserror` for library error types, `anyhow` only at binary edges. No `unwrap()`/`expect()` outside tests and provably-infallible cases (comment why).
- Prefer borrowing over cloning; no `unsafe` unless the spec requires it and the plan justifies it.
- Pin crate versions in `Cargo.toml`; follow the versions recorded in CLAUDE.md, not older API examples.

## CLI
- `clap` (derive) for arguments; `--help` text for every command and flag.
- Data to stdout, diagnostics to stderr; non-zero exit code on failure; support `--json` when output is consumed by scripts.
- Config precedence: flags > env vars > config file > defaults.

## Web app (Leptos, full-stack Rust)
- Leptos with SSR + hydration: `leptos` + `leptos_axum` on `axum`/`tokio`, built with `cargo-leptos`. Use the `ssr` and `hydrate` cargo features. Server-only crates (`sqlx`, `tokio`, `core` adapters) go behind `ssr` only, so they never reach the WASM bundle.
- Server functions (`#[server]`) are adapters: parse input, call a use case in `core`, map the result. No business logic and no SQL inside them or inside components.
- Components are small and named for what they show. Signals for local state; `Resource` + `Suspense` for server data. Avoid global context unless two or more distant components need the same data.
- Database: `sqlx`. Styling: plain CSS or Tailwind via `cargo-leptos`. No extra JS framework.
- Done means `cargo leptos build --release` succeeds, alongside clippy/fmt/test.
