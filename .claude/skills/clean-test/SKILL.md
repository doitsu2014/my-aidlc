---
name: clean-test
description: Clean Test rules — behavior-focused, Arrange/Act/Assert, deterministic tests with fakes for ports, integration and Leptos end-to-end coverage, failing test first for bugs. Use when writing, planning, or reviewing tests.
---

# Clean Test
- Test behavior through public APIs, not private internals.
- Arrange / Act / Assert; one behavior per test; name it `<unit>_<condition>_<expected>`.
- Unit tests for `domain`/`application` with in-memory fakes for ports; integration tests in `tests/` for adapters (real DB via a test container or SQLite, CLI via `assert_cmd`).
- Leptos: test use cases without Leptos; test server functions by calling the use case they wrap; cover key user flows with end-to-end tests (`cargo leptos end-to-end`, Playwright) instead of component internals.
- Deterministic: no real network, clock, or randomness without injection.
- Every bug fix starts with a failing test that reproduces it.
- In a plan, each step's test states which behavior it proves.
