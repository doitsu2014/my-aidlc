# dtech-aidlc web app — Design v4

Modernised UI/UX for `dtech-aidlc-web` (Board, Intent, Monitor, Extensions, Settings).
Open the HTML files in a browser; **◐ Theme** toggles light/dark.

The six pages are redrawn from the live hub (2026-12-21) in Open Design project `dtech-aidlc-hub-pages`: each default frame matches a screenshot of the built app, and the states and spec describe what the app does today. Exception: `intent.html` is a redesign, not the live layout. Runner and Affected repos move out of the rail into an Operations band under the stepper; its spec lists what moved.

Implementation plan: [docs/plans/v4-ui-redesign](../plans/v4-ui-redesign/v4-ui-redesign.md).

## Themes

| Theme | Mode | Character |
|---|---|---|
| **Graphite** | Dark (default) | Zinc near-black `#09090b`, soft indigo glow, cards with a faint top sheen |
| **Porcelain** | Light | Paper white `#f7f7f8`, layered soft shadows instead of hard borders |

Brand: **indigo → violet** gradient (`#818cf8 → #a78bfa` dark, `#4f46e5 → #7c3aed` light) on primary buttons, focus rings and links. The logo is the artwork of `.github/logo.svg`, without the gradient; each page draws it from one inline `<symbol>`.
Status colours (emerald, amber, rose, sky) never reuse the brand hue, so "primary action" and "state" never compete.

| File | What |
|---|---|
| [design-system.html](design-system.html) | Principles, color, stage hues, type, shape, controls, status, data, overlays |
| [pages/](pages/index.html) | One file per page: [board](pages/board.html), [task](pages/task.html), [intent](pages/intent.html), [monitor](pages/monitor.html), [extensions](pages/extensions.html), [settings](pages/settings.html). Each has its default screen, states and variants, and a regions-and-behaviour spec. Pages are self-contained (CSS inlined from `tokens.css`) so they render in any viewer; `tokens.css` stays the source for implementation |
| [tokens.css](tokens.css) | Tokens + components. Plain CSS, CSP-safe (no `url()`, no web fonts) |

## What changes from v3

| Area | v3 | v4 |
|---|---|---|
| Navigation | Top tab bar | Left sidebar: repo switcher, nav with a **Needs you** count, status and theme; `⌘K` palette |
| Human work | Approval card buried in the intent page | **Needs you** inbox on Board: awaiting_approval, blocked, ready-to-close |
| Stage progress | 6 dots | **Stage rail**: 6 segments in stage hues, striped = awaiting you, red = blocked |
| Intent page | 6 stage cards + separate viewer | Stepper header; decision card first; artifact tabs inline; runner/repos/audit in right rail |
| Gate decision | Approve/Reject | Approve button names the revision; `A`/`R` shortcuts |
| Monitor | All-mono, pressed-button rows | Sans UI + mono only for ids; segmented controls; chart coloured by stage |
| Extensions | 4 columns | Editor with layer tabs + resolved brief with layer additions highlighted |
| Settings | 8 horizontal tabs, 6 dropdowns | Grouped vertical sections; gate policy as 6 stage tiles + plain-language preview |

## Mapping to `crates/web/style/tailwind.css`

Existing `@theme` names keep their meaning; update values and add the new ones:

- Update: `bg surface surface-2 surface-3 border text muted accent on-accent accent-dim ok/warn/err(-dim)` → values in `tokens.css`.
- Add: `border-strong subtle accent-hover info info-dim st-plan st-design st-build st-test st-deploy st-maintain`.
- Replace `.dot*` with `.rail` / `.stepper`; replace `button[aria-pressed]` rows with `.seg`; `.badge-ok/.badge-err` → `.badge.ok/.err` (+ `warn info accent`).
- `-dim` tokens are 12% alpha in dark mode, so they tint any surface. In light mode they are solid pastels.

## Vim mode (optional)

Multi-line Markdown editors (Extensions layer, task description, gate reason) get a per-browser **VIM** switch, off by default.
Rules are in `design-system.html#editor`. The most important ones: Esc never closes a modal, `:w` runs the same validated save as the button, and no Vim command ever decides a gate.

Implementation: CodeMirror 6 + `@replit/codemirror-vim`, vendored as one local bundle next to `chart.umd.min.js` (CSP `script-src 'self'`).
Load it lazily when an editor mounts, and toggle Vim through a CodeMirror compartment.
