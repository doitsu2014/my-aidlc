'use strict';
// Read-only view of .dtech-aidlc/telemetry. The token comes from the URL fragment.
// No innerHTML anywhere: the page runs under Trusted Types 'none'.
(function () {
  const token = new URLSearchParams(location.hash.slice(1)).get('token') || '';
  const $ = (id) => document.getElementById(id);

  function row(tbody, cells, errorCol) {
    const tr = document.createElement('tr');
    cells.forEach((c, i) => {
      const td = document.createElement('td');
      td.textContent = c == null ? '-' : String(c);
      if (i === errorCol && c === 'error') td.className = 'error';
      tr.appendChild(td);
    });
    tbody.appendChild(tr);
  }

  function clear(el) { while (el.firstChild) el.removeChild(el.firstChild); }

  async function load() {
    const trace = $('trace').value;
    const q = 'limit=1000' + (trace ? '&trace=' + encodeURIComponent(trace) : '');
    let data;
    try {
      const res = await fetch('/api/events?' + q, { headers: { Authorization: 'Bearer ' + token }, cache: 'no-store' });
      if (!res.ok) { $('msg').textContent = 'Error ' + res.status; return; }
      data = await res.json();
    } catch (e) { $('msg').textContent = 'Monitor not reachable'; return; }
    const events = data.events || [];

    const byTrace = new Map();
    for (const e of events) {
      if (!e.trace_id) continue;
      const s = byTrace.get(e.trace_id) || { stage: null, last: null, n: 0, err: 0 };
      s.n++; if (e.outcome === 'error') s.err++;
      if (e.stage) s.stage = e.stage;
      s.last = e.ts;
      byTrace.set(e.trace_id, s);
    }
    const intents = $('intents').tBodies[0]; clear(intents);
    for (const [id, s] of byTrace) row(intents, [id, s.stage, s.last, s.n, s.err]);

    if (!trace) {
      const sel = $('trace'); const keep = sel.value;
      while (sel.options.length > 1) sel.remove(1);
      for (const id of byTrace.keys()) sel.add(new Option(id, id));
      sel.value = keep;
    }

    const tbody = $('events').tBodies[0]; clear(tbody);
    for (const e of events.slice().reverse()) {
      row(tbody, [e.ts, e.event, e.trace_id, e.stage, e.agent, e.model, e.via, e.origin, e.outcome, e.ms], 8);
    }
    $('msg').textContent = events.length + ' events · ' + new Date().toLocaleTimeString();
  }

  $('refresh').addEventListener('click', load);
  $('trace').addEventListener('change', load);
  load();
  setInterval(load, 5000);
})();
