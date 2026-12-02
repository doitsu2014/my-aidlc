'use strict';
// Read-only view of .dtech-aidlc/telemetry. The token comes from the URL fragment.
// No HTML string parsing anywhere: the page runs under Trusted Types 'none'.
(function () {
  const token = new URLSearchParams(location.hash.slice(1)).get('token') || '';
  const $ = (id) => document.getElementById(id);
  const STAGES = ['plan', 'design', 'build', 'test', 'deploy', 'maintain'];
  const TEXT_FIELDS = ['event', 'trace_id', 'span_id', 'stage', 'agent', 'model', 'via', 'origin', 'outcome', 'session_id'];
  let events = [];
  let usage = new Map(); // owner -> /api/usage row; empty when the fetch failed

  // One time format for the whole page: YYYY-MM-DD HH:MM:SS, browser local time.
  const pad = (n) => String(n).padStart(2, '0');
  function fmt(ts) {
    const d = new Date(ts);
    if (isNaN(d)) return '';
    return d.getFullYear() + '-' + pad(d.getMonth() + 1) + '-' + pad(d.getDate()) + ' ' +
      pad(d.getHours()) + ':' + pad(d.getMinutes()) + ':' + pad(d.getSeconds());
  }
  function dur(ms) {
    if (ms == null) return '';
    if (ms < 1000) return ms + ' ms';
    const s = Math.floor(ms / 1000);
    if (s < 60) return s + ' s';
    if (s < 3600) return Math.floor(s / 60) + ' m ' + (s % 60) + ' s';
    return Math.floor(s / 3600) + ' h ' + Math.floor((s % 3600) / 60) + ' m';
  }
  const off = -new Date().getTimezoneOffset();
  $('tz').textContent = 'Times: local, UTC' + (off < 0 ? '-' : '+') +
    pad(Math.floor(Math.abs(off) / 60)) + ':' + pad(Math.abs(off) % 60);

  function el(tag, text, cls) {
    const x = document.createElement(tag);
    if (text != null) x.textContent = String(text);
    if (cls) x.className = cls;
    return x;
  }
  const num = (v) => el('td', v, 'num');
  // null is unknown, not zero.
  const tok = (v) => el('td', v == null ? 'unknown' : Number(v).toLocaleString('en-US'), v == null ? 'num label' : 'num');
  const TOKENS = ['input_tokens', 'output_tokens', 'cache_read_input_tokens', 'cache_creation_input_tokens'];
  // Four token cells for one owner. A partial owner adds only its known turns: mark it.
  function usageCells(u) {
    return TOKENS.map((k) => {
      const td = tok(u ? u[k] : null);
      if (u && u.status === 'partial' && u[k] != null) {
        td.textContent += ' *';
        td.title = 'some turns unknown; sum of known turns';
      }
      return td;
    });
  }
  const errors = (n) => n > 0 ? el('td', '! ' + n + (n === 1 ? ' error' : ' errors'), 'num err') : num(0);
  // Cells are values (empty when missing) or ready <td> elements.
  function row(tbody, cells, cls) {
    const tr = el('tr', null, cls);
    for (const c of cells) tr.appendChild(c instanceof Node ? c : el('td', c));
    tbody.appendChild(tr);
  }
  // A fresh tbody swapped in at once keeps the scroll position across refreshes.
  function fill(table, build) {
    const tb = document.createElement('tbody');
    build(tb);
    table.replaceChild(tb, table.tBodies[0]);
    return tb;
  }
  function clear(el) { while (el.firstChild) el.removeChild(el.firstChild); }

  function options(sel, values) {
    const keep = sel.value;
    while (sel.options.length > 1) sel.remove(1);
    for (const v of values) sel.add(new Option(v, v));
    sel.value = values.includes(keep) ? keep : '';
  }
  const unique = (key) => [...new Set(events.map((e) => e[key]).filter(Boolean))];

  // Stage position of one intent, from its events only (spec Rules).
  function progress(list) {
    let cur = -1;
    for (const e of list) cur = Math.max(cur, STAGES.indexOf(e.stage));
    const okAt = (name) => list.some((e) => e.event === name && e.outcome === 'ok' && e.stage === STAGES[cur]);
    const curDone = cur >= 0 && (okAt('gate.approved') || okAt('stage.skipped'));
    const closed = list.some((e) => e.event === 'intent.closed' && e.outcome === 'ok');
    const ol = el('ol', null, 'stages');
    STAGES.forEach((s, i) => {
      const li = el('li', null, i < cur || (i === cur && curDone) ? 'done' : i === cur ? 'current' : 'todo');
      li.title = s;
      ol.appendChild(li);
    });
    let label = cur < 0 ? '' : curDone && cur === STAGES.length - 1 ? 'done 6/6' : STAGES[cur] + ' ' + (cur + 1) + '/6';
    if (closed) label += (label ? ', ' : '') + 'closed';
    const td = el('td');
    td.appendChild(ol);
    td.appendChild(el('span', label, 'label'));
    return td;
  }

  function filters() {
    return {
      trace: $('trace').value, outcome: $('f-outcome').value, event: $('f-event').value,
      agent: $('f-agent').value, text: $('f-text').value.toLowerCase(),
    };
  }
  function matches(e, f) {
    if (f.trace && e.trace_id !== f.trace) return false;
    if (f.outcome && e.outcome !== f.outcome) return false;
    if (f.event && e.event !== f.event) return false;
    if (f.agent && e.agent !== f.agent) return false;
    return !f.text || TEXT_FIELDS.map((k) => e[k] == null ? '' : String(e[k])).join(' ').toLowerCase().includes(f.text);
  }

  function render() {
    const f = filters();
    const isErr = (e) => e.outcome === 'error';

    // Tiles and the agents table count workflow operations; session snapshots have their own card.
    const ops = events.filter((e) => e.event !== 'session.usage');
    const nErr = ops.filter(isErr).length;
    $('s-total').textContent = ops.length;
    $('s-errors').textContent = nErr;
    $('s-rate').textContent = (ops.length ? (nErr / ops.length) * 100 : 0).toFixed(1) + '%';

    const byTrace = new Map();
    for (const e of events) {
      if (!e.trace_id) continue;
      if (!byTrace.has(e.trace_id)) byTrace.set(e.trace_id, []);
      byTrace.get(e.trace_id).push(e);
    }
    fill($('intents'), (tb) => {
      for (const [id, list] of byTrace) {
        const n = list.filter(isErr).length;
        row(tb, [id, progress(list), fmt(list[list.length - 1].ts), num(list.length), errors(n), ...usageCells(usage.get(id))], n > 0 ? 'has-error' : '');
      }
      // Turns that name no single intent follow the intents.
      for (const owner of ['(unattributed)', '(shared)']) {
        if (usage.has(owner)) row(tb, [owner, '', '', '', '', ...usageCells(usage.get(owner))]);
      }
    });

    const byAgent = new Map();
    for (const e of ops) {
      const key = (e.agent || '') + '\n' + (e.model || '');
      const a = byAgent.get(key) || { stage: e.agent ? e.stage : null, agent: e.agent || '(no agent)', model: e.model, n: 0, err: 0, ms: 0 };
      a.n++;
      if (isErr(e)) a.err++;
      a.ms += e.ms || 0;
      byAgent.set(key, a);
    }
    const order = (a) => a.stage ? STAGES.indexOf(a.stage) : STAGES.length;
    const agents = [...byAgent.values()].sort((a, b) => order(a) - order(b) || String(a.model || '').localeCompare(String(b.model || '')));
    fill($('agents'), (tb) => {
      for (const a of agents) row(tb, [a.stage, a.agent, a.model, num(a.n), num(a.err), num(a.ms)]);
    });

    // Snapshots replace each other: keep the newest per session (file order breaks ties).
    const bySession = new Map();
    for (const e of events) {
      if (e.event !== 'session.usage' || !e.session_id) continue;
      const old = bySession.get(e.session_id);
      // A bad ts never pins a stale row: !(a < b) lets the later file row win.
      if (!old || !(Date.parse(e.ts) < Date.parse(old.ts))) bySession.set(e.session_id, e);
    }
    $('sessions').hidden = bySession.size === 0;
    fill($('sessions').querySelector('table'), (tb) => {
      const t = (x) => Date.parse(x.ts) || 0;
      const list = [...bySession.values()].sort((a, b) => t(b) - t(a));
      for (const s of list) {
        const ok = s.usage_status === 'available';
        const sid = String(s.session_id);
        const id = el('td', sid.slice(0, 8));
        id.title = sid;
        row(tb, [id, fmt(s.ts), s.checkpoint, ok ? s.usage_status : el('td', s.usage_status + ' (' + s.usage_reason + ')', 'err'),
          num(s.usage_record_count), tok(s.input_tokens), tok(s.output_tokens),
          tok(s.cache_read_input_tokens), tok(s.cache_creation_input_tokens)], ok ? '' : 'has-error');
      }
    });

    const tl = $('timeline');
    const ol = tl.querySelector('ol');
    clear(ol);
    tl.hidden = !f.trace;
    if (f.trace) {
      // Stable sort: ties keep file order.
      const steps = (byTrace.get(f.trace) || []).slice().sort((a, b) => Date.parse(a.ts) - Date.parse(b.ts));
      const runs = [];
      for (const e of steps) {
        const last = runs[runs.length - 1];
        if (last && last.span === e.span_id) last.list.push(e);
        else runs.push({ span: e.span_id, list: [e] });
      }
      let prev = null;
      const li = (cls, parts) => {
        const x = el('li', null, cls);
        for (const p of parts) x.appendChild(p instanceof Node ? p : el('span', p));
        ol.appendChild(x);
      };
      for (const r of runs) {
        const t0 = Date.parse(r.list[0].ts);
        li('span', [r.span || '(no stage)', 'start ' + fmt(t0), 'length ' + dur(Date.parse(r.list[r.list.length - 1].ts) - t0)]);
        for (const e of r.list) {
          const t = Date.parse(e.ts);
          li('step' + (isErr(e) ? ' has-error' : ''), [fmt(t), prev == null ? '' : '+' + dur(t - prev), e.event, e.agent, e.model, e.via,
            isErr(e) ? el('span', '! error', 'err') : e.outcome, dur(e.ms)]);
          prev = t;
        }
      }
    }

    const shown = fill($('events').querySelector('table'), (tb) => {
      for (const e of events.filter((x) => matches(x, f)).reverse()) {
        row(tb, [fmt(e.ts), e.event, e.trace_id, e.stage, e.agent, e.model, e.via,
          isErr(e) ? el('td', '! error', 'err') : e.outcome, el('td', dur(e.ms), 'num')], isErr(e) ? 'has-error' : '');
      }
    }).rows.length;
    $('count').textContent = 'Showing ' + shown + ' of ' + events.length + ' events';
  }

  async function load(force) {
    if (force !== true && !$('auto').checked) return;
    let data;
    try {
      const res = await fetch('/api/events?limit=1000', { headers: { Authorization: 'Bearer ' + token }, cache: 'no-store' });
      if (!res.ok) { $('msg').textContent = 'Error ' + res.status; return; }
      data = await res.json();
    } catch (e) { $('msg').textContent = 'Monitor not reachable'; return; }
    events = data.events || [];
    // A failed usage fetch leaves the events working; the token cells then say unknown.
    usage = new Map();
    try {
      const ur = await fetch('/api/usage', { headers: { Authorization: 'Bearer ' + token }, cache: 'no-store' });
      if (ur.ok) for (const u of (await ur.json()).usage || []) usage.set(u.owner, u);
    } catch (e) { /* keep the empty map */ }
    options($('trace'), unique('trace_id'));
    options($('f-event'), unique('event').sort());
    options($('f-agent'), unique('agent').sort((a, b) => STAGES.indexOf(events.find((e) => e.agent === a).stage) - STAGES.indexOf(events.find((e) => e.agent === b).stage)));
    $('msg').textContent = 'Updated ' + fmt(Date.now()) + (events.length === 1000 ? ' (latest 1000 only)' : '');
    render();
  }

  for (const id of ['trace', 'f-outcome', 'f-event', 'f-agent']) $(id).addEventListener('change', render);
  $('f-text').addEventListener('input', render);
  $('f-clear').addEventListener('click', () => {
    for (const id of ['trace', 'f-outcome', 'f-event', 'f-agent', 'f-text']) $(id).value = '';
    render();
  });
  $('refresh').addEventListener('click', () => load(true));
  load(true);
  setInterval(load, 5000);
})();
