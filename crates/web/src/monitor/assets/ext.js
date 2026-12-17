'use strict';
// Extensions view (P2d D8): /board/extensions in a hub, /extensions in Mode 1 (read-only).
// It reuses hub.js's DOM builder and request helpers (window.DtechHub), so the access value
// stays in app.js's closure. DOM is built with createElement and textContent only: extension
// text is project-authored and is never parsed as HTML. The only write is putExt, hub mode only.
(function () {
  const A = window.dtechApp;
  const H = window.DtechHub;
  if (!A || !H) return;
  const { h, getJson, send } = H;
  const view = document.getElementById('view-extensions');
  const enc = encodeURIComponent;
  const short = (rev) => rev ? String(rev).replace(/^fnv1a64:/, '').slice(0, 10) : '-';
  const isExt = (p) => p === '/extensions' || p === '/board/extensions';
  const NAV = 'px-3 py-1 rounded-lg hover:bg-surface-2 aria-[current=true]:bg-surface-2';
  const STALE = 'The hub file changed since this page loaded. Reload before saving.';
  // mode: 'hub' | 'repo'; list: GET /api/extensions; detail: GET /api/extensions/<kind>/<name>;
  // previewMap: the last dry-run preview (null = the detail's).
  const S = { mode: 'repo', list: null, detail: null, kind: 'template', name: 'design', repo: '', layer: 'hub', draft: '', errors: [], previewMap: null, saved: '', timer: 0, seq: 0 };
  let R = {}; // live nodes of the current draw

  // The single write path: the hub layer PUT (dry run for live validation, then Save).
  function putExt(kind, name, content, revision, dryRun) {
    return send('PUT', '/api/extensions/hub/' + enc(kind) + '/' + enc(name), { content, revision, dry_run: dryRun });
  }

  const fail = (e) => view.replaceChildren(h('p', { class: 'm-0 err' }, String(e.message || e)));
  const attr = (el, k, v) => { el.setAttribute(k, String(v)); return el; };
  const hubRev = () => S.detail && S.detail.hub ? S.detail.hub.revision : null;
  const repoRow = () => (S.list.repos || []).find((r) => r.name === S.repo) || null;

  async function render(mode) {
    S.mode = mode;
    view.hidden = false;
    try {
      S.list = await getJson('/api/extensions');
      const repos = S.list.repos || [];
      if (!repos.some((r) => r.name === S.repo)) S.repo = repos.length ? repos[0].name : '';
      if (mode !== 'hub') S.layer = 'repo';
      await select(S.kind, S.name, '');
    } catch (e) { fail(e); }
  }

  async function select(kind, name, saved) {
    const d = await getJson('/api/extensions/' + enc(kind) + '/' + enc(name));
    Object.assign(S, { kind, name, detail: d, draft: d.hub ? d.hub.text : '', errors: d.errors || [], previewMap: null, saved });
    draw();
  }

  function previewText() {
    const m = S.previewMap || S.detail.preview || {};
    return (S.repo && m[S.repo]) || m['-'] || '';
  }

  function hint() {
    if (S.mode !== 'hub') return 'Mode 1 · one layer: ' + (S.repo || '-') + ':.dtech-aidlc/ · read-only here';
    if (S.layer === 'hub') return 'Hub layer · ' + (S.list.hub ? S.list.hub.path : '') + '/.dtech-aidlc/ · editable here';
    const r = repoRow();
    return 'Repo layer · ' + (S.repo || '-') + ':.dtech-aidlc/ · read-only, read from ' + (r ? r.source + (r.base ? ' @ ' + r.base.slice(0, 7) : '') : '-');
  }

  function saveHint() {
    if (S.mode !== 'hub') return 'Mode 1 resolves the standard prompt plus the project layer only.';
    if (S.errors.length) return 'Save is disabled while validation errors exist.';
    return 'Saves the hub layer · bearer token + Origin';
  }

  const vItems = () => S.errors.length
    ? S.errors.map((e) => h('li', { class: 'err' }, e))
    : [h('li', { class: 'label' }, 'No validation errors.')];

  function live() {
    R.vlist.replaceChildren(...vItems());
    if (R.save) R.save.disabled = S.errors.length > 0;
    R.preview.textContent = previewText();
    R.saved.textContent = S.saved;
    R.hint.textContent = saveHint();
  }

  // Live validation: a dry-run PUT 300 ms after the last keystroke; a newer one wins.
  function schedule() {
    clearTimeout(S.timer);
    S.timer = setTimeout(async () => {
      const seq = ++S.seq;
      const r = await putExt(S.kind, S.name, S.draft, hubRev(), true);
      let b = {};
      try { b = await r.json(); } catch (e) { /* not JSON */ }
      if (seq !== S.seq) return;
      if (r.ok) { S.errors = b.errors || []; S.previewMap = b.preview || null; } else S.errors = [message(r, b)];
      live();
    }, 300);
  }

  function message(r, b) {
    if (b.errors && b.errors.length) return b.errors.join('\n');
    if (b.error === 'stale_revision') return STALE;
    if (b.field) return 'Invalid ' + b.field;
    return b.error ? b.error.replace(/_/g, ' ') + ' (' + r.status + ')' : 'Error ' + r.status;
  }

  async function save() {
    R.save.disabled = true;
    const r = await putExt(S.kind, S.name, S.draft, hubRev(), false);
    let b = {};
    try { b = await r.json(); } catch (e) { /* not JSON */ }
    if (!r.ok) { S.errors = b.errors && b.errors.length ? b.errors : [message(r, b)]; live(); return; }
    S.list = await getJson('/api/extensions');
    await select(S.kind, S.name, 'Saved · rev ' + short(b.revision));
  }

  function draw() {
    const hubMode = S.mode === 'hub';
    const d = S.detail;
    const tab = (layer, text) => {
      const b = h('button', { type: 'button', disabled: !hubMode && layer === 'hub', onclick: () => { S.layer = layer; draw(); } }, text);
      return attr(b, 'aria-pressed', S.layer === layer);
    };
    const repoSelect = attr(h('select', { onchange: (ev) => { S.repo = ev.target.value; S.saved = ''; draw(); } },
      (S.list.repos || []).map((r) => h('option', { value: r.name, selected: r.name === S.repo }, r.name + (r.error ? ' (' + r.error + ')' : '')))), 'aria-label', 'Repo for the repo layer');
    const bar = h('div', { class: 'flex flex-wrap gap-x-4 gap-y-2 items-center' },
      attr(h('div', { class: 'flex gap-1 items-center', role: 'group' }, tab('hub', 'Hub'), tab('repo', 'Repo:'), repoSelect), 'aria-label', 'Layer'),
      h('p', { class: 'm-0 label' }, hint()));

    const item = (it) => {
      const hubOn = it.hub && it.hub.present;
      const rp = S.repo && it.repos ? it.repos[S.repo] : null;
      const repoOn = rp && rp.present;
      const b = h('button', { type: 'button', class: 'side-item', onclick: () => select(it.kind, it.name, '').catch(fail) },
        h('span', { class: 'side-top' },
          h('span', { class: 'side-name' }, it.name),
          hubMode ? h('span', { class: hubOn ? 'badge-ok' : 'label', title: hubOn ? 'hub layer present' : 'no hub layer' }, hubOn ? 'H' : '·') : null,
          h('span', { class: repoOn ? 'badge-ok' : 'label', title: repoOn ? 'repo layer present' : 'no repo layer' }, repoOn ? 'R' : '·'),
          it.conflict ? h('span', { class: 'badge-err' }, 'conflict') : null));
      return h('li', null, attr(b, 'aria-current', it.kind === S.kind && it.name === S.name));
    };
    const items = S.list.items || [];
    const group = (kind, title) => {
      const list = items.filter((i) => i.kind === kind);
      return [h('h3', { class: 'card-title m-0' }, title + ' (' + list.length + ')'), h('ul', { class: 'list-none m-0 p-0 flex flex-col gap-1' }, list.map(item))];
    };
    const nav = attr(h('nav', { class: 'card flex flex-col gap-2' },
      group('agent', 'Agents'), group('template', 'Templates'),
      h('p', { class: 'm-0 text-xs text-muted' }, (hubMode ? 'H hub · ' : '') + 'R repo · · absent')), 'aria-label', 'Extension files');

    const col = (title, sub, ...kids) => h('section', { class: 'card min-w-0 flex flex-col gap-2' },
      h('h3', { class: 'card-title m-0' }, title), sub ? h('span', { class: 'label' }, sub) : null, kids);
    const pre = (text) => h('pre', { class: 'm-0 overflow-auto max-h-[70vh] text-xs' }, text);

    let hubCol;
    if (S.mode === 'hub') {
      const ta = h('textarea', { rows: 16, spellcheck: false, class: 'w-full', value: S.draft,
        placeholder: S.kind === 'template' ? '## Section heading\nWhat the agent must add…' : 'Extra instruction for this agent…',
        oninput: () => { S.draft = ta.value; S.saved = ''; if (R.save) R.save.disabled = true; R.saved.textContent = ''; schedule(); } });
      attr(ta, 'aria-label', 'Hub layer text');
      hubCol = col('Hub layer · editable', d.hub ? 'rev ' + short(d.hub.revision) : 'absent — type to create', ta);
    } else {
      hubCol = col('Hub layer', 'not used in Mode 1', pre('no hub layer in Mode 1'));
    }
    const rr = (d.repos || []).find((r) => r.name === S.repo);
    const repoCol = col('Repo layer · read-only', (S.repo || '-') + (rr && rr.revision ? ' · rev ' + short(rr.revision) : ''),
      pre(rr && rr.text != null ? rr.text : rr && rr.error ? rr.error : 'absent'),
      h('span', { class: 'label' }, hubMode ? 'edit via commit/PR in the repo — read from base commit' : 'edit in the repo working copy'));
    R = {};
    R.preview = pre('');
    const cols = h('div', { class: 'grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-4' },
      col('Standard · read-only', 'assets/' + d.path.replace(/^\.dtech-aidlc\//, ''), pre(d.standard || '')),
      hubCol, repoCol, col('Resolved brief', 'what claude -p receives', R.preview));

    R.vlist = attr(h('ul', { class: 'm-0 flex flex-col gap-1' }), 'aria-live', 'polite');
    R.saved = h('span', { class: 'label', role: 'status' });
    R.hint = h('p', { class: 'm-0 label' });
    const saveRow = h('div', { class: 'flex flex-wrap gap-2 items-center' });
    if (S.mode === 'hub') {
      R.save = h('button', { type: 'button', class: 'btn-primary', onclick: () => save().catch(fail) }, 'Save hub layer');
      saveRow.appendChild(R.save);
    } else {
      saveRow.appendChild(h('span', { class: 'label' }, 'read-only in Mode 1 — no hub layer to save'));
    }
    saveRow.appendChild(R.saved);
    const audit = hubMode
      ? h('ol', { class: 'm-0 flex flex-col gap-1 text-xs' }, (S.list.audit || []).slice(0, 10).map((a) =>
        h('li', null, a.at + ' · ' + a.layer + '/' + a.kind + '/' + a.name + ' · rev ' + short(a.revision) + ' · ' + a.actor)))
      : h('p', { class: 'm-0 label' }, 'Mode 1 has no hub audit; repo-layer changes are tracked in the repo’s git history.');

    view.replaceChildren(
      h('div', { class: 'flex flex-wrap gap-x-4 gap-y-2 items-center' },
        h('h2', { class: 'm-0 text-base font-semibold tracking-tight' }, 'Extensions'),
        h('span', { class: 'label flex-1' }, 'Markdown layered on top of the standard prompts — never replaces them'),
        hubMode ? h('button', { type: 'button', onclick: wizard }, 'Expand wizard') : h('span', { class: 'label' }, 'read-only in Mode 1')),
      bar,
      h('div', { class: 'flex flex-wrap gap-4 items-start' }, nav,
        h('div', { class: 'flex-1 min-w-0 flex flex-col gap-4' },
          h('div', { class: 'flex flex-wrap gap-2 items-center' },
            h('h3', { class: 'm-0 text-sm font-semibold' }, d.path),
            h('span', { class: 'label' }, d.kind === 'agent' ? 'agent instruction' : 'template section')),
          cols,
          h('div', { class: 'grid grid-cols-1 sm:grid-cols-2 gap-4' },
            h('section', { class: 'card flex flex-col gap-2' }, h('h3', { class: 'card-title m-0' }, 'Validation'), R.vlist, saveRow, R.hint),
            h('section', { class: 'card flex flex-col gap-2' }, h('h3', { class: 'card-title m-0' }, 'Audit'), audit)))));
    live();
  }

  // The Expand wizard (hub only, D8), mirroring /dtech-aidlc-expand. Nothing is sent before the
  // Save click; the repo layer gets a suggestion to copy and commit, never a write.
  const TYPES = [['agent', 'Agent instruction'], ['template', 'Template section'], ['both', 'Both'], ['none', 'None']];
  const EXAMPLES = {
    agent: 'Explain how the design addresses the project\'s accessibility requirements.',
    template: '## Accessibility considerations\nDescribe the accessibility requirements and how the design addresses them.',
  };
  function wizard() {
    const W = { type: 'agent', layer: 'hub', agent: 'dtech-aidlc-designer', template: 'design', details: {}, texts: {} };
    const dlg = h('dialog', { class: 'card' });
    const body = h('div', { class: 'flex flex-col gap-4' });
    const msg = h('p', { class: 'm-0 text-sm err', role: 'alert' });
    const close = () => dlg.close();
    const names = (kind) => (S.list.items || []).filter((i) => i.kind === kind).map((i) => i.name);
    const targets = () => W.type === 'none' ? [] : W.type === 'both' ? [['agent', W.agent], ['template', W.template]] : [[W.type, W[W.type]]];
    const radios = (legend, group, opts, cur, set) => h('fieldset', { class: 'flex flex-wrap gap-2 items-center' },
      h('legend', { class: 'text-xs text-muted' }, legend),
      opts.map(([v, label]) => h('label', { class: 'flex items-center gap-1 text-sm' },
        h('input', { type: 'radio', name: group, value: v, checked: v === cur, onchange: () => { set(v); draw(); } }), label)));
    const pick = (label, kind, cur, set) => h('label', { class: 'field' }, label,
      h('select', { onchange: (ev) => { set(ev.target.value); draw(); } },
        names(kind).map((n) => h('option', { value: n, selected: n === cur }, n))));
    const existing = (d) => {
      if (W.layer === 'hub') return d.hub && d.hub.text != null ? d.hub.text : null;
      const rr = (d.repos || []).find((r) => r.name === S.repo);
      return rr && rr.text != null ? rr.text : null;
    };
    function block(kind, name) {
      const key = kind + '/' + name;
      const d = W.details[key];
      if (!d) {
        getJson('/api/extensions/' + enc(kind) + '/' + enc(name)).then((x) => { W.details[key] = x; draw(); }).catch((e) => { msg.textContent = String(e.message || e); });
        return h('p', { class: 'm-0 label' }, 'Loading ' + key + '…');
      }
      const old = existing(d);
      const tk = W.layer + ':' + key;
      if (W.texts[tk] == null) W.texts[tk] = old != null && old.trim() ? old : EXAMPLES[kind];
      const ta = h('textarea', { rows: 6, spellcheck: false, class: 'w-full', value: W.texts[tk], oninput: () => { W.texts[tk] = ta.value; } });
      attr(ta, 'aria-label', 'Suggested text for ' + d.path);
      const pre = (text) => h('pre', { class: 'm-0 overflow-auto max-h-[70vh] text-xs' }, text);
      return h('section', { class: 'card flex flex-col gap-2' },
        h('h3', { class: 'card-title m-0' }, (W.layer === 'hub' ? 'hub ' : (S.repo || '-') + ':') + d.path),
        h('span', { class: 'label' }, 'Existing content'), pre(old != null ? old : 'absent'),
        h('span', { class: 'label' }, 'Example'), pre(EXAMPLES[kind]),
        h('span', { class: 'label' }, W.layer === 'hub' ? 'New hub layer text' : 'Suggestion'), ta,
        W.layer === 'repo' ? h('div', { class: 'flex flex-wrap gap-2 items-center' },
          h('button', { type: 'button', onclick: () => navigator.clipboard.writeText(ta.value).then(() => { msg.textContent = 'Copied. Commit it at ' + d.path + ' in repo ' + (S.repo || '-') + ' through a PR.'; }, () => { msg.textContent = 'Copy failed; select the text and copy it.'; }) }, 'Copy suggestion'),
          h('code', { class: 'text-xs' }, d.path)) : null);
    }
    function draw() {
      const kids = [radios('Type', 'wiz-type', TYPES, W.type, (v) => { W.type = v; })];
      const foot = h('div', { class: 'flex flex-wrap gap-2 items-center' });
      if (W.type === 'none') {
        kids.push(h('p', { class: 'm-0' }, 'Use the standard workflow. No extension is needed.'));
      } else {
        kids.push(radios('Layer', 'wiz-layer', [['hub', 'Hub'], ['repo', 'Repo: ' + (S.repo || '-')]], W.layer, (v) => { W.layer = v; }));
        const sel = h('div', { class: 'flex flex-wrap gap-4' });
        if (W.type !== 'template') sel.appendChild(pick('Agent', 'agent', W.agent, (v) => { W.agent = v; }));
        if (W.type !== 'agent') sel.appendChild(pick('Stage', 'template', W.template, (v) => { W.template = v; }));
        kids.push(sel, targets().map(([k, n]) => block(k, n)));
        if (W.layer === 'hub') {
          foot.appendChild(h('button', { type: 'button', class: 'btn-primary', onclick: async () => {
            msg.textContent = '';
            for (const [k, n] of targets()) {
              const d = W.details[k + '/' + n];
              if (!d) { msg.textContent = 'Still loading ' + k + '/' + n + '.'; return; }
              const r = await putExt(k, n, W.texts['hub:' + k + '/' + n], d.hub ? d.hub.revision : null, false);
              let b = {};
              try { b = await r.json(); } catch (e) { /* not JSON */ }
              if (!r.ok) { msg.textContent = k + '/' + n + ': ' + message(r, b); return; }
            }
            close();
            S.list = await getJson('/api/extensions');
            await select(S.kind, S.name, 'Saved by the wizard');
          } }, 'Save hub layer'));
        } else {
          foot.appendChild(h('span', { class: 'label' }, 'Repo layer: copy the suggestion and commit it in the repo; Build and later read it from the base commit.'));
        }
      }
      foot.appendChild(h('button', { type: 'button', onclick: close }, 'Close'));
      body.replaceChildren(...kids.flat(), msg, foot);
    }
    dlg.append(h('h2', { class: 'card-title m-0' }, 'Expand wizard'), body);
    dlg.addEventListener('close', () => dlg.remove());
    document.body.appendChild(dlg);
    draw();
    dlg.showModal();
  }

  window.DtechExt = Object.freeze({ render });
  A.onShow((p) => {
    if (!isExt(p)) view.hidden = true;
    else if (p === '/extensions') render('repo');
  });
  getJson('/api/app').then((app) => {
    const a = h('a', { href: app.mode === 'hub' ? '/board/extensions' : '/extensions', class: NAV }, 'Extensions');
    document.querySelector('#topbar nav').appendChild(attr(a, 'aria-current', location.pathname === a.pathname));
  }).catch(() => { /* signed out: app.js shows the sign-in prompt */ });
  if (location.pathname === '/extensions') render('repo');
})();
