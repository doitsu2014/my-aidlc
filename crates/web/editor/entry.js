// The dtech-aidlc Markdown editor: CodeMirror 6 + @replit/codemirror-vim, bundled by build.sh into
// crates/web/src/monitor/assets/editor.min.js and loaded lazily through `window.dtechEditorLoad`.
// Contract (spec "Bundle contract"): window.DtechEditor = {mount(host, opts)} returns
// {setVim, setValue, getValue, insert, focus, destroy}.
import { EditorState, EditorSelection, Compartment } from "@codemirror/state";
import {
  EditorView, keymap, lineNumbers, gutter, GutterMarker, drawSelection, highlightActiveLine, placeholder,
} from "@codemirror/view";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { markdown } from "@codemirror/lang-markdown";
import { syntaxHighlighting, HighlightStyle } from "@codemirror/language";
import { tags } from "@lezer/highlight";
import { vim, Vim, getCM } from "@replit/codemirror-vim";

// The editor config lives on `view.dom` so the global ex commands can find the editor they ran in.
const CONFIG = "__dtechEditor";

// Ex commands are global in codemirror-vim, so they are defined once and act on the editor the
// command was typed in, and only when its owner passed the matching callback (spec D-d).
let exDefined = false;
function defineEx() {
  if (exDefined) return;
  exDefined = true;
  const config = (cm) => cm.cm6.dom[CONFIG] || {};
  const write = (cm) => {
    const c = config(cm);
    if (c.write && c.onWrite) c.onWrite();
  };
  Vim.defineEx("write", "w", write);
  Vim.defineEx("wq", "wq", write);
  Vim.defineEx("xit", "x", write);
  Vim.defineEx("quit", "q", (cm, params) => {
    const c = config(cm);
    const force = !!(params && params.argString && params.argString.trim().startsWith("!"));
    if (c.quit && c.onQuit) c.onQuit(force);
  });
}

class LineNumber extends GutterMarker {
  constructor(text) {
    super();
    this.text = text;
  }
  eq(other) {
    return other.text === this.text;
  }
  toDOM() {
    return document.createTextNode(this.text);
  }
}

// Vim-style relative numbers: distance from the cursor line, the cursor line itself absolute.
// `lineMarkerChange` redraws them whenever the selection moves.
const relativeLineNumbers = gutter({
  class: "cm-lineNumbers",
  lineMarker(view, line) {
    const doc = view.state.doc;
    const n = doc.lineAt(line.from).number;
    const cursor = doc.lineAt(view.state.selection.main.head).number;
    return new LineNumber(String(n === cursor ? n : Math.abs(n - cursor)));
  },
  lineMarkerChange: (update) => update.selectionSet,
  initialSpacer: (view) => new LineNumber(String(view.state.doc.lines)),
  updateSpacer: (spacer, update) => new LineNumber(String(update.view.state.doc.lines)),
});

// Page CSS cannot reach into the shadow root; custom properties inherit through it.
const theme = EditorView.theme({
  "&": {
    color: "var(--color-text)",
    backgroundColor: "var(--color-surface)",
    font: "inherit",
    height: "100%",
  },
  // The frame (`.ed:focus-within`) draws the focus ring.
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": { fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace" },
  ".cm-content": { caretColor: "var(--color-accent)" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--color-accent)" },
  ".cm-fat-cursor": { background: "var(--color-accent)", color: "var(--color-surface)" },
  "&:not(.cm-focused) .cm-fat-cursor": { background: "none", outline: "solid 1px var(--color-accent)" },
  ".cm-gutters": { backgroundColor: "var(--color-surface)", color: "var(--color-muted)", border: "none" },
  // CodeMirror's default line and selection tints are made for light pages; tint with the accent.
  ".cm-activeLine": { backgroundColor: "color-mix(in srgb, var(--color-accent) 7%, transparent)" },
  ".cm-activeLineGutter": { color: "var(--color-text)", backgroundColor: "color-mix(in srgb, var(--color-accent) 7%, transparent)" },
  ".cm-selectionBackground, &.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground": {
    backgroundColor: "color-mix(in srgb, var(--color-accent) 30%, transparent)",
  },
  ".cm-panels": { backgroundColor: "var(--color-surface)", color: "var(--color-text)" },
  ".cm-vim-panel input": { color: "var(--color-text)", font: "inherit" },
  ".cm-placeholder": { color: "var(--color-muted)" },
});

// CodeMirror's default colours are made for light pages: its list marker is 2:1 on the dark theme.
const highlight = HighlightStyle.define([
  { tag: [tags.meta, tags.comment, tags.contentSeparator, tags.processingInstruction], color: "var(--color-muted)" },
  { tag: tags.link, textDecoration: "underline" },
  { tag: tags.heading, textDecoration: "underline", fontWeight: "bold" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.strong, fontWeight: "bold" },
  { tag: tags.strikethrough, textDecoration: "line-through" },
  { tag: [tags.url, tags.labelName, tags.atom, tags.keyword, tags.string, tags.tagName, tags.typeName], color: "var(--color-accent)" },
]);

function clamp(n, max) {
  return Math.max(0, Math.min(Number.isFinite(n) ? n : 0, max));
}

function mount(host, opts) {
  defineEx();
  const shadow = host.shadowRoot || host.attachShadow({ mode: "open", delegatesFocus: true });
  const vimSlot = new Compartment();
  const gutterSlot = new Compartment();
  const value = opts.value || "";
  const max = opts.maxLength || 0;
  let vimOn = !!opts.vim;
  let mode = vimOn ? "normal" : "plain";
  let pending = "";
  let applying = false;
  let view;

  const status = () => {
    if (!opts.onStatus || !view) return;
    const head = view.state.selection.main.head;
    const line = view.state.doc.lineAt(head);
    opts.onStatus(mode, pending, line.number, head - line.from + 1);
  };
  const listenVim = () => {
    const cm = getCM(view);
    if (!cm) return;
    cm.on("vim-mode-change", (e) => {
      mode = e.mode;
      pending = "";
      status();
    });
    cm.on("vim-keypress", (key) => {
      if (mode !== "insert") pending += key;
      status();
    });
    cm.on("vim-command-done", () => {
      pending = "";
      status();
    });
  };

  const anchor = clamp(opts.selFrom, value.length);
  const extensions = [
    vimSlot.of(vimOn ? vim() : []),
    gutterSlot.of(vimOn ? relativeLineNumbers : lineNumbers()),
    history(),
    drawSelection(),
    highlightActiveLine(),
    syntaxHighlighting(highlight),
    markdown(),
    EditorView.lineWrapping,
    opts.placeholder ? placeholder(opts.placeholder) : [],
    keymap.of([...defaultKeymap, ...historyKeymap]),
    theme,
    // Typing over a selection: Chrome's own contenteditable edit would add a `style` attribute,
    // which the page CSP (style-src) blocks, so the editor inserts the text itself.
    EditorView.domEventHandlers({
      beforeinput(e, v) {
        if (e.inputType !== "insertText" || !e.data || v.state.selection.ranges.every((r) => r.empty)) return false;
        e.preventDefault();
        v.dispatch(v.state.replaceSelection(e.data), { scrollIntoView: true, userEvent: "input.type" });
        return true;
      },
    }),
    EditorView.contentAttributes.of({ "aria-label": opts.label || "", "aria-multiline": "true" }),
    // Like a textarea's maxlength: refuse a change that grows the text past the limit.
    EditorState.changeFilter.of((tr) => !max || tr.newDoc.length <= max || tr.newDoc.length <= tr.startState.doc.length),
    EditorView.updateListener.of((u) => {
      if (u.docChanged && !applying && opts.onChange) opts.onChange(u.state.doc.toString());
      if (u.docChanged || u.selectionSet) status();
    }),
  ];
  view = new EditorView({
    parent: shadow,
    root: shadow,
    state: EditorState.create({
      doc: value,
      selection: EditorSelection.single(anchor, clamp(opts.selTo ?? anchor, value.length)),
      extensions,
    }),
  });
  view.dom[CONFIG] = opts;
  // CodeMirror makes the scroller focusable (tabindex -1), so the host's delegatesFocus lands there;
  // pass that focus on to the content, where the keys are handled.
  view.scrollDOM.addEventListener("focus", () => view.focus());
  if (vimOn) listenVim();
  // The owner unhides the host only after mount returns, and a hidden host cannot take focus.
  if (opts.focus) setTimeout(() => view.dom.isConnected && view.focus(), 0);
  status();

  return {
    setVim(on) {
      vimOn = !!on;
      view.dispatch({
        effects: [
          vimSlot.reconfigure(vimOn ? vim() : []),
          gutterSlot.reconfigure(vimOn ? relativeLineNumbers : lineNumbers()),
        ],
      });
      mode = vimOn ? "normal" : "plain";
      pending = "";
      if (vimOn) listenVim();
      status();
    },
    setValue(text) {
      if (text === view.state.doc.toString()) return;
      applying = true;
      try {
        view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } });
      } finally {
        applying = false;
      }
    },
    getValue: () => view.state.doc.toString(),
    insert(text) {
      view.dispatch(view.state.replaceSelection(text), { scrollIntoView: true, userEvent: "input" });
    },
    focus: () => view.focus(),
    destroy: () => view.destroy(),
  };
}

window.DtechEditor = { mount };
