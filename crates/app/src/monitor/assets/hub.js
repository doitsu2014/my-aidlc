'use strict';
// Hub mode only: board pages, hub settings groups, the nav Board link, the hub name and
// monitor row links. Every request goes through app.js's shared helper, so the access value
// stays in app.js's closure (no storage, no URL, no log). In repo mode this file does nothing.
// DOM is built with createElement and textContent only: titles, descriptions, notes and
// artifact text are untrusted and are never parsed as HTML.
(function () {
  const A = window.dtechApp;
  if (!A) return;
  const { req, fmt, dur } = A;
  const $ = (id) => document.getElementById(id);
  const STAGES = ['plan', 'design', 'build', 'test', 'deploy', 'maintain'];
  const TOKENS = ['input_tokens', 'output_tokens', 'cache_read_input_tokens', 'cache_creation_input_tokens'];
  const TOKEN_LABELS = ['Input', 'Output', 'Cache read', 'Cache write'];
  const STALE = 'The artifact changed since this page loaded. Reload to review the new revision.';
  const HINT_HELP = 'Optional. The AI picks the affected repos during Design and explains any difference from these hints.';
  const EMPTY_HUB = 'This hub has no repos. Add a repo in Settings → Repos before Design.';
  const enc = encodeURIComponent;
  let hub = null; // {root, name, description} from /api/app
  let registry = []; // /api/settings/registry rows, for the Repo selector labels

  // Element builder: props are DOM properties (never HTML), on* are listeners, kids are nodes or text.
  function h(tag, props, ...kids) {
    const x = document.createElement(tag);
    for (const [k, v] of Object.entries(props || {})) {
      if (k === 'class') x.className = v;
      else if (k.startsWith('on')) x.addEventListener(k.slice(2), v);
      else x[k] = v;
    }
    for (const c of kids.flat(Infinity)) {
      if (c == null || c === false) continue;
      x.appendChild(c instanceof Node ? c : document.createTextNode(String(c)));
    }
    return x;
  }
  const send = (method, path, body) =>
    req(path, { method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  async function getJson(path) {
    const r = await req(path);
    if (!r.ok) throw new Error((await problem(r)) + ' (' + path.split('?')[0] + ')');
    return r.json();
  }
  // A readable message for a failed response: the field name or the error code.
  async function problem(r) {
    let b = {};
    try { b = await r.json(); } catch (e) { /* not JSON */ }
    if (b.error === 'stale_revision') return STALE;
    if (b.error === 'gh_failed' && b.message) return 'gh: ' + b.message;
    if (b.field) return 'Invalid ' + b.field;
    return b.error ? b.error.replace(/_/g, ' ') + ' (' + r.status + ')' : 'Error ' + r.status;
  }
  // In-app navigation keeps the URL fragment; app.js's popstate handler redraws the view.
  function go(path) {
    history.pushState(null, '', path + location.hash);
    dispatchEvent(new PopStateEvent('popstate'));
  }
  const link = (path, text) => h('a', {
    href: path,
    onclick: (ev) => { ev.preventDefault(); ev.stopPropagation(); go(path); },
  }, text);
  const button = (text, onclick, primary) => h('button', { type: 'button', class: primary ? 'btn-primary' : '', onclick }, text);
  const card = (title, ...kids) => h('section', { class: 'card flex flex-col gap-4 min-w-0' }, h('h2', { class: 'card-title m-0' }, title), kids);
  const repoName = (r) => typeof r === 'string' ? r : (r && r.name) || '';
  const reposText = (rs) => !rs || rs.length === 0 ? 'waiting for Design'
    : repoName(rs[0]) + (rs.length > 1 ? ' +' + (rs.length - 1) : '');
  const short = (rev) => rev ? String(rev).replace(/^fnv1a64:/, '').slice(0, 10) : '-';
  // P2d R7: a hub with no repos cannot pass Design; say so where tasks and intents are made.
  function repoBanner(repos) {
    if (repos.length > 0) return null;
    return h('div', { role: 'status', class: 'callout card flex flex-wrap gap-2 items-center' },
      EMPTY_HUB, ' ', h('a', { href: '/settings#hub-repos' }, 'Open Settings → Repos'));
  }
  const viaLabel = (v) => v === 'agent-review' ? 'delegated' : v === 'ask' ? 'cli (ask)' : v || '';

  const view = $('view-board');
  // ext.js (the Extensions view) reuses these instead of a second copy (P2d D8).
  window.DtechHub = Object.freeze({ h, getJson, problem, send, modal });
  function page(title, actions, ...kids) {
    const msg = h('p', { class: 'm-0 text-sm text-muted', role: 'status' });
    view.replaceChildren(
      h('div', { class: 'flex flex-wrap gap-x-4 gap-y-2 items-center' },
        h('h2', { class: 'm-0 text-base font-semibold tracking-tight flex-1' }, title), actions),
      msg, ...h('div', null, kids).childNodes);
    return msg;
  }
  const failed = (e) => page('Board', null, h('p', { class: 'm-0 err' }, String(e.message || e)));

  // A native <dialog> form. onSubmit returns an error text, or nothing to close.
  function modal(title, fields, submitText, onSubmit) {
    const msg = h('p', { class: 'm-0 text-sm err', role: 'alert' });
    const d = h('dialog', { class: 'card' });
    const form = h('form', { class: 'flex flex-col gap-4' },
      h('h2', { class: 'card-title m-0' }, title), fields, msg,
      h('div', { class: 'flex gap-2' }, button('Cancel', () => d.close()), h('button', { type: 'submit', class: 'btn-primary' }, submitText)));
    form.addEventListener('submit', async (ev) => {
      ev.preventDefault();
      const err = await onSubmit();
      if (err) msg.textContent = err; else d.close();
    });
    d.appendChild(form);
    d.addEventListener('close', () => d.remove());
    document.body.appendChild(d);
    d.showModal();
  }
  // Multi-select repo hints from the hub repos.json, as checkbox chips.
  function hintPicker(repos, picked) {
    const boxes = repos.map((r) => h('input', { type: 'checkbox', value: r.name, checked: picked.includes(r.name) }));
    const box = h('fieldset', { class: 'flex flex-wrap gap-2 items-center' },
      h('legend', { class: 'text-xs text-muted' }, 'Repo hints · optional'),
      repos.length ? repos.map((r, i) => h('label', { class: 'flex items-center gap-1 text-sm', title: r.description || '' }, boxes[i], r.name))
        : h('span', { class: 'label' }, 'No repos yet. Add them in Settings, Repos.'),
      h('p', { class: 'm-0 text-xs text-muted w-full' }, HINT_HELP));
    return { box, value: () => boxes.filter((b) => b.checked).map((b) => b.value) };
  }
  const field = (label, input) => h('label', { class: 'field' }, label, input);

  // Usage tiles: the sum of /api/usage rows (no new stored data). null stays unknown.
  async function usageTotals(ids) {
    const tot = { turns: 0, sessions: 0, partial: false };
    for (const k of TOKENS) tot[k] = null;
    for (const id of ids) {
      const r = await req('/api/usage?root=' + enc(hub.root) + '&trace=' + enc(id));
      if (!r.ok) { tot.partial = true; continue; }
      for (const u of (await r.json()).usage || []) {
        for (const k of TOKENS) if (u[k] != null) tot[k] = (tot[k] || 0) + Number(u[k]);
        tot.turns += u.turns || 0;
        tot.sessions += u.sessions || 0;
        if (u.status !== 'available') tot.partial = true;
      }
    }
    return tot;
  }
  function usageTiles(tot) {
    return h('div', { class: 'grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-4' },
      TOKENS.map((k, i) => h('div', { class: 'card tile' },
        h('span', { class: 'tile-label' }, TOKEN_LABELS[i] + ' tokens'),
        h('strong', { class: 'tile-num' }, tot[k] == null ? 'unknown' : Number(tot[k]).toLocaleString('en-US') + (tot.partial ? ' *' : '')))),
      h('p', { class: 'm-0 text-xs text-muted' }, tot.sessions + ' sessions, ' + tot.turns + ' turns' + (tot.partial ? '. * some turns unknown; sum of known turns' : '')));
  }

  // --- /board: New / Active / Done ---
  async function boardPage() {
    const at = location.pathname;
    const [tasks, rs] = await Promise.all([getJson('/api/tasks'), getJson('/api/settings/repos')]);
    const taskCard = (t) => h('div', { class: 'card flex flex-col gap-1' },
      h('span', { class: 'text-xs text-muted' }, t.id),
      link('/board/task/' + enc(t.id), t.title),
      h('span', { class: 'label' }, (t.intents || []).length + ' intents' + ((t.repo_hints || []).length ? ' · hints: ' + t.repo_hints.join(', ') : '')));
    const cols = ['New', 'Active', 'Done'].map((s) => {
      const list = tasks.filter((t) => t.status === s);
      return h('section', { class: 'card flex-1 min-w-0 flex flex-col gap-2' },
        h('h3', { class: 'card-title m-0' }, s + ' (' + list.length + ')'), list.map(taskCard));
    });
    const banners = tasks.filter((t) => t.suggest_done).map((t) => h('div', { class: 'card flex flex-wrap gap-x-4 gap-y-2 items-center' },
      h('span', { class: 'flex-1' }, t.id + ' ' + t.title + ': All intents finished Maintain — Mark Done?'),
      button('Confirm', () => markDone(t.id, boardPage), true)));
    if (location.pathname !== at) return;
    page('Board · ' + hub.name, button('+ New task', () => newTask(rs.repos || []), true),
      repoBanner(rs.repos || []), banners, h('div', { class: 'flex flex-wrap gap-4' }, cols));
  }
  async function markDone(id, then) {
    const r = await send('POST', '/api/tasks/' + enc(id) + '/done', {});
    if (!r.ok) { alertMsg(await problem(r)); return; }
    then().catch(failed);
  }
  const alertMsg = (text) => { const m = view.querySelector('[role=status]'); if (m) m.textContent = text; };
  function newTask(repos) {
    const title = h('input', { required: true, maxLength: 200 });
    const description = h('textarea', { rows: 3 });
    const hints = hintPicker(repos, []);
    modal('New task', [repoBanner(repos), field('Title', title), field('Description', description), hints.box], 'Create', async () => {
      if (!title.value.trim()) return 'Title is required.';
      const r = await send('POST', '/api/tasks', { title: title.value.trim(), description: description.value, repo_hints: hints.value() });
      if (!r.ok) return problem(r);
      const t = await r.json();
      go('/board/task/' + enc(t.id));
    });
  }

  // --- /board/task/<id>: intents, usage, Add intent ---
  async function taskPage(id) {
    const at = location.pathname; // a later navigation wins over this slower load
    const [t, rs] = await Promise.all([getJson('/api/tasks/' + enc(id)), getJson('/api/settings/repos')]);
    const repos = rs.repos || [];
    const names = new Set(repos.map((r) => r.name));
    const hints = (t.repo_hints || []).map((n) => names.has(n) ? n : n + ' (removed)');
    const done = t.status === 'Done';
    const rows = (t.intents_detail || []).map((i) => h('tr', null,
      h('td', null, link('/board/intent/' + enc(i.id), i.id)), h('td', null, i.title || ''),
      h('td', null, i.stage || ''), h('td', null, i.status || ''), h('td', null, reposText(i.repos))));
    const table = h('div', { class: 'overflow-x-auto' }, h('table', { class: 'w-full border-collapse' },
      h('thead', null, h('tr', null, ['Intent', 'Title', 'Stage', 'Status', 'Repos'].map((c) => h('th', null, c)))),
      h('tbody', null, rows.length ? rows : h('tr', null, h('td', { colSpan: 5, class: 'label' }, 'No intents yet.')))));
    const actions = h('div', { class: 'flex gap-2' },
      link('/board', '← Board'),
      done ? null : button('+ Add intent', () => addIntent(t, repos), true),
      done ? null : button(t.suggest_done ? 'Mark Done? Confirm' : 'Mark Done', () => {
        if (t.suggest_done || confirm('Mark ' + t.id + ' Done? Done is final.')) markDone(t.id, () => taskPage(id));
      }));
    const usage = card('Usage', h('p', { class: 'm-0 label' }, 'Loading usage…'));
    if (location.pathname !== at) return;
    page(t.id + ' · ' + t.title, actions, repoBanner(repos),
      h('div', { class: 'card flex flex-col gap-1' },
        h('span', null, 'Status: ' + t.status),
        h('span', { class: 'label' }, 'Repo hints: ' + (hints.length ? hints.join(', ') : 'none')),
        t.description ? h('p', { class: 'm-0' }, t.description) : null),
      card('Intents', table), usage);
    const tot = await usageTotals((t.intents_detail || []).map((i) => i.id));
    usage.replaceChildren(h('h2', { class: 'card-title m-0' }, 'Usage'), usageTiles(tot));
  }
  function addIntent(t, repos) {
    const title = h('input', { required: true, maxLength: 200 });
    const hints = hintPicker(repos, t.repo_hints || []);
    modal('Add intent', [repoBanner(repos), field('Intent title', title), hints.box], 'Add intent', async () => {
      if (!title.value.trim()) return 'Title is required.';
      const r = await send('POST', '/api/tasks/' + enc(t.id) + '/intents', { title: title.value.trim(), repo_hints: hints.value() });
      if (!r.ok) return problem(r);
      taskPage(t.id).catch(failed);
    });
  }

  // --- /board/intent/<id>: 6 stages, Stages | Telemetry, audit timeline, Approval ---
  async function intentPage(id) {
    const at = location.pathname;
    const s = await getJson('/api/intents/' + enc(id));
    const rows = s.stages || [];
    const viewer = h('section', { class: 'card flex flex-col gap-2 min-w-0', hidden: true });
    async function showArtifact(stage) {
      const a = await getJson('/api/intents/' + enc(id) + '/artifacts/' + enc(stage));
      viewer.replaceChildren(h('h2', { class: 'card-title m-0' }, a.stage + ' · ' + a.path + ' · revision ' + short(a.revision)),
        h('pre', { class: 'm-0 overflow-auto max-h-[70vh] text-sm' }, a.text == null ? '(no artifact yet)' : a.text));
      viewer.hidden = false;
    }
    const col = (r) => h('div', { class: 'card flex-1 min-w-0 flex flex-col gap-1' },
      h('h3', { class: 'card-title m-0' }, r.stage + (r.stage === s.stage ? ' · current' : '')),
      h('span', null, h('span', { class: r.status === 'approved' || r.status === 'skipped' ? 'badge-ok' : r.status === 'ready' ? 'font-semibold' : 'label' }, r.status)),
      h('span', { class: 'label' }, 'Policy: ' + (r.policy || 'none')),
      h('span', { class: 'label', title: r.revision || '' }, 'Revision: ' + short(r.revision)),
      r.artifact && r.artifact !== '-' ? button('View artifact', () => showArtifact(r.stage).catch(failed)) : h('span', { class: 'label' }, 'No artifact'),
      r.note ? h('span', { class: 'text-xs text-muted' }, r.note) : null,
      extBadges(id, r));
    const cur = rows.find((r) => r.stage === s.stage);
    const running = s.runner && s.runner.state === 'running';
    const needsHuman = !running && cur && cur.status === 'ready' && cur.policy === 'human';
    const timeline = h('ol', { class: 'list-none m-0 p-0 flex flex-col gap-1' },
      (s.history || []).slice().reverse().map((e) => h('li', { class: 'text-sm' },
        [fmt(e.at), e.action, e.stage, viaLabel(e.via), e.by, e.revision ? 'revision ' + short(e.revision) : '', e.reason || e.note || '']
          .filter(Boolean).join(' · '))));
    const stagesTab = h('div', { class: 'flex flex-col gap-6' },
      s.extension_error ? h('div', { role: 'alert', class: 'callout card err' }, 'Extensions: ' + s.extension_error) : null,
      runnerPanel(s),
      needsHuman ? approval(id, cur) : null,
      affectedPanel(s.repos || []),
      h('div', { class: 'flex flex-wrap gap-4' }, rows.map(col)),
      viewer,
      card('Audit timeline', timeline.childNodes.length ? timeline : h('p', { class: 'm-0 label' }, 'No decisions yet.')));
    const telemetryTab = h('div', { class: 'flex flex-col gap-6', hidden: true });
    const tabs = h('div', { class: 'flex gap-1', role: 'group', ariaLabel: 'Intent view' });
    const tab = (name, panel) => {
      const b = button(name, () => {
        for (const x of tabs.children) x.setAttribute('aria-pressed', String(x === b));
        stagesTab.hidden = panel !== stagesTab;
        telemetryTab.hidden = panel !== telemetryTab;
        if (panel === telemetryTab) telemetry(id, telemetryTab).catch(failed);
      });
      b.setAttribute('aria-pressed', String(panel === stagesTab));
      return b;
    };
    tabs.append(tab('Stages', stagesTab), tab('Telemetry', telemetryTab));
    const info = [s.task ? link('/board/task/' + enc(s.task), 'Task ' + s.task) : null,
      h('span', { class: 'label' }, 'Repo hints: ' + ((s.repo_hints || []).join(', ') || 'none')),
      h('span', { class: 'label' }, 'Repos: ' + reposText(s.repos))];
    if (location.pathname !== at) return;
    page(s.id + ' · ' + (s.title || ''), h('div', { class: 'flex gap-2 items-center' }, link('/board', '← Board'), tabs),
      h('div', { class: 'flex flex-wrap gap-x-4 gap-y-2 items-center' }, info),
      stagesTab, telemetryTab);
  }
  // P2d R21: per-stage `ext: hub · <rev>` / `ext: repo · <rev>` badges from the recorded
  // revisions; a click opens that stage's resolved brief. `ext_stale` gets its own note.
  function extBadges(id, r) {
    const x = r.extensions || {};
    const open = () => extDialog(id, r.stage).catch(failed);
    const badge = (layer, label) => x[layer] ? h('button', { type: 'button', class: 'text-xs', title: x[layer], onclick: open }, label + short(x[layer])) : null;
    if (!x.hub && !x.repo && !r.ext_stale) return null;
    return h('div', { class: 'flex flex-wrap gap-2 items-center' }, badge('hub', 'ext: hub · '), badge('repo', 'ext: repo · '),
      r.ext_stale ? h('span', { class: 'text-xs err' }, 'Extensions changed since this stage reported; refresh the brief and report again.') : null);
  }
  async function extDialog(id, stage) {
    const b = await getJson('/api/intents/' + enc(id) + '/extensions/' + enc(stage));
    const d = h('dialog', { class: 'card' });
    const errs = b.errors || [];
    d.append(h('div', { class: 'flex flex-col gap-2' },
      h('h2', { class: 'card-title m-0' }, stage + ' · resolved brief'),
      b.changed ? h('p', { class: 'm-0 err' }, 'changed since this stage ran') : null,
      errs.length ? h('ul', { class: 'm-0' }, errs.map((e) => h('li', { class: 'err' }, e))) : null,
      h('pre', { class: 'm-0 overflow-auto max-h-[70vh] text-xs' }, (b.current && b.current.preview) || '(no preview)'),
      h('div', { class: 'flex gap-2' }, button('Close', () => d.close()))));
    d.addEventListener('close', () => d.remove());
    document.body.appendChild(d);
    d.showModal();
  }
  // The runner: state and log tail; Retry only when blocked, Run only when not managed and open.
  function runnerPanel(s) {
    const msg = h('p', { class: 'm-0 text-sm', role: 'alert' });
    const post = async (verb) => {
      const r = await send('POST', '/api/intents/' + enc(s.id) + verb, {});
      if (!r.ok) { msg.textContent = await problem(r); return; }
      intentPage(s.id).catch(failed);
    };
    const run = s.runner;
    if (!run) {
      if (s.stage === 'done' || s.stage === 'closed') return null;
      return card('Runner', h('p', { class: 'm-0 label' }, 'Not run by the runner. Run queues it at stage ' + s.stage + '; sessions run claude -p and cost tokens.'),
        h('div', { class: 'flex gap-2' }, button('Run', () => post('/run'), true)), msg);
    }
    const back = run.reason && run.reason.includes('dtech-aidlc back');
    return card('Runner',
      h('div', { class: 'flex flex-wrap gap-x-4 gap-y-1' },
        h('span', { class: run.state === 'blocked' ? 'err font-semibold' : 'font-semibold' }, run.state),
        h('span', { class: 'label' }, 'Stage: ' + run.stage),
        h('span', { class: 'label' }, 'PID: ' + (run.pid == null ? '-' : run.pid)),
        h('span', { class: 'label' }, 'Elapsed: ' + (run.elapsed_ms == null ? '-' : dur(run.elapsed_ms))),
        h('span', { class: 'label' }, 'Retries: ' + run.retries)),
      aiLines(run),
      run.reason && !back ? h('p', { class: 'm-0 text-sm' }, 'Reason: ' + run.reason) : null,
      back ? h('div', { class: 'flex flex-col gap-1' }, h('span', { class: 'text-sm' }, 'Reason (copy the command to a terminal):'),
        h('code', { class: 'text-sm select-all' }, run.reason)) : null,
      run.log_tail ? h('pre', { class: 'm-0 overflow-auto max-h-64 text-xs' }, run.log_tail) : null,
      run.state === 'blocked' ? h('div', { class: 'flex gap-2' }, button('Retry', () => post('/retry'), true)) : null,
      msg);
  }
  // The AI profile and concrete model each stage ran with (runner.json `ai`), current stage first.
  function aiLines(run) {
    const ai = run.ai || {};
    const line = (stage) => 'AI profile ' + ai[stage].profile + ' · model ' + ai[stage].model + ' (' + ai[stage].model_source + ')';
    const earlier = STAGES.filter((st) => st !== run.stage && ai[st]);
    return h('div', { class: 'flex flex-col gap-1' },
      ai[run.stage] ? h('span', { class: 'text-sm' }, line(run.stage)) : null,
      earlier.map((st) => h('span', { class: 'label' }, st + ': ' + line(st))));
  }
  // Affected repos: chosen at Design, frozen when Design is approved.
  function affectedPanel(repos) {
    if (!repos.length) return card('Affected repos', h('p', { class: 'm-0 label' }, 'Affected repos: chosen at Design'));
    const rows = repos.map((r) => h('tr', null,
      [r.name, r.why || '', r.deploy_order == null ? '' : r.deploy_order, r.branch || '', r.pr || '—', r.ci || '—'].map((v) => h('td', null, v))));
    return card('Affected repos', h('div', { class: 'overflow-x-auto' }, h('table', { class: 'w-full border-collapse' },
      h('thead', null, h('tr', null, ['Repo', 'Why', 'Deploy order', 'Branch', 'PR', 'CI'].map((c) => h('th', null, c)))),
      h('tbody', null, rows))));
  }
  // Approve / Reject for a ready stage with policy human. Posts the revision this page showed.
  function approval(id, row) {
    const reason = h('textarea', { rows: 3, maxLength: 2000, placeholder: 'Reason (required to reject)' });
    const msg = h('p', { class: 'm-0 text-sm', role: 'alert' });
    const decide = async (decision) => {
      const text = reason.value.trim();
      if (decision === 'reject' && !text) { msg.textContent = 'A reason is required to reject.'; return; }
      const r = await send('POST', '/api/intents/' + enc(id) + '/gate', { stage: row.stage, decision, revision: row.revision, reason: text || null });
      if (!r.ok) { msg.textContent = await problem(r); return; }
      intentPage(id).catch(failed);
    };
    const ok = Boolean(row.revision);
    const approve = button('Approve', () => decide('approve'), true);
    const reject = button('Reject', () => decide('reject'));
    approve.disabled = reject.disabled = !ok;
    return card('Approval',
      h('p', { class: 'm-0' }, 'Stage ' + row.stage + ' waits for a human decision (gate policy human).'),
      h('p', { class: 'm-0 label', title: row.revision || '' }, ok ? 'Deciding on revision ' + short(row.revision) : 'No reported revision yet.'),
      field('Reason', reason), h('div', { class: 'flex gap-2' }, approve, reject), msg);
  }
  async function telemetry(id, panel) {
    const q = '?root=' + enc(hub.root) + '&trace=' + enc(id);
    const [ev, tot] = await Promise.all([getJson('/api/events' + q), usageTotals([id])]);
    const rows = (ev.events || []).slice().reverse().map((e) => h('tr', { class: e.outcome === 'error' ? 'has-error' : '' },
      [fmt(e.ts), e.event, e.stage, e.agent, e.model, viaLabel(e.via), e.outcome].map((v) => h('td', null, v == null ? '' : v)),
      h('td', { class: 'num' }, dur(e.ms))));
    panel.replaceChildren(card('Usage', usageTiles(tot)),
      card('Events', h('div', { class: 'overflow-auto max-h-[70vh]' }, h('table', { class: 'w-full border-collapse' },
        h('thead', null, h('tr', null, ['Time', 'Event', 'Stage', 'Agent', 'Model', 'Via', 'Outcome', 'ms'].map((c) => h('th', null, c)))),
        h('tbody', null, rows)))));
  }

  // --- Settings: General, Repos, Workflow, GitHub ---
  async function settings() {
    for (const s of ['hub-general', 'hub-repos', 'hub-workflow', 'hub-github', 'hub-ai', 'hub-agents']) $(s).hidden = false;
    try {
      const [g, rs, w] = await Promise.all([getJson('/api/settings/general'), getJson('/api/settings/repos'), getJson('/api/settings/workflow')]);
      general(g);
      reposGroup(rs.repos || []);
      workflow(w);
    } catch (e) { $('hub-general').replaceChildren(h('p', { class: 'm-0 err' }, String(e.message || e))); }
    try { githubGroup(await getJson('/api/settings/github')); } catch (e) { $('hub-github').replaceChildren(h('p', { class: 'm-0 err' }, String(e.message || e))); }
    try { aiGroup(await getJson('/api/settings/ai')); } catch (e) { $('hub-ai').replaceChildren(h('p', { class: 'm-0 err' }, String(e.message || e))); }
    try { agentsGroup(await getJson('/api/settings/agents')); } catch (e) { $('hub-agents').replaceChildren(h('p', { class: 'm-0 err' }, String(e.message || e))); }
  }
  function group(id, title, ...kids) {
    const msg = h('p', { class: 'm-0 text-sm text-muted', role: 'status' });
    $(id).replaceChildren(h('h2', { class: 'card-title m-0' }, title), ...h('div', null, kids).childNodes, msg);
    return msg;
  }
  function general(g) {
    const name = h('input', { value: g.name || '', maxLength: 80 });
    const description = h('input', { value: g.description || '', maxLength: 500 });
    const msg = group('hub-general', 'General', h('div', { class: 'flex flex-wrap gap-x-4 gap-y-3 items-end' },
      field('Hub name', name), h('label', { class: 'field grow' }, 'Description', description),
      button('Save', async () => {
        const r = await send('PUT', '/api/settings/general', { name: name.value, description: description.value });
        if (!r.ok) { msg.textContent = await problem(r); return; }
        const v = await r.json();
        hub.name = v.name;
        hub.description = v.description;
        msg.textContent = 'Saved.';
        brand();
        loadRegistry();
      })));
  }
  function reposGroup(repos) {
    const form = h('div', { class: 'flex flex-wrap gap-x-4 gap-y-3 items-end' });
    let msg;
    const put = async (body) => {
      const r = await send('PUT', '/api/settings/repos', body);
      if (!r.ok) { msg.textContent = await problem(r); return false; }
      reposGroup((await r.json()).repos || []);
      return true;
    };
    function edit(cur) {
      const inp = (k, v) => h('input', { value: v || '' });
      const f = { name: inp('name', cur && cur.name), github: inp('github', cur && cur.github), path: inp('path', cur && cur.path),
        default_branch: inp('default_branch', cur && cur.default_branch), description: inp('description', cur && cur.description) };
      f.github.placeholder = 'owner/repo';
      f.path.placeholder = 'optional, absolute';
      f.default_branch.placeholder = 'optional';
      const repo = () => ({ name: f.name.value.trim(), github: f.github.value.trim(), path: f.path.value.trim() || null,
        default_branch: f.default_branch.value.trim() || null, description: f.description.value.trim() });
      form.replaceChildren(field('Name', f.name), field('GitHub', f.github), field('Path', f.path),
        field('Default branch', f.default_branch), h('label', { class: 'field grow' }, 'Description', f.description),
        button(cur ? 'Save repo' : 'Add repo', () => put(cur ? { edit: { name: cur.name, repo: repo() } } : { add: repo() }), true),
        cur ? button('Cancel', () => edit(null)) : '');
    }
    const check = async (name) => {
      msg.textContent = 'Checking ' + name + '…';
      const r = await send('POST', '/api/settings/repos/check', { name });
      if (!r.ok) { msg.textContent = await problem(r); return; }
      reposGroup((await r.json()).repos || []);
    };
    const rows = repos.map((r) => h('tr', null,
      [r.name, r.github, r.path || '', r.default_branch || '', r.description || 'add a description', r.access || 'not-checked'].map((v) => h('td', null, v)),
      h('td', null, button('Edit', () => edit(r)), ' ', button('Check access', () => check(r.name)), ' ',
        button('Delete', () => { if (confirm('Delete repo ' + r.name + '?')) put({ delete: r.name }); }))));
    msg = group('hub-repos', 'Repos',
      h('div', { class: 'overflow-x-auto' }, h('table', { class: 'w-full border-collapse' },
        h('thead', null, h('tr', null, ['Name', 'GitHub', 'Path', 'Default branch', 'Description', 'Access', 'Action'].map((c) => h('th', null, c)))),
        h('tbody', null, rows.length ? rows : h('tr', null, h('td', { colSpan: 7, class: 'label' }, 'No repos yet.'))))),
      h('p', { class: 'm-0 text-xs text-muted' }, 'Access is not-checked until you press Check access, which asks gh for your permission on the repo (push, read-only or not-found). Saving a path checks it locally: the folder must be a clone whose origin is this GitHub repo.'),
      form);
    edit(null);
  }
  function workflow(w) {
    const sel = {};
    for (const s of STAGES) {
      sel[s] = h('select', null, ['delegated', 'human'].map((p) => h('option', { value: p, selected: w.gates && w.gates[s] === p }, p)));
    }
    const maxp = h('input', { type: 'number', min: 1, max: 16, value: w.max_parallel });
    const timeout = h('input', { value: w.stage_timeout || '' });
    const msg = group('hub-workflow', 'Workflow',
      h('ul', { class: 'm-0 text-sm text-muted' },
        h('li', null, 'human = the loop stops at this stage and a person approves on the board or CLI (agent review is refused).'),
        h('li', null, 'delegated = the loop\'s agent review decides (board approval is refused).'),
        h('li', null, 'Changes apply only to stages that have not started.')),
      h('div', { class: 'flex flex-wrap gap-x-4 gap-y-3 items-end' }, STAGES.map((s) => field(s, sel[s]))),
      h('div', { class: 'flex flex-wrap gap-x-4 gap-y-3 items-end' }, field('Max parallel', maxp), field('Stage timeout', timeout),
        button('Save', async () => {
          const gates = {};
          for (const s of STAGES) gates[s] = sel[s].value;
          const r = await send('PUT', '/api/settings/workflow', { gates, max_parallel: Number(maxp.value), stage_timeout: timeout.value.trim() });
          msg.textContent = r.ok ? 'Saved. Stages that already started keep their policy.' : await problem(r);
        })),
      h('p', { class: 'm-0 text-xs text-muted' }, 'Max parallel and stage timeout are stored now and used by the runner later.'));
  }

  // GitHub auth: method A (the machine gh accounts) or B (the hub's fine-grained PAT in the keychain).
  // The PAT's JSON field name in the GitHub routes; the board access value never appears in hub.js.
  const PAT_FIELD = 'token';
  const PAT_CHECKLIST = 'Fine-grained PAT, only the hub repos: Contents RW, Pull requests RW, Metadata R, Checks R, Actions R';
  function githubGroup(st) {
    let msg;
    const put = async (body) => {
      const r = await send('PUT', '/api/settings/github', body);
      if (!r.ok) { msg.textContent = await problem(r); return false; }
      githubGroup(await r.json());
      return true;
    };
    const method = h('select', { onchange: () => put({ method: method.value }) },
      ['A', 'B'].map((m) => h('option', { value: m, selected: st.method === m }, m === 'A' ? 'A: gh login on this machine' : 'B: hub PAT (fine-grained)')));
    const kcLine = st.keychain === 'fake (test)' ? h('p', { class: 'm-0 err' }, 'keychain: fake (test)') : h('p', { class: 'm-0 label' }, 'keychain: ' + st.keychain);
    const body = st.method === 'B' ? githubB(st.b || {}, put, () => msg) : githubA(st.a || {}, put);
    msg = group('hub-github', 'GitHub', h('div', { class: 'flex gap-2 items-end' }, field('Auth method', method)), kcLine, body);
  }
  function githubA(a, put) {
    const rows = (a.accounts || []).map((x) => h('tr', null,
      h('td', null, x.login + (x.active ? ' (active)' : '')),
      h('td', null, x.active ? '' : button('Switch', () => put({ switch: x.login })), ' ',
        button('Sign out', () => { if (confirm('Sign out ' + x.login + ' from gh on this machine?')) put({ logout: x.login }); }))));
    return h('div', { class: 'flex flex-col gap-2' },
      h('p', { class: 'm-0' }, a.gh === 'missing' ? 'gh: missing. Install the GitHub CLI (gh 2.40 or later).' : a.logged_in ? 'gh: signed in' : 'gh: not signed in'),
      rows.length ? h('div', { class: 'overflow-x-auto' }, h('table', { class: 'w-full border-collapse' },
        h('thead', null, h('tr', null, ['Account', 'Action'].map((c) => h('th', null, c)))), h('tbody', null, rows))) : null,
      signIn(),
      h('p', { class: 'm-0 text-xs text-muted' }, 'Sign in: run dtech-aidlc-app github login in a terminal'));
  }
  // Device-code Sign in: gh prints a code; the person opens the link and types it. Polls every 2 s.
  function signIn() {
    const box = h('div', { class: 'flex flex-col gap-2' });
    const L = '/api/settings/github/login';
    let timer = null;
    const show = (v) => {
      if (v.state === 'waiting') {
        box.replaceChildren(
          h('p', { class: 'm-0' }, 'Open the link and enter this code:'),
          h('code', { class: 'text-2xl font-mono select-all' }, v.code),
          h('a', { href: v.url, target: '_blank', rel: 'noopener' }, v.url),
          h('div', { class: 'flex gap-2' }, button('Cancel', async () => { clearTimeout(timer); await send('DELETE', L); start(); })));
        timer = setTimeout(poll, 2000);
      } else if (v.state === 'done') {
        getJson('/api/settings/github').then(githubGroup).catch(failed);
      } else {
        box.replaceChildren(v.state === 'error' ? h('p', { class: 'm-0 err' }, 'Sign in failed: ' + v.message) : '', start(true));
      }
    };
    const poll = async () => { try { show(await getJson(L)); } catch (e) { box.replaceChildren(h('p', { class: 'm-0 err' }, String(e.message || e))); } };
    function start(only) {
      const b = button('Sign in', async () => {
        const r = await send('POST', L, {});
        if (r.status === 409 || r.ok) { show(r.ok ? await r.json() : Object.assign(await r.json(), { state: 'waiting' })); return; }
        box.replaceChildren(h('p', { class: 'm-0 err' }, await problem(r)), start(true));
      }, true);
      if (only) return b;
      box.replaceChildren(b);
      return b;
    }
    poll();
    return box;
  }
  function githubB(b, put, msg) {
    const tok = h('input', { type: 'password', autocomplete: 'new-password', placeholder: b.set ? b.last4 + ' (paste a new PAT to replace)' : 'github_pat_…' });
    const test = async (body) => {
      msg().textContent = 'Testing…';
      const r = await send('POST', '/api/settings/github/test', body);
      if (!r.ok) { msg().textContent = await problem(r); return; }
      const v = await r.json();
      if (body[PAT_FIELD]) msg().textContent = 'PAT works for ' + v.login + (v.expires_at ? ', expires ' + v.expires_at : '') + '. Not saved yet.';
      else githubGroup(await getJson('/api/settings/github'));
    };
    const save = async () => {
      if (!tok.value) { msg().textContent = 'Paste a PAT first.'; return; }
      const v = tok.value;
      tok.value = '';
      await put({ [PAT_FIELD]: v });
    };
    const expiry = b.expires_at ? 'Expiry: ' + b.expires_at + ' (' + b.expires_in_days + ' days)' : 'Expiry: unknown (GitHub sent no expiry)';
    return h('div', { class: 'flex flex-col gap-2' },
      h('p', { class: 'm-0' }, b.set ? 'Token: ' + b.last4 + (b.login ? ' · login ' + b.login : ' · not tested') : 'Token: not set'),
      b.set ? h('p', { class: 'm-0 label' }, expiry) : null,
      b.warn ? h('p', { class: 'm-0 err' }, 'The PAT expires in ' + b.expires_in_days + ' days; replace it soon.') : null,
      h('div', { class: 'flex flex-wrap gap-2 items-end' }, field('Token', tok),
        button('Test', () => tok.value ? test({ [PAT_FIELD]: tok.value }) : test({})),
        button(b.set ? 'Replace' : 'Save', save, true),
        b.set ? button('Remove', () => { if (confirm('Remove the hub PAT from the keychain?')) put({ remove_token: true }); }) : null),
      h('p', { class: 'm-0 text-xs text-muted' }, PAT_CHECKLIST));
  }

  // --- Settings -> AI: profiles, keys (write-only), Test, env preview ---
  const ALIASES = ['opus', 'sonnet', 'haiku', 'fable'];
  const KEY_WARN = 'Use a key made only for this hub; agents can read their own environment.';
  function aiGroup(st) {
    let msg;
    const put = async (body) => {
      const r = await send('PUT', '/api/settings/ai', body);
      if (!r.ok) { msg.textContent = await problem(r); return false; }
      aiGroup(await r.json());
      return true;
    };
    const test = async (name) => {
      msg.textContent = 'Testing ' + name + ' (one small request per model)…';
      const r = await send('POST', '/api/settings/ai/test', { profile: name });
      if (!r.ok) {
        let b = {};
        try { b = await r.json(); } catch (e) { /* not JSON */ }
        msg.textContent = b.message || 'Test failed (' + r.status + ')';
        return;
      }
      aiGroup(await getJson('/api/settings/ai'));
    };
    const lastTest = (t) => !t ? 'never' : (t.results || []).map((p) => p.model + ' ' + p.status + ' ' + p.ms + ' ms').join(', ') + ' · ' + fmt(t.at);
    const rows = (st.profiles || []).map((p) => h('tr', null,
      h('td', null, p.name + (p.name === st.active ? ' (active)' : '')),
      h('td', null, p.kind), h('td', null, p.base_url || ''),
      h('td', null, p.kind === 'machine' ? 'Claude Code login' : p.key || 'not set'),
      h('td', null, lastTest(p.last_test)),
      h('td', null, p.name === st.active ? '' : button('Set active', () => put({ active: p.name })), ' ',
        button('Edit', () => profileDialog(p, put)), ' ', button('Test', () => test(p.name)), ' ',
        p.name === st.active ? '' : button('Delete', () => { if (confirm('Delete AI profile ' + p.name + '?')) put({ delete: p.name }); }))));
    const preview = st.env_preview
      ? h('pre', { class: 'm-0 text-xs' }, st.env_preview.map((kv) => kv[0] + '=' + kv[1]).join('\n') || '(no ANTHROPIC_* variables)')
      : h('p', { class: 'm-0 text-sm err' }, st.env_error || '');
    msg = group('hub-ai', 'AI',
      st.keychain === 'fake (test)' ? h('p', { class: 'm-0 err' }, 'keychain: fake (test)') : h('p', { class: 'm-0 label' }, 'keychain: ' + st.keychain),
      st.warn_machine_unverified ? h('p', { class: 'm-0 err' }, 'Claude Code login on this machine is not verified; run Test') : null,
      h('div', { class: 'overflow-x-auto' }, h('table', { class: 'w-full border-collapse' },
        h('thead', null, h('tr', null, ['Profile', 'Kind', 'Endpoint', 'Key', 'Last Test', 'Action'].map((c) => h('th', null, c)))),
        h('tbody', null, rows))),
      h('div', { class: 'flex gap-2' }, button('Add profile', () => profileDialog(null, put))),
      h('h3', { class: 'm-0 text-sm font-semibold' }, 'Session env of the active profile (secrets masked)'), preview);
  }
  // Add/Edit a profile: fields per kind, the alias table, default model, and a write-only key.
  function profileDialog(cur, put) {
    const inp = (v, ph) => h('input', { value: v || '', placeholder: ph || '' });
    const name = inp(cur && cur.name);
    name.disabled = Boolean(cur);
    const kind = h('select', null, ['machine', 'apikey', 'endpoint'].map((k) => h('option', { value: k, selected: cur && cur.kind === k }, k)));
    const url = inp(cur && cur.base_url, 'gateway URL, https or localhost');
    const auth = h('select', null, ['bearer', 'apikey'].map((k) => h('option', { value: k, selected: cur && cur.auth === k }, k)));
    const models = {};
    for (const a of ALIASES) models[a] = inp(cur && cur.models && cur.models[a], 'model id (optional)');
    const def = inp(cur && cur.default_model, 'alias or model id (optional)');
    const key = h('input', { type: 'password', autocomplete: 'new-password', placeholder: cur && cur.key ? cur.key + ' (leave empty to keep)' : 'key' });
    const epOnly = h('div', { class: 'flex flex-col gap-2' }, field('Base URL', url), field('Auth', auth));
    const keyBox = h('div', { class: 'flex flex-col gap-1' }, field('Key', key), h('p', { class: 'm-0 text-xs err' }, KEY_WARN));
    const sync = () => { epOnly.hidden = kind.value !== 'endpoint'; keyBox.hidden = kind.value === 'machine'; };
    kind.addEventListener('change', sync);
    sync();
    const table = h('table', { class: 'w-full border-collapse' },
      h('thead', null, h('tr', null, ['Alias', 'Model id'].map((c) => h('th', null, c)))),
      h('tbody', null, ALIASES.map((a) => h('tr', null, h('td', null, a), h('td', null, models[a])))));
    modal(cur ? 'Edit AI profile ' + cur.name : 'Add AI profile', [field('Name', name), field('Kind', kind), epOnly, table, field('Default model', def), keyBox],
      'Save', async () => {
        const p = { name: name.value.trim(), kind: kind.value };
        if (kind.value === 'endpoint') { p.base_url = url.value.trim(); p.auth = auth.value; }
        const m = {};
        for (const a of ALIASES) if (models[a].value.trim()) m[a] = models[a].value.trim();
        if (Object.keys(m).length) p.models = m;
        if (def.value.trim()) p.default_model = def.value.trim();
        const r = await send('PUT', '/api/settings/ai', { profile: p });
        if (!r.ok) return problem(r);
        if (key.value && kind.value !== 'machine') {
          const k = await send('PUT', '/api/settings/ai', { key: { profile: p.name, value: key.value } });
          key.value = '';
          if (!k.ok) return problem(k);
          aiGroup(await k.json());
        } else aiGroup(await r.json());
        return null;
      });
  }
  // --- Settings -> Agents: read-only, the model each agent resolves to under the active profile ---
  function agentsGroup(v) {
    const rows = (v.agents || []).map((a) => h('tr', null,
      [a.agent, a.stage, a.model, a.resolved + ' (' + a.resolved_source + ')'].map((x) => h('td', null, x))));
    group('hub-agents', 'Agents',
      h('p', { class: 'm-0 label' }, 'Active AI profile: ' + v.profile + '. Edit models with dtech-aidlc config.'),
      h('div', { class: 'overflow-x-auto' }, h('table', { class: 'w-full border-collapse' },
        h('thead', null, h('tr', null, ['Agent', 'Stage', 'Model', 'Resolved model'].map((c) => h('th', null, c)))),
        h('tbody', null, rows))));
  }

  // --- Nav, title, Repo selector, monitor links ---
  function brand() {
    document.title = hub.name + ' · dtech-aidlc';
    const h1 = document.querySelector('#topbar h1');
    if (h1 && h1.lastChild && h1.lastChild.nodeType === Node.TEXT_NODE) h1.lastChild.textContent = hub.name;
    if (h1) h1.title = hub.description || '';
  }
  // app.js rebuilds the Repo options every refresh; relabel hubs with their names.
  function relabel() {
    for (const o of $('repo').options) {
      const r = registry.find((x) => x.name === o.value && x.kind === 'hub');
      if (!r || !r.hub_name) continue;
      const text = r.hub_name + (r.status === 'missing' ? ' (missing)' : '');
      if (o.textContent !== text) o.textContent = text;
      o.title = r.description || '';
    }
  }
  async function loadRegistry() {
    try { registry = (await getJson('/api/settings/registry')).roots || []; } catch (e) { return; }
    relabel();
  }
  // Monitor intents rows of this hub link to their board page.
  function linkRows() {
    const tb = $('intents').tBodies[0];
    const all = $('repo').value === '';
    for (const tr of tb.rows) {
      const idCell = tr.cells[all ? 1 : 0];
      const repo = all ? tr.cells[0].textContent : $('repo').value;
      const id = idCell ? idCell.textContent : '';
      if (repo !== hub.root || !id || id.startsWith('(') || idCell.firstElementChild) continue;
      idCell.replaceChildren(link('/board/intent/' + enc(id), id));
    }
  }

  function route(p) {
    const board = p.startsWith('/board') && p !== '/board/extensions';
    view.hidden = !board;
    if (p === '/settings') settings();
    if (p === '/board/extensions' && window.DtechExt) window.DtechExt.render('hub');
    if (!board) return;
    const m = p.match(/^\/board(?:\/(task|intent)\/([^/]+))?$/);
    if (!m) { failed('Not found'); return; }
    const id = m[2] ? decodeURIComponent(m[2]) : '';
    (m[1] === 'task' ? taskPage(id) : m[1] === 'intent' ? intentPage(id) : boardPage()).catch(failed);
  }

  async function start() {
    let app;
    try {
      const r = await req('/api/app');
      if (!r.ok) return;
      app = await r.json();
    } catch (e) { return; }
    if (app.mode === 'hub') {
      hub = app.hub;
      const nav = document.querySelector('#topbar nav');
      nav.insertBefore(h('a', { href: '/board', class: 'px-3 py-1 rounded-lg hover:bg-surface-2 aria-[current=true]:bg-surface-2' }, 'Board'), nav.firstChild);
      brand();
      new MutationObserver(relabel).observe($('repo'), { childList: true });
      new MutationObserver(linkRows).observe($('intents'), { childList: true });
      loadRegistry();
      linkRows();
      A.onShow(route);
      route(location.pathname);
      for (const a of nav.children) a.setAttribute('aria-current', String(a.pathname === (location.pathname.startsWith('/board') && location.pathname !== '/board/extensions' ? '/board' : location.pathname)));
    }
  }
  start();
})();
