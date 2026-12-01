# dtech-aidlc v2 — Plan đại trùng tu

Nguồn: *The AI-Native SDLC Playbook* (Anthropic). Mục tiêu: 6 stage, 6 agent, 6 artifact, 1 vòng lặp.

## 1. Hiện trạng (đo từ repo, 2026-12-01)

| Thứ | Hiện tại | Vấn đề |
|---|---|---|
| Rust | 44.6k dòng, 40+ module | `orchestrate.rs` 5.4k, `work_units.rs` 4.5k, `unicode_tables.rs` 5k, `onboarding` 1.7k |
| Test | ~30 file test + 124 file golden | Khoá chặt hành vi cũ, mỗi lần sửa phải sửa golden |
| Phase | 6 phase, 13 stage, 12 agent | Tên không khớp PDF (Analyze/Ideate/Develop/Launch/Curate/Archived) |
| Cấu hình | scope × depth × gate mode (AI/Human) | 3 trục cùng quyết định "chạy stage nào", AI dễ rối |
| Artifact | Intent "thêm `--port`" (depth *fast*) = 14 file, 3 cấp thư mục | Quá nhiều file, nhiều `gate-recommendation.md` |
| Extra | ID registry, work units, regression sweep, prerequisites, knowledge store, state migration | Không có trong PDF |

## 2. Giữ lại

- **Rust orchestrator** = nguồn sự thật cho state. Một crate, deps chỉ `serde_json` + `sha2`.
- **MCP server** (stdio) dùng chung lib với CLI.
- **Telemetry** JSONL + `monitor`. Đổi: core lib ghi telemetry (cả CLI lẫn MCP), không chỉ MCP.
- **Cấu hình model cho từng agent.**
- **Cơ chế install cho từng harness** (manifest → chiếu file vào repo đích).

## 3. Bỏ đi

`scope`, `depth`, gate mode AI, `orchestrate*`, `work_units`, `regression`, `ids`, `dependencies`,
`prerequisites`, `state_migration`, `onboarding` + `unicode_tables` (slug chỉ cần ASCII),
`knowledge` store (thay bằng `CLAUDE.md` + `lessons.md` như PDF), `gate-recommendation.md`,
**toàn bộ `tests/`** (~30 file test + 124 file golden, viết lại từ đầu, xem mục 9b), `core/methodology/` cũ, `docs/cheatsheet.md`, `plans/mcp-server-enhancement/`,
thư mục state v1 cùng các intent cũ của repo này (vẫn còn trong git history).

Thay scope/depth bằng **một** hành động: `skip <stage> --reason`. Stage nào không cần thì người bỏ, có lý do, có log.

## 4. Mô hình mới: vòng lặp 6 stage

```
plan → design → build → test → deploy → maintain ─┐
  ↑                                                │ (vượt ngưỡng / bug / ý mới)
  └──────────── intent mới (parent = intent cũ) ───┘
```

Mỗi stage: **1 command, 1 agent, 1 artifact, 1 gate người duyệt.** Artifact được approve thì mở stage kế.

| Stage | Command | Agent (model mặc định) | Đầu vào | Artifact đầu ra | Tính năng harness dùng (theo PDF) |
|---|---|---|---|---|---|
| Plan | `/dtech-aidlc-plan <ý tưởng>` | `dtech-aidlc-planner` (sonnet) | ý tưởng, ticket, nguồn qua MCP | `intent.md` | MCP connector đọc nguồn |
| Design | `/dtech-aidlc-design` | `dtech-aidlc-designer` (opus) | `intent.md`, `CLAUDE.md`, skills của tổ chức | `spec.md` | Skills làm ràng buộc |
| Build | `/dtech-aidlc-build` | `dtech-aidlc-builder` (opus) | `spec.md` | `plan.md` + commit code | Plan mode, worktree |
| Test | `/dtech-aidlc-test` | `dtech-aidlc-tester` (sonnet) | `plan.md`, diff | `test-report.md` | Lệnh test cục bộ (feedback loop) |
| Deploy | `/dtech-aidlc-deploy` | `dtech-aidlc-releaser` (sonnet) | diff, `test-report.md` | `review.md` + PR | Review agentic, hook làm gate |
| Maintain | `/dtech-aidlc-maintain` | `dtech-aidlc-operator` (sonnet) | metrics, sự cố, `review.md` | `maintain.md` (+ intent mới) | Headless `claude -p`, MCP |

Thêm: `/dtech-aidlc-status`.

### Hợp đồng artifact (heading bắt buộc, CLI chỉ kiểm heading)

- `intent.md`: Problem · Who · Outcome · Signals of success · Out of scope
- `spec.md`: Requirements · Design · Acceptance criteria · Risks · Skills applied
- `plan.md`: Steps · Files touched · Test approach
- `test-report.md`: Commands run · Results · Acceptance criteria check · Gaps
- `review.md`: PR · Findings · CI status · Release decision
- `maintain.md`: Observed · Diagnosis · Action · Lessons · Next intent (hoặc "none")

### Thư mục intent (tối đa 7 file, phẳng)

```
.dtech-aidlc/
  config.json            # model cho agent
  lessons.md             # bài học từ maintain (đọc ở plan/design)
  telemetry/
  intents/<id>/
    state.json
    intent.md spec.md plan.md test-report.md review.md maintain.md
```

`state.json`:
```json
{ "id": "...", "title": "...", "parent": null, "stage": "build",
  "stages": { "plan": {"status": "approved", "by": "duc", "at": "..."},
              "design": {"status": "approved"}, "build": {"status": "pending"} } }
```
Status: `pending → ready → approved | rejected` hoặc `skipped`.

Reject một stage đã qua (ví dụ `reject <id> design` khi đang ở build): stage đó về `pending` với ghi chú, mọi stage sau nó cũng về `pending`. Artifact cũ vẫn giữ, agent đọc ghi chú rồi sửa.

## 5. Bề mặt lệnh

CLI (người và AI):
```
dtech-aidlc install [--harness claude]   # claude là mặc định và là harness duy nhất hiện tại
dtech-aidlc start "<ý tưởng>" [--parent <id>]
dtech-aidlc status [<id>]
dtech-aidlc next [<id>]            # stage, agent, model, đầu vào, đường dẫn đầu ra, template
dtech-aidlc report <id> <stage>    # kiểm heading → ready
dtech-aidlc config model <agent> <opus|sonnet|haiku|fable|inherit>
dtech-aidlc telemetry | monitor
```
CLI (chỉ người):
```
dtech-aidlc approve <id> <stage> [--note]
dtech-aidlc reject  <id> <stage> --note
dtech-aidlc skip    <id> <stage> --reason
```
MCP tools: `start`, `status`, `next`, `report`. **Không** có `approve/reject/skip` qua MCP.

Chặn AI tự duyệt: `install` thêm vào `.claude/settings.json`
`permissions.deny: ["Bash(dtech-aidlc approve:*)", "Bash(dtech-aidlc reject:*)", "Bash(dtech-aidlc skip:*)"]`.
Người chạy `! dtech-aidlc approve ...` hoặc chạy ở terminal riêng.

Theo tài liệu Claude Code (permissions): luật deny chặn cả lệnh ghép (`cd x && …`), nhưng **không** chặn `sh -c '…'`
hay đường dẫn đầy đủ. Tài liệu nói luật Bash "không phải ranh giới bảo mật". Vậy luật deny chỉ chặn nhầm lẫn, không chặn
một agent cố ý lách. Lớp thứ hai: mỗi lần approve/reject/skip ghi `via` (`claude-session` nếu có biến `CLAUDECODE`,
ngược lại `terminal`) vào `state.json` và telemetry, để người thấy được. Tài liệu không nói luật deny có chặn lệnh `!` không:
kiểm bằng tay ở bước 4.

## 6. Cấu hình model

`.dtech-aidlc/config.json`:
```json
{ "agents": { "dtech-aidlc-builder": "opus", "dtech-aidlc-tester": "haiku" } }
```
`install` (và `config model`) ghi lại frontmatter `model:` trong `.claude/agents/dtech-aidlc-*.md`.
Vậy Claude Code dùng model đúng **một cách gốc**, không cần prompt nhắc.

## 7. Install cho harness

**Phạm vi hiện tại: chỉ harness Claude Code.** Thiết kế vẫn cho nhiều harness: `install.rs` có một bảng `const HARNESSES`
(tên + đường dẫn agent, command, settings, MCP). Thêm harness = thêm một dòng vào bảng, khi cần.
Xoá `harness/` (cả `claude` lẫn `deepseek`) cùng file `manifest.json`: bảng `const` thay cho manifest.

Nguồn trong repo:
```
core/agents/dtech-aidlc-*.md      # 6 prompt agent (frontmatter: name, description, model)
core/commands/dtech-aidlc-*.md    # 7 slash command
core/templates/*.md               # 6 template artifact
```
Rust nhúng bằng `include_str!`. Không còn `phase-graph.json`: 6 stage là bảng `const` trong `stages.rs`.

Slash command dùng dạng `.claude/commands/<name>.md`. Tài liệu gọi đây là "dạng cũ" (khuyên dùng skills) nhưng vẫn hỗ trợ.
Chuyển sang skills khi dạng cũ bị bỏ.

Claude Code sau khi install:
```
.claude/agents/dtech-aidlc-{planner,designer,builder,tester,releaser,operator}.md
.claude/commands/dtech-aidlc-{plan,design,build,test,deploy,maintain,status}.md
.claude/settings.json   # permissions.deny ở mục 5
.mcp.json               # server dtech-aidlc
```
Harness khác (DeepSeek, …): ngoài phạm vi hiện tại.

## 8. Telemetry

- Trace = intent, span = stage. Event: `intent.started`, `stage.next`, `stage.reported`, `gate.approved`, `gate.rejected`, `stage.skipped`.
- Trường: `trace_id` (intent id), `stage`, `agent`, `model`, `actor` (human/ai), `via` (cli/mcp), `outcome`, `ms`.
- Giữ JSONL + redact + `monitor`. Xuất OTLP: chưa làm, thêm khi cần nối vào hệ thống OTel của tổ chức.

## 9. Bố cục Rust mới (mục tiêu < 6k dòng)

```
rust-cli/
  main.rs  mcp_main.rs  lib.rs  args.rs
  stages.rs      # bảng 6 stage, agent, artifact, heading bắt buộc
  intent.rs      # state machine: start/next/report/approve/reject/skip
  artifact.rs    # kiểm heading
  config.rs      # model cho agent
  install.rs     # chiếu manifest → repo đích
  mcp/{protocol,tools}.rs
  telemetry/{mod,sink,query}.rs
  monitor/
```

## 9b. Test (viết lại từ đầu)

Xoá hết `tests/` cũ ở bước 2, trước khi viết code mới. Không port test cũ, không giữ golden.
Test mới chỉ kiểm hành vi v2, mỗi file một mục đích:

```
tests/
  intent_flow.rs   # state machine: start/next/report/approve/reject/skip, reject lùi stage, parent
  artifact.rs      # report thiếu heading → lỗi nêu đúng heading
  config.rs        # model cho agent: set, inherit, alias sai → lỗi
  install.rs       # repo tạm: đủ 6 agent, 7 command, .mcp.json, deny rules, frontmatter model đúng
  mcp.rs           # stdio: 4 tool chạy được, không có approve/reject/skip
  telemetry.rs     # event đúng trace_id/stage/actor, có redact
  e2e.rs           # đi hết 6 stage qua CLI và qua MCP, state.json giống nhau
```

Unit test nhỏ đặt ngay trong module (`#[cfg(test)]`). Không dùng snapshot/golden.

## 10. Thứ tự làm

| Bước | Việc | Xong khi |
|---|---|---|
| 0 | Tag `v1.3.2`, mở nhánh `v2` | Có tag |
| 1 | Viết `core/agents`, `core/commands`, `core/templates`. **Bạn duyệt.** | Bạn approve nội dung |
| 2 | Xoá module cũ **và toàn bộ `tests/`**, viết `stages/intent/artifact/config` + `tests/intent_flow.rs`, `artifact.rs`, `config.rs` | `cargo test` xanh |
| 3 | MCP 4 tool + telemetry từ core | Test stdio xanh |
| 4 | `install` cho Claude Code | Repo trống sau install: `/agents` thấy 6 agent đúng model |
| 5 | Test e2e, viết lại README/docs, xoá file thừa, bump 2.0.0 | Mục 11 đạt |
| 6 | Dogfood: chạy một thay đổi thật của repo này qua đủ 6 stage | Có 1 intent hoàn chỉnh trong git |

Trạng thái (2026-12-01): bước 0–5 xong trên nhánh `v2`. Còn mở: kiểm tay luật deny với lệnh `!` và `/agents` trong Claude Code (bước 4), dogfood (bước 6).

## 11. Tiêu chí đạt / không đạt

- E2E: `start → … → maintain → start --parent` trên thư mục tạm, chạy qua CLI và qua MCP, `state.json` giống nhau.
- AI gọi `dtech-aidlc approve` qua Bash tool → bị deny.
- `report` thiếu heading → lỗi, chỉ rõ heading thiếu.
- Rust < 6k dòng (từ 44.6k), test < 1.5k dòng, không còn file test hay golden nào của v1.
- Mỗi intent ≤ 7 file.

## 12. Ngoài phạm vi (làm sau, khi cần)

Eval trong CI bằng `claude -p`, `claude-code-action` cho PR, script phát hiện vượt ngưỡng metric tự sinh intent,
Claude Tag, xuất OTLP, hook chặn sửa code khi `spec.md` chưa approve, harness khác ngoài Claude Code.

## 13. Đã quyết (2026-12-01)

1. Bỏ knowledge store → `CLAUDE.md` + `.dtech-aidlc/lessons.md`.
2. Approve / reject / skip: chỉ người, chỉ qua CLI.
3. Xoá intent cũ khỏi cây thư mục (còn trong git history, tag `v1.3.2`).
4. Tên agent theo vai trò: `dtech-aidlc-planner`, `-designer`, `-builder`, `-tester`, `-releaser`, `-operator`.
5. Thiết kế cho nhiều harness, nhưng hiện chỉ làm Claude Code.
