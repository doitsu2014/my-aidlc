# dtech-aidlc web app — Design v4

Modernised UI/UX for `dtech-aidlc-web` (Board, Intent, Assistant, Monitor, Extensions, Settings).
Open the HTML files in a browser; **◐ Theme** toggles light/dark.

Seven pages. The Assistant shows version 2.40.0 and comes from the approved mockup of intent `redesign-the-assistant-chat-box-ui-ux-to` (2026-12-25). The other six show version 2.38.0 and are redrawn from the approved mockups of intent `redesign-my-aidlc-app-hub-ui-ux-with-cla` (2026-12-24). Where the built app differs from a mockup, the page follows the built app. All data in the pages is made up.

One rule shapes every page: a page bar, then what needs you with one main action, then one open tab of detail. Rare forms open in a menu, a panel or a dialog.

Implementation plan: [docs/plans/v4-ui-redesign](../plans/v4-ui-redesign/v4-ui-redesign.md).

## Themes

| Theme | Mode | Character |
|---|---|---|
| **Graphite** | Dark (default) | Zinc near-black `#09090b`, soft indigo glow, cards with a faint top sheen |
| **Porcelain** | Light | Paper white `#f7f7f8`, layered soft shadows instead of hard borders |

Brand: **indigo → violet** gradient (`#818cf8 → #a78bfa` dark, `#4f46e5 → #7c3aed` light) on focus rings and links. Primary buttons use `#5b54ee → #4338ca` in both themes, so that white text is easy to read. The logo is the artwork of `.github/logo.svg`, without the gradient; each page draws it from one inline `<symbol>`.
Status colours (emerald, amber, rose, sky) never reuse the brand hue, so "primary action" and "state" never compete.

| File | What |
|---|---|
| [design-system.html](design-system.html) | Principles, color, stage hues, type, shape, controls, status, data, overlays |
| [pages/](pages/index.html) | One file per page: [board](pages/board.html), [task](pages/task.html), [intent](pages/intent.html), [assistant](pages/assistant.html), [monitor](pages/monitor.html), [extensions](pages/extensions.html), [settings](pages/settings.html). Each has its default screen, states and variants, and a regions-and-behaviour spec. Pages are self-contained (the app stylesheet is inlined; its tokens are those of `tokens.css`) so they render in any viewer; `tokens.css` stays the source for implementation |
| [tokens.css](tokens.css) | Tokens + components. Plain CSS, CSP-safe (no `url()`, no web fonts) |

## What changes from v3

The v4 column describes 2.38.0.

| Area | v3 | v4 |
|---|---|---|
| Navigation | Top tab bar | Left sidebar: four pages with a **Needs you** count, status and theme. No repo switcher: only Monitor filters by repo, in its page bar. `⌘K` palette |
| Human work | Approval card buried in the intent page | **Needs you** list on Board: three rows, then "+n more". On the intent page the status panel is first |
| Stage progress | 6 dots | **Stage rail**: 6 segments in stage hues, striped = awaiting you, red = blocked |
| Intent page | 6 stage cards + separate viewer | Status panel, a row of six stages, then six tabs: Report, Changes, Repos, Run log, History, Telemetry. "Commit, PR or close…" is a dialog in the `⋯` menu |
| Gate decision | Approve/Reject | Approve button names the revision; `A`/`R` shortcuts. The reason form opens only when it is needed |
| Monitor | All-mono, pressed-button rows | Four tabs: Overview, Intents, Events, Sessions. Sans UI + mono only for ids; segmented controls; chart coloured by agent or stage |
| Extensions | 4 columns | Agents / Templates switch, layer tabs with an editor, and the resolved brief with layer additions highlighted |
| Settings | 8 horizontal tabs, 6 dropdowns | Nine sections in three groups; gate policy as one switch per stage + plain-language preview |

## Where a new feature goes

1. Does it need a person now? Put it in the status panel or Needs you, as a state with one primary action.
2. Is it information about this item? Put it in the tab that already answers that question. Add a tab only for a new question, up to six.
3. Is it a rare or destructive action? Put it in `⋯`; use a dialog if it has a form.
4. Is it a setting? Put it in an existing Settings section.
5. Never repeat an action or fact, and never add to the sidebar unless it is a new page.
6. Run `layout.mjs`. If a limit fails, regroup; raising a limit needs the hub operator's approval.

`layout.mjs` is in `crates/web/browser-check`.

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
