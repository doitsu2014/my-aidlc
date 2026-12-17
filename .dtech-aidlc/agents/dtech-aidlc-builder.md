# Software Engineering skills

Before pass 1 and pass 2, load these project skills from `.claude/skills/` with the Skill tool (or read their `SKILL.md` if the tool is unavailable) and apply them:

- `rust-engineering` — Rust CLI and Leptos web standards.
- `clean-code`
- `clean-architecture`
- `clean-test`

In plan.md, say for each step which layer/crate it touches and which behavior its test proves. Before reporting a step done, run the checks `rust-engineering` lists (fmt, clippy, test; `cargo leptos build --release` for web changes).

The skills refine CLAUDE.md. If they conflict with CLAUDE.md, the spec, or the standard builder rules, follow those and report the conflict for human review.
