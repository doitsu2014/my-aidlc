'use strict';
// Telemetry of every registered repo, plus the Access and Registry settings.
// The token comes from the URL fragment and lives only in a variable (no storage).
// No HTML string parsing anywhere: the page runs under Trusted Types 'none'.
(function () {
  let token = new URLSearchParams(location.hash.slice(1)).get('token') || '';
  const $ = (id) => document.getElementById(id);
  const SIGNIN = 'Token changed or missing. Open the link printed by dtech-aidlc-app serve, or run dtech-aidlc-app token show.';
  const NOREPOS = 'No repos registered. Run dtech-aidlc install in a repo.';
  function auth() { return { Authorization: 'Bearer ' + token }; }
  // Every fetch goes through here: bearer header, no cache, and the sign-in message on a 401.
  async function req(path, init) {
    const opts = Object.assign({ cache: 'no-store' }, init);
    opts.headers = Object.assign(auth(), opts.headers);
    const res = await fetch(path, opts);
    if (res.status === 401) $('msg').textContent = SIGNIN;
    return res;
  }
  const PUT = (body) => ({ method: 'PUT', headers: { 'Content-Type': 'application/json' }, body });
  const STAGES = ['plan', 'design', 'build', 'test', 'deploy', 'maintain'];
  const TEXT_FIELDS = ['event', 'trace_id', 'span_id', 'stage', 'agent', 'model', 'via', 'origin', 'outcome', 'session_id'];
  const DAY = 86400000;
  const LIMIT = 5000;
  let range = 30; // days; 0 is All
  let metric = 'ms'; // 'ms' or 'tokens'
  let group = 'agent'; // 'agent' or 'stage'
  const charts = {};
  let events = [];
  let usage = new Map(); // owner (repo/owner under All repos) -> /api/usage row; empty when the fetch failed
  let repo = ''; // '' is All repos
  let registry = []; // /api/settings/registry roots
  // Intents are keyed by repo/id under All repos, so the same id in two repos stays apart.
  const key = (e) => repo === '' ? e.repo + '/' + e.trace_id : e.trace_id;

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
    return tr;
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
  function progress(list, tag) {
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
    const td = el(tag || 'td');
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
    if (f.trace && (!e.trace_id || key(e) !== f.trace)) return false;
    if (f.outcome && e.outcome !== f.outcome) return false;
    if (f.event && e.event !== f.event) return false;
    if (f.agent && e.agent !== f.agent) return false;
    return !f.text || TEXT_FIELDS.map((k) => e[k] == null ? '' : String(e[k])).join(' ').toLowerCase().includes(f.text);
  }

  const isErr = (e) => e.outcome === 'error';
  const full = (n) => Number(n).toLocaleString('en-US');
  const compact = (n) => new Intl.NumberFormat('en-US', { notation: 'compact', maximumFractionDigits: 1 }).format(n);
  const tsOf = (e) => Date.parse(e.ts);
  const sum = (list, f) => list.reduce((a, e) => a + f(e), 0);
  // Colours live in tailwind.css; the page only reads them.
  const css = (name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  const series = (i) => css('--series-' + (i + 1));
  function rgba(hex, a) {
    const n = parseInt(hex.slice(1), 16);
    return 'rgba(' + ((n >> 16) & 255) + ',' + ((n >> 8) & 255) + ',' + (n & 255) + ',' + a + ')';
  }
  const agentOrder = () => unique('agent').sort((a, b) =>
    STAGES.indexOf(events.find((e) => e.agent === a).stage) - STAGES.indexOf(events.find((e) => e.agent === b).stage));

  // Current period and the equal period before it; All has no previous period and no filter.
  function periods() {
    if (!range) return { cur: null, prev: null };
    const now = Date.now(), D = range * DAY;
    return { cur: [now - D, now + 1], prev: [now - 2 * D, now - D] };
  }
  const pick = (list, p) => !p ? list : list.filter((e) => { const t = tsOf(e); return t >= p[0] && t < p[1]; });

  // A snapshot holds a running total per session. Amount per snapshot = rise over the previous known one.
  // A snapshot with an unknown count adds nothing.
  function tokenDeltas() {
    const by = new Map();
    for (const e of events) {
      if (e.event !== 'session.usage' || !e.session_id || e.input_tokens == null || e.output_tokens == null) continue;
      if (!by.has(e.session_id)) by.set(e.session_id, []);
      by.get(e.session_id).push(e);
    }
    const out = [];
    for (const [session, list] of by) {
      list.sort((a, b) => (tsOf(a) || 0) - (tsOf(b) || 0));
      let prev = 0;
      for (const e of list) {
        const total = Number(e.input_tokens) + Number(e.output_tokens);
        out.push({ ts: e.ts, session, v: Math.max(0, total - prev) });
        prev = total;
      }
    }
    return out;
  }

  function buckets(lo, hi, hourly) {
    const out = [], d = new Date(lo);
    if (hourly) d.setMinutes(0, 0, 0); else d.setHours(0, 0, 0, 0);
    while (d.getTime() <= hi) {
      out.push(d.getTime());
      if (hourly) d.setHours(d.getHours() + 1); else d.setDate(d.getDate() + 1);
    }
    return out;
  }
  // Index of the last bucket that starts at or before t; -1 when none (or t is not a time).
  function slot(starts, t) {
    let lo = 0, hi = starts.length - 1, r = -1;
    while (lo <= hi) {
      const m = (lo + hi) >> 1;
      if (starts[m] <= t) { r = m; lo = m + 1; } else hi = m - 1;
    }
    return r;
  }
  const label = (t, hourly) => {
    const d = new Date(t);
    return hourly ? pad(d.getHours()) + ':00' : pad(d.getMonth() + 1) + '-' + pad(d.getDate());
  };

  // Chart.js objects are made once and updated without animation.
  const glow = {
    id: 'glow',
    beforeDatasetDraw(c, a) {
      const col = c.data.datasets[a.index].borderColor;
      c.ctx.save();
      c.ctx.shadowBlur = 8;
      c.ctx.shadowColor = typeof col === 'string' && col[0] === '#' ? rgba(col, 0.5) : 'transparent';
    },
    afterDatasetDraw(c) { c.ctx.restore(); },
  };
  const area = (a0, a1) => (c) => {
    const ch = c.chart, ar = ch.chartArea, col = c.dataset.borderColor;
    if (!ar || typeof col !== 'string') return 'transparent';
    const g = ch.ctx.createLinearGradient(0, ar.top, 0, ar.bottom);
    g.addColorStop(0, rgba(col, a0));
    g.addColorStop(1, rgba(col, a1));
    return g;
  };
  function spark(id) {
    return new Chart($(id), {
      type: 'line',
      data: { labels: [], datasets: [{ data: [], fill: true, tension: 0.35, borderWidth: 2, pointRadius: 0, backgroundColor: area(0.4, 0.02) }] },
      options: {
        responsive: true, maintainAspectRatio: false, animation: false, events: [],
        plugins: { legend: { display: false }, tooltip: { enabled: false } },
        scales: { x: { display: false }, y: { display: false, beginAtZero: true } },
      },
      plugins: [glow],
    });
  }
  function makeCharts() {
    if (!window.Chart || charts.main) return;
    for (const k of ['sessions', 'ms', 'tokens', 'errors']) charts[k] = spark('spark-' + k);
    charts.main = new Chart($('chart'), {
      type: 'line',
      data: { labels: [], datasets: [] },
      options: {
        responsive: true, maintainAspectRatio: false, animation: false,
        interaction: { mode: 'index', intersect: false },
        plugins: {
          legend: { position: 'top', labels: { usePointStyle: true, boxWidth: 8 } },
          tooltip: {
            mode: 'index', intersect: false, borderWidth: 1,
            callbacks: { label: (c) => c.dataset.label + ': ' + (metric === 'ms' ? dur(Math.round(c.parsed.y)) : full(Math.round(c.parsed.y))) },
          },
        },
        scales: {
          x: { grid: { display: false }, ticks: { maxTicksLimit: 10, maxRotation: 0 } },
          y: { stacked: true, beginAtZero: true, grid: {}, ticks: { callback: (v) => metric === 'ms' ? dur(Math.round(v)) : compact(v) } },
        },
      },
      plugins: [glow],
    });
  }

  function chg(k, curV, prevV, invert) {
    let text = '–', cls = 'chg';
    if (prevV != null) {
      if (prevV === 0 && curV > 0) { text = 'new'; cls += invert ? ' chg-down' : ' chg-up'; }
      else if (prevV > 0) {
        const p = ((curV - prevV) / prevV) * 100;
        text = (p >= 0 ? '▲ +' : '▼ ') + Math.round(p) + '%';
        if (p !== 0) cls += (p > 0) !== invert ? ' chg-up' : ' chg-down';
      }
    }
    $('chg-' + k).textContent = text;
    $('chg-' + k).className = cls;
  }

  function draw(P, curOps, curUsage, curDeltas, totalsCur, totalsPrev) {
    const now = Date.now();
    const stamped = [...curOps, ...curUsage].map(tsOf).filter((t) => !isNaN(t));
    let starts = [], hourly = false;
    if (stamped.length) {
      const min = stamped.reduce((a, b) => Math.min(a, b)), max = stamped.reduce((a, b) => Math.max(a, b));
      hourly = max - min <= 2 * DAY;
      starts = hourly || !range ? buckets(min, max, hourly) : buckets(now - range * DAY, now, false);
    }
    $('chart-empty').hidden = stamped.length > 0 || !!curOps.length || !!curUsage.length;
    $('chart-empty').textContent = $('chart-empty').hidden ? '' : 'No events in this range. Pick All.';
    const labels = starts.map((t) => label(t, hourly));
    const zeros = () => starts.map(() => 0);
    const per = { ms: zeros(), errors: zeros(), tokens: zeros() };
    const seen = starts.map(() => new Set());
    for (const e of curOps) {
      const i = slot(starts, tsOf(e));
      if (i < 0) continue;
      per.ms[i] += e.ms || 0;
      if (isErr(e)) per.errors[i]++;
    }
    for (const e of curUsage) { const i = slot(starts, tsOf(e)); if (i >= 0 && e.session_id) seen[i].add(e.session_id); }
    for (const d of curDeltas) { const i = slot(starts, tsOf(d)); if (i >= 0) per.tokens[i] += d.v; }

    const C = { fg: css('--color-fg'), muted: css('--color-muted'), line: css('--color-line'), surface: css('--color-surface-2') };

    // Tiles (numbers first, so they show even without Chart.js).
    $('val-sessions').textContent = totalsCur.sessions;
    $('val-ms').textContent = dur(totalsCur.ms) || '0 ms';
    $('val-ms').title = $('tile-ms').title = full(totalsCur.ms) + ' ms';
    $('val-tokens').textContent = compact(totalsCur.tokens);
    $('val-tokens').title = $('tile-tokens').title = full(totalsCur.tokens);
    $('val-errors').textContent = totalsCur.errors;
    const pv = totalsPrev;
    chg('sessions', totalsCur.sessions, pv && pv.sessions, false);
    chg('ms', totalsCur.ms, pv && pv.ms, false);
    chg('tokens', totalsCur.tokens, pv && pv.tokens, false);
    chg('errors', totalsCur.errors, pv && pv.errors, true);

    if (!window.Chart) return;
    makeCharts();
    const sparkData = { sessions: seen.map((s) => s.size), ms: per.ms, tokens: per.tokens, errors: per.errors };
    const sparkCol = { sessions: '--series-2', ms: '--series-1', tokens: '--series-3', errors: '--color-bad' };
    for (const k of Object.keys(sparkData)) {
      const c = charts[k];
      c.data.labels = labels;
      c.data.datasets[0].data = sparkData[k];
      c.data.datasets[0].borderColor = css(sparkCol[k]);
      c.update('none');
    }

    // Main chart: one stacked series per agent or stage (time) or per session (tokens). Up to `top` own
    // colours by fixed index, the rest fold into grey Other.
    const top = metric === 'tokens' ? 7 : 8;
    const sets = new Map();
    const add = (si, name, i, v) => {
      if (i < 0) return;
      if (!sets.has(si)) sets.set(si, { name, data: zeros() });
      sets.get(si).data[i] += v;
    };
    if (metric === 'ms') {
      const names = group === 'stage' ? STAGES : agentOrder();
      for (const e of curOps) {
        const k = names.indexOf(group === 'stage' ? e.stage : e.agent);
        const si = k >= 0 && k < top ? k : top;
        add(si, si < top ? names[si] : 'Other', slot(starts, tsOf(e)), e.ms || 0);
      }
    } else {
      const tot = new Map();
      for (const d of curDeltas) tot.set(d.session, (tot.get(d.session) || 0) + d.v);
      const rank = [...tot.keys()].sort((a, b) => tot.get(b) - tot.get(a));
      for (const d of curDeltas) {
        const k = rank.indexOf(d.session);
        const si = k < top ? k : top;
        add(si, si < top ? String(d.session).slice(0, 8) : 'Other', slot(starts, tsOf(d)), d.v);
      }
    }
    const grey = css('--series-other');
    const main = charts.main;
    main.data.labels = labels;
    main.data.datasets = [...sets.entries()].sort((a, b) => a[0] - b[0]).map(([si, s]) => {
      const col = si < top ? series(si) : grey;
      return {
        label: s.name, data: s.data, borderColor: col, backgroundColor: area(0.55, 0.08), fill: 'stack', tension: 0.35,
        borderWidth: 2, pointRadius: 0, pointHoverRadius: 4, pointHoverBackgroundColor: col,
        pointHoverBorderColor: C.surface, pointHoverBorderWidth: 2,
      };
    });
    const o = main.options;
    o.plugins.legend.display = main.data.datasets.length >= 2;
    o.plugins.legend.labels.color = C.fg;
    o.plugins.tooltip.backgroundColor = C.surface;
    o.plugins.tooltip.titleColor = C.fg;
    o.plugins.tooltip.bodyColor = C.fg;
    o.plugins.tooltip.borderColor = C.line;
    o.scales.x.ticks.color = C.muted;
    o.scales.y.ticks.color = C.muted;
    o.scales.y.grid.color = C.line;
    $('chart').setAttribute('aria-label', 'Stacked area chart of ' +
      (metric === 'ms' ? 'agent time by ' + group : 'tokens by session') + ' per ' + (hourly ? 'hour' : 'day'));
    main.update('none');
  }

  function render() {
    const f = filters();
    const P = periods();

    // Tiles and the agents table count workflow operations; session snapshots have their own card.
    const ops = events.filter((e) => e.event !== 'session.usage');
    const usageEvents = events.filter((e) => e.event === 'session.usage');
    const deltas = tokenDeltas();
    const curOps = pick(ops, P.cur), curUsage = pick(usageEvents, P.cur), curDeltas = pick(deltas, P.cur);
    const totals = (p) => {
      const o = pick(ops, p);
      return {
        sessions: new Set(pick(usageEvents, p).map((e) => e.session_id).filter(Boolean)).size,
        ms: sum(o, (e) => e.ms || 0), errors: o.filter(isErr).length, tokens: sum(pick(deltas, p), (d) => d.v),
      };
    };

    const byTrace = new Map();
    for (const e of events) {
      if (!e.trace_id) continue;
      if (!byTrace.has(key(e))) byTrace.set(key(e), []);
      byTrace.get(key(e)).push(e);
    }

    // The Repo column shows only under All repos.
    $('intents-repo').hidden = repo !== '';
    $('events-repo').hidden = repo !== '';
    const all = repo === '';

    fill($('intents'), (tb) => {
      for (const [id, list] of byTrace) {
        const r = pick(list, P.cur);
        if (!r.length) continue;
        const n = r.filter(isErr).length;
        const lead = all ? [list[0].repo, list[0].trace_id] : [id];
        const tr = row(tb, [...lead, progress(list), fmt(r[r.length - 1].ts), num(r.length), errors(n), ...usageCells(usage.get(id))], n > 0 ? 'has-error' : '');
        tr.addEventListener('click', () => { $('trace').value = id; render(); });
      }
      // Turns that name no single intent follow the intents, one row per repo.
      for (const owner of ['(unattributed)', '(shared)']) {
        for (const u of usage.values()) {
          if (u.owner === owner) row(tb, [...(all ? [u.repo] : []), owner, '', '', '', '', ...usageCells(u)]);
        }
      }
    });

    const byAgent = new Map();
    for (const e of curOps) {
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

    // Snapshots replace each other: keep the newest per session in the range (file order breaks ties).
    const bySession = new Map();
    for (const e of curUsage) {
      if (!e.session_id) continue;
      const old = bySession.get(e.session_id);
      // A bad ts never pins a stale row: !(a < b) lets the later file row win.
      if (!old || !(Date.parse(e.ts) < Date.parse(old.ts))) bySession.set(e.session_id, e);
    }
    $('sessions').hidden = bySession.size === 0;
    const q = $('sessions-q').value.toLowerCase();
    const outcomeOf = (s) => s.outcome || (s.usage_status === 'available' ? 'ok' : 'error');
    fill($('sessions').querySelector('table'), (tb) => {
      const t = (x) => Date.parse(x.ts) || 0;
      const list = [...bySession.values()].sort((a, b) => t(b) - t(a));
      for (const s of list) {
        const oc = outcomeOf(s);
        const hay = [s.session_id, s.checkpoint, oc, s.usage_status].map((x) => x == null ? '' : String(x)).join(' ').toLowerCase();
        if (q && !hay.includes(q)) continue;
        const sid = String(s.session_id);
        const id = el('td', sid.slice(0, 8));
        id.title = sid;
        const badge = el('td');
        badge.appendChild(el('span', oc, oc === 'error' ? 'badge-err' : 'badge-ok'));
        if (s.usage_status !== 'available') badge.appendChild(el('span', ' ' + s.usage_status + ' (' + s.usage_reason + ')', 'label'));
        row(tb, [id, fmt(s.ts), s.checkpoint, badge,
          num(s.usage_record_count), tok(s.input_tokens), tok(s.output_tokens),
          tok(s.cache_read_input_tokens), tok(s.cache_creation_input_tokens)], oc === 'error' ? 'has-error' : '');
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

    // Newest 1000 rows only: the 5 s rebuild stays cheap with 5000 events.
    const inRange = pick(events, P.cur);
    const shown = fill($('events').querySelector('table'), (tb) => {
      for (const e of inRange.filter((x) => matches(x, f)).reverse().slice(0, 1000)) {
        row(tb, [...(all ? [e.repo] : []), fmt(e.ts), e.event, e.trace_id, e.stage, e.agent, e.model, e.via,
          isErr(e) ? el('td', '! error', 'err') : e.outcome, el('td', dur(e.ms), 'num')], isErr(e) ? 'has-error' : '');
      }
    }).rows.length;
    $('count').textContent = 'Showing ' + shown + ' of ' + inRange.length + ' events';

    draw(P, curOps, curUsage, curDeltas, totals(P.cur), P.prev ? totals(P.prev) : null);
  }

  // Fills #repo from the registry (missing roots disabled). False after a 401.
  async function loadRepos() {
    let roots;
    try {
      const res = await req('/api/settings/registry');
      if (res.status === 401) return false;
      if (!res.ok) return true;
      roots = (await res.json()).roots || [];
    } catch (e) { return true; }
    registry = roots;
    const sel = $('repo');
    const keep = sel.value;
    while (sel.options.length > 1) sel.remove(1);
    for (const r of roots) {
      const o = new Option(r.status === 'missing' ? r.name + ' (missing)' : r.name, r.name);
      o.disabled = r.status === 'missing';
      sel.add(o);
    }
    sel.value = roots.some((r) => r.name === keep && r.status !== 'missing') ? keep : '';
    repo = sel.value;
    return true;
  }

  async function load(force) {
    if (force !== true && !$('auto').checked) return;
    let data;
    try {
      if (!(await loadRepos())) return;
      const res = await req('/api/events?limit=' + LIMIT + (repo !== '' ? '&root=' + repo : ''));
      if (res.status === 401) return;
      if (!res.ok) { $('msg').textContent = 'Error ' + res.status; return; }
      data = await res.json();
    } catch (e) { $('msg').textContent = 'Monitor not reachable'; return; }
    events = data.events || [];
    // A failed usage fetch leaves the events working; the token cells then say unknown.
    usage = new Map();
    try {
      const ur = await req('/api/usage' + (repo !== '' ? '?root=' + repo : ''));
      if (ur.ok) for (const u of (await ur.json()).usage || []) usage.set(repo === '' ? u.repo + '/' + u.owner : u.owner, u);
    } catch (e) { /* keep the empty map */ }
    options($('trace'), [...new Set(events.filter((e) => e.trace_id).map(key))]);
    options($('f-event'), unique('event').sort());
    options($('f-agent'), agentOrder());
    $('msg').textContent = registry.length === 0 ? NOREPOS
      : 'Updated ' + fmt(Date.now()) + (events.length === LIMIT ? ' (latest 5000 only, older data may be missing)' : '');
    render();
  }

  // Settings: Access (masked value, port, rotate) and Registry (remove missing roots).
  const note = (text) => { $('settings-msg').textContent = text; };
  async function loadSettings() {
    try {
      const res = await req('/api/settings/access');
      if (res.status === 401) return;
      if (!res.ok) { note('Error ' + res.status); return; }
      const a = await res.json();
      $('token-masked').textContent = a.token_masked;
      $('port').value = a.port_saved == null ? '' : String(a.port_saved);
      $('port').placeholder = String(a.port_default);
      if (!(await loadRepos())) return;
    } catch (e) { note('Monitor not reachable'); return; }
    fill($('registry'), (tb) => {
      for (const r of registry) {
        const tr = row(tb, [r.name, r.path, r.status]);
        const td = el('td');
        if (r.status === 'missing') {
          const b = el('button', 'Remove');
          b.type = 'button';
          b.addEventListener('click', () => removeRoot(r.name));
          td.appendChild(b);
        }
        tr.appendChild(td);
      }
    });
  }
  async function removeRoot(name) {
    try {
      const res = await req('/api/settings/registry', PUT(JSON.stringify({ remove: name })));
      if (res.status === 401) return;
      note(res.ok ? 'Removed ' + name : 'Error ' + res.status);
    } catch (e) { note('Monitor not reachable'); }
    loadSettings();
  }
  $('copy-access').addEventListener('click', () => {
    navigator.clipboard.writeText(token);
  });
  $('copy-new').addEventListener('click', () => navigator.clipboard.writeText($('rotate-new').value));
  $('port-save').addEventListener('click', async () => {
    const v = $('port').value.trim();
    const port = v === '' ? null : Number(v);
    if (port !== null && !(Number.isInteger(port) && port >= 1 && port <= 65535)) { note('Port must be 1 to 65535'); return; }
    try {
      const res = await req('/api/settings/access', PUT(JSON.stringify({ port })));
      if (res.status === 401) return;
      note(res.ok ? 'Saved. Restart dtech-aidlc-app serve to use it.' : 'Error ' + res.status);
    } catch (e) { note('Monitor not reachable'); }
  });
  $('rotate').addEventListener('click', async () => {
    let res;
    try {
      res = await req('/api/settings/access', PUT(JSON.stringify({ rotate: true, current: $('rotate-current').value })));
    } catch (e) { note('Monitor not reachable'); return; }
    if (res.status === 401) return;
    if (!res.ok) { note(res.status === 403 ? 'Rotate refused: the current value does not match.' : 'Error ' + res.status); return; }
    const body = await res.json();
    token = body.token;
    $('rotate-new').value = body.token;
    $('rotate-out').hidden = false;
    $('rotate-current').value = '';
    note('Rotated. Other open tabs must sign in again.');
    loadSettings();
  });

  // Top nav: switch views client-side so the URL fragment survives.
  // hub.js draws the board pages through the onShow hooks; in Mode 1 there are none.
  const hooks = [];
  function show() {
    const settings = location.pathname === '/settings';
    const ext = location.pathname === '/extensions' || location.pathname === '/board/extensions';
    const board = location.pathname.startsWith('/board') && !ext;
    $('view-monitor').hidden = settings || board || ext;
    $('view-settings').hidden = !settings;
    const cur = settings ? '/settings' : ext ? location.pathname : board ? '/board' : '/monitor';
    for (const a of document.querySelectorAll('#topbar nav a')) {
      a.setAttribute('aria-current', String(a.pathname === cur));
    }
    if (settings) loadSettings();
    for (const fn of hooks) fn(location.pathname);
  }
  // hub.js shares this request helper: the access value never leaves this closure.
  window.dtechApp = Object.freeze({ req, el, fmt, dur, onShow: (fn) => { hooks.push(fn); } });
  document.querySelector('#topbar nav').addEventListener('click', (ev) => {
    const a = ev.target.closest('a');
    if (!a) return;
    ev.preventDefault();
    history.pushState(null, '', a.pathname + location.hash);
    show();
  });
  window.addEventListener('popstate', show);
  $('repo').addEventListener('change', () => { repo = $('repo').value; load(true); });

  const press = (box, key, val) => {
    for (const b of $(box).querySelectorAll('button')) b.setAttribute('aria-pressed', String(b.dataset[key] === String(val)));
  };
  $('range').addEventListener('click', (ev) => {
    const b = ev.target.closest('button');
    if (!b) return;
    range = Number(b.dataset.range);
    press('range', 'range', range);
    render();
  });
  $('metric').addEventListener('click', (ev) => {
    const b = ev.target.closest('button');
    if (!b) return;
    metric = b.dataset.metric;
    press('metric', 'metric', metric);
    for (const g of $('group').querySelectorAll('button')) g.disabled = metric === 'tokens';
    $('group-note').hidden = metric !== 'tokens';
    render();
  });
  $('group').addEventListener('click', (ev) => {
    const b = ev.target.closest('button');
    if (!b || b.disabled) return;
    group = b.dataset.group;
    press('group', 'group', group);
    render();
  });
  $('sessions-q').addEventListener('input', render);
  // Theme: the OS decides until the button is used. Not saved: the page keeps no storage.
  const osDark = window.matchMedia('(prefers-color-scheme: dark)');
  const isDark = () => (document.documentElement.dataset.theme || (osDark.matches ? 'dark' : 'light')) === 'dark';
  const showTheme = () => { $('theme').textContent = isDark() ? 'Dark: on' : 'Dark: off'; };
  $('theme').addEventListener('click', () => {
    document.documentElement.dataset.theme = isDark() ? 'light' : 'dark';
    showTheme();
    render(); // a theme change repaints the canvases
  });
  osDark.addEventListener('change', () => { showTheme(); render(); });
  showTheme();
  for (const id of ['trace', 'f-outcome', 'f-event', 'f-agent']) $(id).addEventListener('change', render);
  $('f-text').addEventListener('input', render);
  $('f-clear').addEventListener('click', () => {
    for (const id of ['trace', 'f-outcome', 'f-event', 'f-agent', 'f-text']) $(id).value = '';
    render();
  });
  $('refresh').addEventListener('click', () => load(true));
  show();
  // A hub opens on its board.
  req('/api/app').then((r) => r.ok ? r.json() : null).then((a) => {
    if (a && a.mode === 'hub' && location.pathname === '/') {
      history.replaceState(null, '', '/board' + location.hash);
      show();
    }
  }).catch(() => {});
  load(true);
  setInterval(load, 5000);
})();
