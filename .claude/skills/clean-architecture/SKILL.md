---
name: clean-architecture
description: Clean Architecture layering — domain, application (use cases + ports), adapters, wiring — with inward-only dependencies, scaled to the size of the change. Use when planning module/crate structure or adding I/O, HTTP, CLI, or database code.
---

# Clean Architecture
- Layers: `domain` (entities, rules, no I/O) → `application` (use cases, ports as traits) → `adapters` (DB, HTTP, Leptos server functions, CLI, filesystem) → `main` (wiring).
- Dependencies point inward only; `domain` depends on no framework crate (no leptos, axum, sqlx, clap).
- Adapters implement ports defined by `application`; wiring happens in `main`.
- CLI and web are two adapters over the same use cases; never duplicate a rule in both.
- Scale the layers to the change: a small tool may collapse to `core` + binaries. Do not add layers the spec does not need.
