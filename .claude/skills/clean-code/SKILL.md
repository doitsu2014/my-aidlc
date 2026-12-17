---
name: clean-code
description: Clean Code rules for naming, function size, comments, dead code, and type-driven design. Use when writing, planning, or reviewing any code.
---

# Clean Code
- Names reveal intent; no abbreviations except well-known ones.
- Small functions that do one thing at one level of abstraction; early returns over deep nesting.
- No dead code, commented-out code, or speculative abstractions (an interface/trait needs a second implementation or a test double to exist).
- Comments explain *why*, not *what*.
- Make illegal states unrepresentable: newtypes and enums over primitive flags/strings.
- Keep diffs focused: no drive-by renames or reformatting outside the change.
