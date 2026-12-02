// Demo data for the monitor redesign (spec R13). Usage: node make-sample.mjs <dir>
// Writes <dir>/.dtech-aidlc/telemetry/events-sample.jsonl: about 60 days, 8 intents, 6 agents,
// about 10% errors, session.usage snapshots for 15 sessions. Plain Node, no dependency, not shipped.
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const dir = process.argv[2];
if (!dir) { console.error('usage: node make-sample.mjs <dir>'); process.exit(2); }

let seed = 7; // fixed seed: same file every run
const rnd = () => (seed = (seed * 1664525 + 1013904223) % 4294967296) / 4294967296;
const int = (a, b) => a + Math.floor(rnd() * (b - a + 1));
const DAY = 86400000;
const now = Date.now();

const STAGES = [
  ['plan', 'dtech-aidlc-planner', 'sonnet'],
  ['design', 'dtech-aidlc-designer', 'sonnet'],
  ['build', 'dtech-aidlc-builder', 'opus'],
  ['test', 'dtech-aidlc-tester', 'sonnet'],
  ['deploy', 'dtech-aidlc-releaser', 'sonnet'],
  ['maintain', 'dtech-aidlc-operator', 'haiku'],
];
// [name, days ago it started, stages it reaches]
const INTENTS = [
  ['add-login-audit', 58, 6], ['fix-export-timeout', 49, 6], ['split-billing-module', 41, 5],
  ['cache-search-results', 33, 6], ['migrate-to-sqlite', 24, 4], ['redesign-settings-page', 15, 5],
  ['retry-failed-webhooks', 8, 3], ['enhance-monitor-charts', 3, 2],
];

const out = [];
const ev = (t, o) => out.push({ v: 1, ts: new Date(t).toISOString(), ...o });

for (const [name, ago, reach] of INTENTS) {
  let t = now - ago * DAY + int(0, 6) * 3600000;
  STAGES.slice(0, reach).forEach(([stage, agent, model], i) => {
    const span = name + '/' + stage;
    const base = { trace_id: name, span_id: span, stage, agent, model };
    const one = (event, via, origin, ms) => {
      if (t > now) return;
      ev(t, { event, ...base, via, origin, outcome: rnd() < 0.1 ? 'error' : 'ok', ms });
      t += int(2, 90) * 60000;
    };
    if (i === 0) one('intent.started', 'mcp', 'claude-session', int(2, 9));
    one('stage.next', 'mcp', 'claude-session', int(2, 12));
    for (let k = int(2, 5); k > 0; k--) one('stage.reported', 'mcp', 'claude-session', int(200, 90000) * (stage === 'build' ? 4 : 1));
    one('gate.approved', 'cli', 'terminal', int(5, 900));
    t += int(1, 30) * 3600000;
  });
}

// 15 sessions, 3 to 6 snapshots each, totals only grow.
for (let s = 0; s < 15; s++) {
  let t = now - int(1, 58) * DAY + int(0, 12) * 3600000;
  const id = 'sess-' + String(s + 1).padStart(2, '0') + '-' + int(100000, 999999).toString(16);
  let i = 0, o = 0, cr = 0, cw = 0, n = 0;
  for (let k = int(3, 6); k > 0; k--) {
    if (t > now) break;
    n += int(2, 8); i += int(2000, 60000); o += int(800, 20000); cr += int(50000, 900000); cw += int(5000, 80000);
    const bad = rnd() < 0.1;
    ev(t, {
      event: 'session.usage', session_id: id, checkpoint: k === 1 ? 'session_end' : 'turn',
      usage_kind: 'snapshot', usage_source: 'claude_code_transcript', usage_scope: 'main_transcript',
      usage_status: bad ? 'partial' : 'available', usage_reason: bad ? 'missing_fields' : 'complete', usage_record_count: n,
      input_tokens: i, output_tokens: o, cache_read_input_tokens: cr, cache_creation_input_tokens: cw,
      via: 'cli', origin: 'claude-session', outcome: bad ? 'error' : 'ok', ms: int(5, 60),
    });
    t += int(20, 600) * 60000;
  }
}

out.sort((a, b) => Date.parse(a.ts) - Date.parse(b.ts));
const d = join(dir, '.dtech-aidlc', 'telemetry');
mkdirSync(d, { recursive: true });
writeFileSync(join(d, 'events-sample.jsonl'), out.map((e) => JSON.stringify(e)).join('\n') + '\n');
console.log(out.length + ' events -> ' + join(d, 'events-sample.jsonl'));
