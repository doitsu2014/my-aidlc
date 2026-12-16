# Plan: dtech-aidlc v3: core + orchestration app + hub mode

Trạng thái: **ready**. Đã chốt toàn bộ quyết định, sẵn sàng làm P0. Ngày: 2026-12-16.

## Thiết kế

- [architecture.html](architecture.html): 5 sơ đồ gồm crate layout, Mode 1, Mode 2 (hub), runner + gate flow và ranh giới bảo mật khi approve.
- [mockup.html](mockup.html): mockup bấm được của board với các màn hình `/board`, `/board/task/<id>`, `/board/intent/<id>`, `/board/extensions` và `/monitor`.

Cả hai được tạo bằng OpenDesign, là file tĩnh tự chứa và mở trực tiếp bằng trình duyệt.

## Mục tiêu

1. Đưa Rust CLI hiện tại thành crate `core`.
2. Gộp `mcp` và `monitor` thành một **orchestration app**.
3. Hỗ trợ hai mode (mô tả chi tiết ở phần dưới).

## Hai mode

### Mode 1: cài vào project có sẵn

`dtech-aidlc install` vào một repo đang làm việc. Lệnh này cài agents, commands, templates và cấu hình MCP để AI agent (Claude Code, ...) làm việc theo đúng định nghĩa AIDLC: 6 stage, có gate, mỗi stage sinh artifact.

- Ai làm việc trong repo đó cũng chạy AIDLC qua slash command và MCP, giống hiện tại.
- Monitor/telemetry dùng chung cho cả máy: một `dtech-aidlc-app serve` xem được mọi repo đã cài.
- Mode này không có task. Đơn vị làm việc là intent.

### Mode 2: hub độc lập

Một thư mục hub riêng, không nằm trong repo code nào, gồm Board, Task và Intent.

```
Task (user tạo)  ──1:n──▶  Intent (AIDLC)  ──▶  6 stages: Plan → Design → Build → Test → Deploy → Maintain
status: New | Active | Done                   board riêng, status = stage hiện tại + trạng thái gate
```

- **Task** do user tự tạo trên board (hoặc qua CLI). Task có 3 status:
  - `New`: vừa tạo, chưa có intent nào.
  - `Active`: đã có ít nhất một intent đang chạy.
  - `Done`: đã xong.
- **Một task tương ứng một hoặc nhiều intent.** Mỗi intent gắn với một repo đích (khai báo trong `repos.json` của hub).
- Từ một task, hub tạo intent và chạy luồng AIDLC **từ đầu tới cuối** (Plan → Maintain) cho intent đó.
- **Mỗi intent có board riêng**: kanban 6 cột theo stage, hiển thị stage hiện tại, trạng thái gate (chờ duyệt / đã duyệt / bị từ chối) và artifact của từng stage.
- **Board của hub**: kanban 3 cột theo status task. Mở một task sẽ thấy danh sách intent của nó, mở một intent sẽ thấy board 6 stage.

## Hiện trạng

- `core/` **đã tồn tại**, chứa agents, commands và templates (markdown prompt). Nếu chuyển Rust vào `core` thì sẽ trùng tên.
- State và telemetry đều tính theo từng repo:
  - intent: `.dtech-aidlc/intents/<id>/` (`rust-cli/intent.rs`)
  - telemetry: `.dtech-aidlc/telemetry/telemetry.db` (`rust-cli/store.rs`, `rust-cli/telemetry.rs`)
  - repo liên quan: `.dtech-aidlc/repos.json` (`rust-cli/repos.rs`, chỉ lưu `url`, không bao giờ fetch)
- Chưa có chỗ lưu state chung cho cả máy.
- `rust-cli/mcp/` (khoảng 400 dòng, stdio, các tool `start`/`status`/`next`/`report`) và `rust-cli/monitor/` (khoảng 550 dòng, HTTP localhost, bearer token, kiểm tra Host/Origin) đều gọi chung `lib.rs`.
- MCP **cố ý không có** tool quyết định gate. Approve/reject chỉ làm qua CLI.

## Cấu trúc đề xuất

```
Cargo.toml          ← workspace
crates/
  core/             ← lib: intent, stages, artifact, config, store, telemetry,
                      repos, session_usage, install, util
  app/              ← bin `dtech-aidlc-app`
                      `app mcp`   : stdio MCP server (theo từng phiên Claude)
                      `app serve` : HTTP monitor + board (daemon)
  cli/              ← bin `dtech-aidlc`, lớp mỏng gọi core
assets/             ← đổi tên từ core/ markdown (agents, commands, templates)
tests/              ← giữ nguyên, trỏ sang crate mới
```

`app` là **một binary nhưng chạy hai process**. MCP bắt buộc là stdio theo từng phiên, còn board là daemon chạy lâu dài, nên không gộp được vào một process.

## Các phase

### P0: Tách workspace, không đổi hành vi

- Chuyển `rust-cli/*.rs` sang `crates/core/src/`, `rust-cli/mcp` và `rust-cli/monitor` sang `crates/app/src/`, `rust-cli/main.rs` sang `crates/cli/src/`.
- Đổi tên `core/` (markdown) thành `assets/`, rồi sửa các đường dẫn nhúng asset trong `install.rs`.
- Đổi binary `dtech-aidlc-mcp` thành `dtech-aidlc-app mcp`. Giữ alias `dtech-aidlc-mcp` trong một release để không làm hỏng các repo đã cài.
- Điều kiện xong: `cargo test --workspace` pass, các test e2e/install hiện có không phải sửa logic.

### P1: Mode 1 + monitor chung cho cả máy

- Thêm `~/.dtech-aidlc/registry.json`: `{"roots": [{"path", "name"}]}`.
- `dtech-aidlc install` tự đăng ký root vào registry (bỏ qua nếu đã có).
- `dtech-aidlc-app serve` đọc registry, mở `telemetry.db` của từng root (dùng `store::open_existing`) và gộp lại khi hiển thị.
- **Không gom về một DB chung**, nên không cần migrate dữ liệu. Root đã bị xoá thì hiển thị là "missing", không báo lỗi.
- Giữ nguyên bảo mật của monitor: bearer token, chỉ bind 127.0.0.1, kiểm tra Host/Origin.
- Chuyển UI monitor hiện tại thành màn `/monitor` của app, thêm bộ lọc Repo (xem "Monitor trong app").

### P2: Mode 2, hub độc lập

- `dtech-aidlc init --hub <dir>`: hub là một root bình thường và tự đăng ký vào registry.
- **Task**: `.dtech-aidlc/tasks/<task-id>/task.json` → `{"id", "title", "description", "status", "intents": [...]}`. Lưu mỗi task một folder, giống cách lưu intent.
  - CLI: `dtech-aidlc task new|list|show|done`.
  - Chuyển status: tạo task → `New`; intent đầu tiên được start → tự sang `Active`; mọi intent qua Maintain → board gợi ý `Done`, user xác nhận.
- **Intent**: thêm hai trường `task` (task cha) và `repo` (entry trong `repos.json` của hub).
- Artifact và state nằm ở hub. Code chạy trong worktree: dùng `path` local nếu có, không thì hub clone từ `url` (quyết định 4).
- **Chạy end-to-end**: từ task, hub start intent rồi spawn `claude -p` trong worktree để chạy lần lượt 6 stage (Plan → Maintain). Gate `human` dừng chờ approve, gate `delegated` để loop quyết định (xem "Approve trên hub").
- **Approve trên board**: endpoint POST approve/reject, quyết định gắn với revision của artifact.
- **Board** (trong `app serve`):
  - `/board`: kanban task theo status New / Active / Done.
  - `/board/task/<id>`: danh sách intent của task.
  - `/board/intent/<id>`: kanban 6 stage, kèm trạng thái gate và link artifact.
  - `/board/extensions`: xem, sửa và validate extension 2 tầng (xem "Expand (extension) trong hub").
  - Liên kết với `/monitor`: tab Telemetry trên board intent, usage gộp trên màn task (xem "Monitor trong app").

## Quyết định (chốt 2026-12-16)

1. **Đặt tên**: đổi `core/` markdown thành `assets/`. Crate Rust đặt ở `crates/core`.
2. **Task**: là thực thể riêng do user tạo, có 3 status New / Active / Done, quan hệ 1:n với intent. Khi mọi intent của task đã qua Maintain, board **gợi ý** "Đánh dấu Done?" và user bấm xác nhận. Task không tự sang Done.
3. **Board có thao tác**: tạo/sửa task, và **approve/reject gate ngay trên board** (v3 bỏ yêu cầu bắt buộc approve qua CLI). Chi tiết ở mục "Approve trên hub".
4. **Repo đích dùng cả hai cách**: entry trong `repos.json` có `path` thì tạo git worktree trong clone local đó; không có `path` thì hub tự clone từ `url` vào `<hub>/.dtech-aidlc/repos/<name>/`. Auth của git do môi trường git có sẵn trên máy xử lý (ssh agent, credential helper); hub không lưu credential.
5. **End-to-end tới Maintain**: hub chạy đủ 6 stage. Gate ở từng stage được approve trên board.
6. **Runner**: hub tự spawn `claude -p` trong worktree của repo đích cho từng stage, đồng thời theo dõi process, log và timeout.

## Approve trên hub (chốt 2026-12-16)

Phần này đổi hai nguyên tắc cũ: "chỉ CLI mới quyết định được gate" và "loop không bao giờ tự start Deploy/Maintain".

1. **Ai approve**: chỉ người dùng trên máy. Hub chạy localhost, ai có bearer token cục bộ thì được approve. Không có login, không phân quyền. Audit vẫn ghi trường `actor` (v3 luôn là `"local"`) để sau này mở rộng.
2. **Gate policy**: cấu hình theo hub, trong `.dtech-aidlc/config.json` → `gates` (cùng file với `agents` hiện có, `max_parallel`, `stage_timeout` cũng nằm ở đây):
   ```json
   {"gates": {"plan": "delegated", "design": "delegated", "build": "delegated",
              "test": "delegated", "deploy": "human", "maintain": "human"}}
   ```
   - `delegated`: loop manager quyết định (như cơ chế hiện có).
   - `human`: dừng ở trạng thái `awaiting_approval`, chờ người bấm trên board hoặc chạy CLI.
   - Mặc định như trên: Plan → Test delegated, Deploy và Maintain là human.
3. **CLI và board chạy song song**: cả `dtech-aidlc approve|reject` và `POST /api/intents/<id>/gate` đều gọi cùng một hàm trong `core`. Mode 1 không có board nên vẫn dùng CLI.
4. **Audit** ghi trong state của intent (nguồn chính), không ghi trong telemetry (vì telemetry có thể bị tắt và bị cắt ở 5000 event). Mỗi quyết định gồm `{stage, decision, actor, via: "cli"|"board"|"delegated", revision, reason, at}`. Quyết định gắn với đúng revision của artifact; artifact đổi thì quyết định cũ hết hiệu lực (giữ cơ chế hiện có).
5. **Agent không được tự approve**:
   - Token của board nằm ở `~/.dtech-aidlc/`, ngoài mọi worktree, và không truyền vào env của process `claude -p`.
   - Phiên spawn chạy với settings deny `Bash(dtech-aidlc approve:*)`, `Bash(dtech-aidlc reject:*)` (cùng kiểu các rule auto-mode đang dùng).
   - Endpoint gate từ chối request không có bearer token hoặc có Origin khác với board.
   - Test: một test spawn giả kiểm tra rằng env và worktree không chứa token.
6. **Song song**: `max_parallel` trong config của hub, mặc định `1`. Intent vượt quá giới hạn thì xếp hàng `queued`, ai tới trước chạy trước.
7. **Timeout/retry**: `stage_timeout` mặc định 30 phút, cấu hình được. Retry dùng cơ chế sẵn có của loop manager (tối đa 2 lần sửa mỗi stage). Hub không tự spawn lại. Quá timeout hoặc hết retry thì intent sang `blocked` trên board, kèm log của process.

### Trạng thái runner của intent (hiển thị trên board)

`queued` → `running` → (`awaiting_approval` | `blocked`) → `running` → ... → `done`

Trạng thái này tách riêng khỏi stage: stage cho biết intent đang ở bước nào trong 6 bước, runner state cho biết process có đang chạy hay không.

## Monitor trong app

Monitor hiện tại (`rust-cli/monitor/assets/`) được chuyển nguyên vào `app serve` và trở thành một màn hình của app, cạnh Board và Extensions.

### Nav và route của `app serve`

| Route | Mode 1 | Mode 2 (hub) |
|---|---|---|
| `/monitor` | có (màn mặc định) | có |
| `/board`, `/board/task/<id>`, `/board/intent/<id>` | không | có (màn mặc định) |
| `/board/extensions` | chỉ đọc | đọc + sửa tầng hub |
| `/api/events`, `/api/usage` | có | có |
| `/api/tasks`, `/api/intents/<id>/gate`, `/api/extensions/*` | không | có |

- Nav chung: **Board · Monitor · Extensions**. Mode 1 ẩn Board.
- Mọi route dùng chung bảo mật hiện có: chỉ bind 127.0.0.1, bearer token, kiểm tra Host/Origin.

### `/monitor`

- Giữ đủ các phần đang có:
  - các ô số liệu: tokens, thời gian, lỗi, số session;
  - biểu đồ theo metric, khoảng thời gian và nhóm;
  - các bảng agents, intents, sessions, events có filter;
  - timeline/trace, auto refresh, theme, timezone.
- Thêm bộ lọc **Repo** lấy từ `~/.dtech-aidlc/registry.json`: "All repos" hoặc từng root. Repo đã bị xoá hiện là "missing", không báo lỗi.
- Thêm cột **Repo** trong bảng intents và events khi đang xem "All repos".
- `/api/events` và `/api/usage` nhận thêm tham số `root=<name>`, được validate giống các tham số hiện có (từ chối tham số lạ, chặn path traversal).

### Liên kết Board ↔ Monitor

- Board intent (`/board/intent/<id>`) có tab **Telemetry**: tokens, thời gian và events của intent đó, chia theo stage.
- Bảng intents trong Monitor: bấm một dòng sẽ mở board của intent (chỉ Mode 2; Mode 1 mở chi tiết intent ngay trong monitor).
- Màn task (`/board/task/<id>`) hiện **usage gộp** của mọi intent trong task: tokens, thời gian, số lần chạy lại.
- Runner state (`running`, `blocked`, ...) hiện trên cả Board và bảng intents của Monitor.

### Core / app

- Các hàm `telemetry::query` / `telemetry::usage` nhận danh sách root thay vì một root. Mode 1 truyền một root, hub truyền các root trong registry.
- Usage theo task gộp từ usage của các intent; không lưu thêm dữ liệu mới.

## Expand (extension) trong hub

### Hiện trạng (Mode 1)

- Project extension gồm 2 loại:
  - `.dtech-aidlc/agents/<agent>.md`: hướng dẫn bổ sung cho agent.
  - `.dtech-aidlc/templates/<stage>.md`: thêm section `## ` cho artifact.
- `intent::next` ghép extension vào stage brief (`rust-cli/intent.rs:305-311`). `artifact::extension_headings` kiểm tra template extension: heading phải duy nhất (không phân biệt hoa thường), không trùng heading chuẩn, không có preamble.
- `/dtech-aidlc-expand` chỉ hướng dẫn: hỏi user cần loại nào, đưa ví dụ, còn user tự sửa file.

### Hub: extension 2 tầng

```
standard (assets/)  →  hub layer  →  repo layer  →  stage brief
```

- **Hub layer**: `<hub>/.dtech-aidlc/agents|templates/`, áp dụng cho mọi intent của hub (ví dụ quy ước chung của team).
- **Repo layer**: `.dtech-aidlc/agents|templates/` của repo đích, áp dụng cho intent chạy trên repo đó. Repo nào đã cài Mode 1 thì extension sẵn có được dùng lại, không phải khai báo lại.
- **Ghép**: standard, rồi hub, rồi repo (cụ thể hơn đứng sau). Brief liệt kê đường dẫn của từng tầng để agent và người duyệt biết hướng dẫn tới từ đâu.
- **Xung đột**: heading của template trùng giữa hai tầng hoặc trùng heading chuẩn thì là lỗi validation, intent không chạy stage đó. Board hiện lỗi để người sửa, không tự chọn bên nào thắng (giữ nguyên tắc "conflicts for human review").
- **Ưu tiên không đổi**: system/developer instruction, ràng buộc bắt buộc của agent chuẩn, template chuẩn và gate của người luôn đứng trên mọi extension.

### Chống agent tự sửa extension

Agent `claude -p` có quyền ghi trong worktree, nên có thể sửa `.dtech-aidlc/agents|templates/` của repo đích và lén thay hướng dẫn cho stage sau.

- Repo layer đọc từ **commit gốc lúc tạo worktree** (`git show <base>:.dtech-aidlc/agents/<agent>.md`), không đọc từ working copy.
- Hub layer nằm ngoài worktree, agent không ghi tới được.
- Mỗi stage ghi **revision (hash) của extension đã dùng** vào state của intent. Extension đổi giữa chừng thì stage đang chờ duyệt bị đánh dấu stale, giống cách artifact đổi làm quyết định cũ mất hiệu lực.

### Board: màn hình Extensions

- `/board/extensions`: 2 tab Hub / Repo (chọn repo). Liệt kê 7 agent và 6 stage, mỗi mục hiện trạng thái có/không có extension ở từng tầng.
- Mở một mục: xem song song nội dung chuẩn, hub layer, repo layer và **bản ghép cuối cùng** (preview brief). Validation chạy trực tiếp: heading trùng, preamble, nội dung rỗng.
- **Sửa và lưu**: được ở hub layer. Repo layer mặc định chỉ đọc, vì sửa repo layer là sửa repo đích và nên đi qua commit/PR của repo đó; board hiện đường dẫn và nội dung gợi ý để user tự commit.
- **Expand wizard** (bản UI của `/dtech-aidlc-expand`): chọn loại (agent instruction / template section / cả hai / không cần), chọn tầng, chọn agent hoặc stage, xem nội dung hiện có, nhận ví dụ, rồi user bấm lưu. Board không tự lưu khi user chưa bấm.
- Endpoint ghi `PUT /api/extensions/<layer>/<kind>/<name>`: bearer token + Origin như gate, và chạy cùng validation trong `core`. Lưu xong ghi audit `{layer, kind, name, revision, actor, at}`.
- Trên board intent: mỗi stage hiện badge "ext: hub" / "ext: repo" kèm revision, bấm vào mở preview brief.

### Core

- Thêm `core::extension::resolve(stage, layers) -> {inputs, added_headings, revisions}` dùng chung cho Mode 1 (một tầng) và hub (hai tầng). `intent::next` gọi hàm này thay cho `extension()` hiện tại.
- Mode 1 giữ nguyên hành vi: chỉ có một tầng là chính repo.

## Ngoài phạm vi (chưa làm)

- Nhiều máy hoặc đồng bộ qua mạng: registry chỉ dùng cục bộ.
- Lock theo từng intent: hiện tại vẫn chưa hỗ trợ thao tác đồng thời trên cùng một intent.
- Gom telemetry về một DB trung tâm: chỉ làm khi việc đọc nhiều DB thực sự chậm.
