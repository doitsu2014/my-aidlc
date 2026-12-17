# Plan: dtech-aidlc v3: core + orchestration app + hub mode

Trạng thái: **ready**. Đã chốt toàn bộ quyết định, sẵn sàng làm P0. Ngày: 2026-12-16.

## Thiết kế

- [architecture.html](architecture.html): 5 sơ đồ gồm crate layout, Mode 1, Mode 2 (hub), runner + gate flow và ranh giới bảo mật khi approve.
- [mockup.html](mockup.html): mockup bấm được của board với các màn hình `/board`, `/board/task/<id>`, `/board/intent/<id>`, `/board/extensions`, `/monitor` và `/settings`.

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
- **Một task tương ứng một hoặc nhiều intent.** Intent **không chọn repo lúc tạo**: AI quyết định intent ảnh hưởng những repo nào trong danh sách `repos.json` của hub, ở stage Design (xem "Repo do AI chọn").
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
- Token cố định ở `~/.dtech-aidlc/token` và màn `/settings` (token, port, registry); xem "Settings".

### P2: Mode 2, hub độc lập

- `dtech-aidlc init --hub <dir> [--name <hub name>]`: hub là một root bình thường và tự đăng ký vào registry. Hub name sửa lại được trên `/settings`.
- **Task**: `.dtech-aidlc/tasks/<task-id>/task.json` → `{"id", "title", "description", "status", "repo_hints": [...], "intents": [...]}`. Lưu mỗi task một folder, giống cách lưu intent.
  - CLI: `dtech-aidlc task new|list|show|done`.
  - Chuyển status: tạo task → `New`; intent đầu tiên được start → tự sang `Active`; mọi intent qua Maintain → board gợi ý `Done`, user xác nhận.
- **Intent**: thêm trường `task` (task cha), `repo_hints[]` (tuỳ chọn, các repo user gợi ý, chọn nhiều) và `repos[]` (rỗng cho tới khi gate Design được duyệt, lấy từ `## Affected repos` của `spec.md`).
- Artifact và state nằm ở hub. Plan và Design đọc code chỉ-đọc từ clone gốc. Từ Build, mỗi repo trong `repos[]` có một worktree và nhánh `aidlc/<intent-id>`; Deploy mở một PR cho mỗi repo (quyết định 4, mục "Repo GitHub", "Repo do AI chọn").
- **Chạy end-to-end**: từ task, hub start intent rồi spawn `claude -p` để chạy lần lượt 6 stage (Plan → Maintain): Plan/Design chạy trong thư mục intent của hub với quyền đọc các clone, Build trở đi chạy với các worktree của `repos[]`. Gate `human` dừng chờ approve, gate `delegated` để loop quyết định (xem "Approve trên hub").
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
4. **Repo đích là repo GitHub, lấy code theo một trong hai cách**: entry trong `repos.json` có `path` thì tạo git worktree trong clone local đó; không có `path` thì hub tự clone từ GitHub vào `<hub>/.dtech-aidlc/repos/<name>/`. GitHub auth quản lý trên Settings → GitHub: dùng `gh` login của máy, hoặc fine-grained token lưu trong keychain của OS. Chi tiết ở mục "Repo GitHub".
5. **End-to-end tới Maintain**: hub chạy đủ 6 stage. Gate ở từng stage được approve trên board.
6. **Runner**: hub tự spawn `claude -p` cho từng stage (Plan/Design chỉ đọc clone, Build trở đi trong các worktree của `repos[]`), đồng thời theo dõi process, log và timeout.
7. **Repo do AI chọn** (chốt 2026-12-16): intent không mang target repo; Design chọn repo ảnh hưởng trong danh sách cấu hình, được duyệt ở gate Design, worktree chỉ tạo khi bắt đầu Build. Chi tiết ở mục "Repo do AI chọn".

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

## Repo do AI chọn

Intent không mang target repo. AI đọc yêu cầu và code, rồi tự quyết định intent ảnh hưởng những repo nào trong danh sách `repos.json` của hub.

### Luồng

1. **Tạo task / intent**: không chọn repo. User có thể chọn nhiều repo gợi ý trong `repo_hints[]` (multi-select từ danh sách `repos.json`, ví dụ `ledger-core`, `payments-api`). Gợi ý ở task được intent con kế thừa, sửa được ở từng intent. AI coi đó là gợi ý: bỏ repo nào hoặc thêm repo ngoài gợi ý thì phải giải thích trong spec.
2. **Plan và Design chỉ đọc**:
   - Agent đọc code từ clone gốc (`git show`, `git grep`, `git ls-tree` trên `origin/<default_branch>`), không tạo worktree, không ghi gì vào repo.
   - Brief của Plan/Design liệt kê mọi repo trong hub kèm `description`, để AI lọc nhanh rồi mới đọc sâu repo liên quan.
   - Clone chưa có trên máy thì runner clone trước (chỉ đọc) khi Plan bắt đầu.
3. **Design quyết định**: `spec.md` có section bắt buộc **`## Affected repos`**, mỗi repo một dòng:
   ```markdown
   ## Affected repos
   | Repo | Why | Deploy order |
   |---|---|---|
   | ledger-core | Thêm API tính phí theo bậc | 1 |
   | payments-api | Gọi API mới khi tạo payment | 2 |
   ```
   Thêm section này vào template chuẩn `assets/templates/spec.md` (chỉ ở Mode 2; Mode 1 chỉ có một repo nên không cần).
4. **Core validate khi `report` stage Design**: section phải có và có ít nhất một repo; mọi repo phải có trong `repos.json`; repo có Check access là read-only hoặc not found thì bị từ chối; không trùng repo. Lỗi thì report bị từ chối với thông báo rõ.
5. **Gate Design duyệt lựa chọn repo**: vì danh sách nằm trong artifact nên người (hoặc loop manager) thấy và duyệt cùng spec. Chọn sai thì reject ngay ở đây.
6. **Build bắt đầu**: core ghi `repos[]` vào state của intent (kèm revision của spec). Runner tạo worktree và nhánh `aidlc/<intent-id>` cho từng repo, rồi spawn `claude -p` với các worktree đó.
7. **Danh sách cố định sau Design**: Build phát hiện cần thêm hoặc bớt repo thì không tự đổi. Agent báo lỗi, intent quay lại Design (spec bị stale, sửa `## Affected repos`, duyệt lại), worktree của repo bị bỏ thì được xoá.
8. **Test**: chạy test của từng repo trong worktree tương ứng; `test-report.md` có kết quả theo từng repo.
9. **Deploy**: một PR cho mỗi repo theo `Deploy order`, PR liên kết chéo nhau. Gate Deploy duyệt tất cả PR cùng lúc.
10. **Maintain**: theo dõi merge và CI của tất cả PR; intent `done` khi mọi PR đã merge (hoặc user đóng).

### Board

- Modal tạo task/intent: bỏ ô chọn repo, thêm ô **Repo hints** dạng multi-select (chip, tìm theo tên hoặc `owner/repo`), tuỳ chọn.
- `spec.md` § Affected repos có cột đối chiếu với hints: repo nào được gợi ý nhưng không chọn, hoặc chọn mà không được gợi ý, kèm lý do.
- Board intent:
  - Trước khi Design được duyệt: hiện "Affected repos: chờ Design".
  - Sau đó: danh sách repo (lý do, thứ tự deploy), mỗi repo một dòng gồm nhánh, PR, CI.
- Bảng intent trên màn task và Monitor: cột Repos hiện nhiều repo (ví dụ `ledger-core +1`).
- Settings → Repos thêm cột **Description**.

### Ranh giới

- AI chỉ chọn được trong danh sách repo user đã cấu hình; không có đường nào để agent thêm repo mới.
- Plan/Design không có worktree nên không ghi được vào repo nào trước khi lựa chọn repo được duyệt.

## Monitor trong app

Monitor hiện tại (`rust-cli/monitor/assets/`) được chuyển nguyên vào `app serve` và trở thành một màn hình của app, cạnh Board và Extensions.

### Nav và route của `app serve`

| Route | Mode 1 | Mode 2 (hub) |
|---|---|---|
| `/monitor` | có (màn mặc định) | có |
| `/board`, `/board/task/<id>`, `/board/intent/<id>` | không | có (màn mặc định) |
| `/board/extensions` | chỉ đọc | đọc + sửa tầng hub |
| `/settings` | token, port, registry | đầy đủ (gồm GitHub, AI) |
| `/api/events`, `/api/usage` | có | có |
| `/api/tasks`, `/api/intents/<id>/gate`, `/api/extensions/*` | không | có |
| `/api/settings/*` | token, port, registry | có |

- Menu ngang chung: **Board · Monitor · Extensions · Settings**. Mode 1 ẩn Board (xem "Settings").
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

## Repo GitHub

Mọi repo đích của hub là **repo trên GitHub**. Deploy đã mở PR qua GitHub, nên hub đi theo cùng hướng đó.

### `repos.json` của hub

```json
{"repos": [
  {"name": "payments-api", "github": "acme/payments-api",
   "path": "~/code/payments-api", "default_branch": "main",
   "description": "Public payments REST API (Rust, axum)"}
]}
```

- `github`: `owner/repo`, bắt buộc, duy nhất trong hub. URL clone suy ra từ đây (`https://github.com/<owner>/<repo>.git`, hoặc ssh nếu máy cấu hình ssh).
- `path`: tuỳ chọn, là clone local có sẵn. Khi lưu, hub kiểm tra remote `origin` của clone đó trỏ đúng `owner/repo`.
- `default_branch`: base để tạo worktree và nhánh đích của PR. Bỏ trống thì lấy từ GitHub lúc Check access.
- `description`: một hai câu mô tả repo làm gì. AI dùng để chọn repo ảnh hưởng mà không phải đọc hết mọi repo.
- Tương thích ngược: `repos.json` của Mode 1 (`{"name", "url"}`) vẫn đọc được. `url` là URL GitHub thì tách ra thành `github`, không phải GitHub thì báo lỗi rõ ràng trong hub.

### Luồng theo GitHub

1. **Thêm repo** (Settings → Repos): nhập `owner/repo` hoặc dán URL GitHub. Bấm **Check access** thì gọi `gh repo view owner/repo --json name,defaultBranchRef,viewerPermission` bằng credential hub đang dùng, để xác nhận repo tồn tại, có quyền push và lấy default branch. Chỉ nút này mới gọi mạng, lưu thì không.
2. **Chuẩn bị worktree** (runner, khi bắt đầu Build, cho từng repo trong `repos[]`): có `path` thì `git fetch origin` rồi `git worktree add -b aidlc/<intent-id> <wt> origin/<default_branch>`; không có `path` thì `git clone` một lần vào `<hub>/.dtech-aidlc/repos/<name>/`, các lần sau chỉ fetch.
3. **Nhánh làm việc**: mỗi intent một nhánh `aidlc/<intent-id>`. Build commit lên nhánh này.
4. **Deploy**: releaser push nhánh và mở hoặc cập nhật **một PR cho mỗi repo** vào `default_branch` bằng `gh pr create` / `gh pr edit`, theo thứ tự deploy trong spec. Các PR liên kết chéo với nhau trong mô tả. Link PR và trạng thái CI của từng repo hiện trên board intent.
5. **Maintain**: đọc trạng thái PR, CI và merge từ GitHub để kiểm tra success signal.

### GitHub auth quản lý trên hub

Settings có tab **GitHub** để đăng nhập, xem trạng thái, đổi account và gỡ credential ngay trên UI. Hub hỗ trợ hai cách, chọn một cho mỗi hub:

| | **A. Dùng `gh` login của máy** (mặc định) | **B. Hub token** (fine-grained PAT) |
|---|---|---|
| Đăng nhập | Nút **Sign in with GitHub** chạy `gh auth login --web`; UI hiện device code + link `github.com/login/device`, rồi tự cập nhật khi xong | Dán token, bấm **Test** rồi **Save** |
| Credential lưu ở | Keychain của `gh` (hub không giữ gì) | **Keychain của OS** (macOS: `security`, Linux: secret-service), service `dtech-aidlc-hub/<hub-id>`. Không bao giờ nằm trong file, config, log hay audit |
| Quyền | Toàn bộ quyền của account đang đăng nhập | Chỉ các repo của hub, quyền tối thiểu: Contents RW, Pull requests RW, Metadata R, Checks R, Actions R |
| Thao tác | Switch account, Sign out (`gh auth logout`) | Replace, Remove, hiện ngày hết hạn và cảnh báo trước 7 ngày |
| Phù hợp | Một người, nhanh | Khuyến nghị khi agent chạy tự động: giới hạn agent đúng các repo của hub |

- **Trạng thái** luôn hiện trên tab GitHub và ở menu: account, cách đang dùng, quyền, ngày hết hạn (với B), kết quả Check access của từng repo.
- **Check access** của từng repo dùng đúng credential mà hub đang dùng. Token thiếu quyền trên repo nào thì repo đó hiện cảnh báo, intent trên repo đó không được start.
- **Agent dùng credential nào**: A thì `claude -p` dùng `gh` config của máy; B thì runner đọc token từ keychain và truyền vào env của process spawn dưới dạng `GH_TOKEN` (cho `gh`) và một credential helper chỉ sống trong process (cho `git push`). Token GitHub **không** được ghi vào worktree hay `.git/config`.
- **Hai loại token khác nhau, ranh giới không đổi**: agent có GitHub credential để push và mở PR, nhưng **không bao giờ** có board token, nên không approve gate được. Merge PR vẫn là việc của người trên GitHub; hub không merge.
- **Ghi**: `PUT /api/settings/github` (bearer + Origin như các setting khác). Token chỉ đi một chiều từ UI vào keychain. API không bao giờ trả token về, chỉ trả 4 ký tự cuối.
- **Audit**: ghi `github auth: method A→B, account <login>, at` và "token replaced/removed". Không ghi giá trị token.
- **CLI tương đương**: `dtech-aidlc-app github status|login|logout|set-token|remove-token`, dùng khi không mở được UI.
- **Ngoài phạm vi v3**: GitHub App và GitHub Enterprise Server. Làm khi có nhu cầu nhiều người hoặc nhiều org.

### Board

- Board intent: link nhánh `aidlc/<intent-id>`, link PR và trạng thái CI.
- Monitor và bộ chọn Repo hiện `owner/repo` cạnh tên repo.

## Settings

App có màn **`/settings`** để cấu hình hub ngay trên UI, không phải sửa file JSON bằng tay.

### Menu ngang

Menu của app là **một thanh ngang ở trên cùng**: tên hub ở bên trái, rồi các mục **Board · Monitor · Extensions · Settings**, bên phải là bộ chọn Repo và trạng thái kết nối. Không có sidebar. Mode 1 ẩn Board.

### Các nhóm setting

| Nhóm | Setting | Lưu ở | Mode 1 | Hub |
|---|---|---|---|---|
| General | **Hub name**, mô tả | `<hub>/.dtech-aidlc/config.json` → `name`, `description` | không | có |
| Access | **Access token**: xem (che), copy, rotate | `~/.dtech-aidlc/token` (quyền `0600`) | có | có |
| Access | Port của `app serve` (mặc định cố định, ví dụ `7420`) | `~/.dtech-aidlc/app.json` → `port` | có | có |
| Repos | Thêm, sửa, xoá repo GitHub: `owner/repo`, `path` local (tuỳ chọn), default branch; nút Check access | `<hub>/.dtech-aidlc/repos.json` | không | có |
| GitHub | Cách auth (`gh` login / hub token), sign in/out, switch account, token, trạng thái, hạn | `gh` keychain hoặc keychain của OS; `config.json` → `github.method` | không | có |
| Registry | Danh sách root mà monitor đọc: xem, bỏ root "missing" | `~/.dtech-aidlc/registry.json` | có | có |
| Workflow | Gate policy theo stage (`delegated` / `human`) | `config.json` → `gates` | không | có |
| Workflow | `max_parallel`, `stage_timeout` | `config.json` | không | có |
| Agents | Model cho từng agent (`opus`, `sonnet`, `haiku`, `fable`, `inherit`, hoặc model id đầy đủ) | `config.json` → `agents` (đã có) | chỉ đọc | có |
| AI | AI profile cho `claude -p`: cách xác thực, endpoint, key/token, ánh xạ alias → model id, nút Test | `config.json` → `ai` (không chứa secret); secret trong keychain của OS | không | có |

Hub name hiện trên menu, trong tiêu đề tab trình duyệt và trong bộ chọn Repo của monitor, để phân biệt khi máy có nhiều hub.

### Access token

- **Hiện tại**: `dtech-aidlc monitor` sinh token ngẫu nhiên mỗi lần chạy (16 byte từ `os_random`) và in ra URL `/#token=...` (`rust-cli/monitor/mod.rs:19-27`).
- **v3**: token **cố định** nằm ở `~/.dtech-aidlc/token`, quyền `0600`, sinh lần đầu bằng chính `os_random`. Mở lại app không phải lấy token mới.
- **Lần đầu vào app**: `dtech-aidlc-app serve` in URL kèm `#token=` như hiện tại. Browser giữ token trong `sessionStorage`. Token vẫn chỉ đi trong header `Authorization`, không bao giờ nằm trong link, title hay log (giữ test `token_stays_in_the_header`).
- **Rotate trên Settings**: phải nhập lại token hiện tại để xác nhận. Token cũ hết hiệu lực ngay, mọi tab đang mở phải đăng nhập lại bằng token mới. Token mới **chỉ hiện một lần** kèm nút Copy.
- **CLI tương đương**: `dtech-aidlc-app token show|rotate`, dành cho khi bị khoá khỏi UI.
- **Ranh giới với agent không đổi**: file token nằm ngoài mọi worktree và không truyền vào env của `claude -p`. Thêm deny `Read(~/.dtech-aidlc/token)` và `Bash(dtech-aidlc-app token:*)` vào settings của phiên spawn.

### Ghi setting

- Mọi thay đổi đi qua `PUT /api/settings/<group>`: bearer token + Origin như gate. `core` validate giống CLI hiện có (ví dụ `config::ALIASES` cho model, `owner/repo` đúng định dạng và duy nhất, `path` phải tồn tại, là git repo và có remote trỏ đúng `owner/repo`; lưu không gọi mạng, chỉ nút Check access mới gọi GitHub).
- Mỗi lần lưu ghi audit `{group, key, old, new, actor, at}` vào `<hub>/.dtech-aidlc/settings-audit.jsonl`. **Không ghi giá trị token** vào audit, chỉ ghi "token rotated".
- Đổi gate policy chỉ áp dụng cho các stage **chưa bắt đầu**. Stage đang chạy hoặc đang chờ duyệt giữ policy lúc nó bắt đầu, để không thể hạ gate `human` xuống `delegated` cho một stage đang chờ duyệt.
- Đổi port thì phải khởi động lại `app serve`. UI ghi rõ điều này, không tự khởi động lại.

### Ngoài phạm vi

- Bind ra ngoài localhost hoặc chia sẻ hub qua mạng: không có setting này, `app serve` luôn bind `127.0.0.1`.
- Nhiều token hoặc nhiều user: v3 chỉ có một token cho người dùng trên máy.

## AI endpoint, key và model cho `claude -p`

Hub spawn `claude -p` không có người ngồi trước terminal, nên phải cấu hình sẵn cho nó: gọi model qua đâu, xác thực bằng gì, và dùng model nào. Tất cả nằm ở **Settings → AI**.

### AI profile

Mỗi hub có một hoặc nhiều **profile**, chọn một profile đang dùng. Một profile thuộc một trong ba loại:

| Loại | Dùng khi | Biến môi trường truyền cho `claude -p` | Secret lưu ở |
|---|---|---|---|
| **Machine login** (mặc định) | Máy đã đăng nhập Claude Code (subscription hoặc tài khoản tổ chức) | không truyền gì thêm; `claude` dùng login sẵn có | login của Claude Code (hub không giữ gì) |
| **Anthropic API key** | Dùng API key của Anthropic Console | `ANTHROPIC_API_KEY` | keychain của OS |
| **Custom endpoint** | Gateway hoặc proxy nội bộ (ví dụ LiteLLM, API gateway công ty) | `ANTHROPIC_BASE_URL` + `ANTHROPIC_AUTH_TOKEN` (Bearer) hoặc `ANTHROPIC_API_KEY`, tuỳ gateway | keychain của OS |

- Tên biến môi trường phải được đối chiếu lại với tài liệu Claude Code lúc làm. Plan chỉ chốt cơ chế: runner dựng env cho process spawn từ profile.
- Amazon Bedrock và Google Vertex: **ngoài phạm vi v3**, thêm thành loại profile mới khi có nhu cầu (cơ chế giống, chỉ khác biến môi trường).

### Model

- **Model theo agent** vẫn ở Settings → Agents (`config.json` → `agents`, đã có): alias `opus` / `sonnet` / `haiku` / `fable` / `inherit` hoặc model id đầy đủ như `claude-opus-5-5`.
- **Ánh xạ alias → model id theo profile**: gateway thường đặt tên model khác Anthropic (ví dụ `anthropic.claude-sonnet-5-5`). Mỗi profile có bảng ánh xạ, runner truyền thành `ANTHROPIC_DEFAULT_OPUS_MODEL`, `ANTHROPIC_DEFAULT_SONNET_MODEL`, `ANTHROPIC_DEFAULT_HAIKU_MODEL` (và tương ứng cho `fable` nếu Claude Code hỗ trợ). Để trống thì dùng mặc định của Claude Code.
- **Model mặc định** của profile: dùng cho agent đặt `inherit`.
- Brief của mỗi stage và Monitor ghi rõ **model id thật** đã dùng, không chỉ alias, để telemetry so được chi phí.

### `config.json` của hub (không chứa secret)

```json
{"ai": {
  "active": "corp-gateway",
  "profiles": {
    "machine":      {"kind": "machine"},
    "corp-gateway": {"kind": "endpoint",
                     "base_url": "https://llm-gateway.internal.example/anthropic",
                     "auth": "bearer",
                     "models": {"opus": "claude-opus-5-5", "sonnet": "claude-sonnet-5-5",
                                "haiku": "claude-haiku-5-5"},
                     "default_model": "sonnet"}
  }
}}
```

Secret của profile `corp-gateway` nằm trong keychain, service `dtech-aidlc-hub/<hub-id>/ai/corp-gateway`.

### Spawn `claude -p` với profile

- Runner dựng env **từ đầu**: chỉ các biến cần thiết (PATH, HOME, ...), cộng biến của profile đang dùng. Các biến `ANTHROPIC_*` / `CLAUDE_CODE_*` kế thừa từ shell khởi động `app serve` bị **xoá**, để không vô tình dùng key cá nhân hoặc endpoint khác.
- Secret chỉ đi qua env của process spawn. Không ghi vào worktree, `.claude/settings*.json`, `.git/config`, log, telemetry hay audit.
- Profile đổi giữa chừng: stage đang chạy giữ profile lúc nó bắt đầu; stage sau dùng profile mới. State của intent ghi `ai_profile` + model id cho từng stage.
- Profile lỗi (key sai, endpoint không tới được, model không tồn tại): stage `blocked` với thông báo rõ trên board, không retry vô hạn (dùng chung giới hạn repair của loop).

### Settings → AI (UI)

- Danh sách profile: tên, loại, endpoint, key (che, 4 ký tự cuối), trạng thái lần Test gần nhất, nút **Set active**.
- Form thêm/sửa profile theo loại; nhập key/token chỉ đi một chiều vào keychain (API không bao giờ trả về, chỉ trả 4 ký tự cuối).
- Bảng ánh xạ alias → model id, kèm model mặc định.
- Nút **Test**: gửi một request tối thiểu bằng đúng env mà runner sẽ dùng, báo kết quả cho từng model trong bảng ánh xạ (ok / không có quyền / model không tồn tại) và độ trễ. Chỉ nút này gọi mạng; lưu thì không.
- Hiện cảnh báo nếu profile đang dùng là Machine login nhưng máy chưa đăng nhập Claude Code.
- CLI tương đương: `dtech-aidlc-app ai status|use <profile>|set-key <profile>|remove-key <profile>|test <profile>`.
- Mode 1 không có tab AI: ở Mode 1, người dùng chạy Claude Code tương tác với cấu hình riêng của họ.

### Ghi và audit

- `PUT /api/settings/ai` (bearer + Origin như các setting khác); `core` validate URL (`https://`, trừ `http://127.0.0.1` / `localhost` cho gateway chạy cục bộ), alias hợp lệ, model id đúng định dạng.
- Audit: `ai · active · machine → corp-gateway`, `ai · corp-gateway · key replaced`, `ai · corp-gateway · models.sonnet · old → new`. Không ghi giá trị key/token.

### Ranh giới

- **Ba loại credential, ba đường riêng**:
  - AI key/token → env của `claude -p` (agent cần để chạy).
  - GitHub credential → env của `claude -p` (agent cần để push và mở PR).
  - Board token → **không bao giờ** vào agent, nên agent không approve gate được.
- Agent đọc được env của chính nó, nên về lý thuyết đọc được AI key. Vì vậy khuyến nghị dùng key/token **riêng cho hub**, có giới hạn chi phí và quyền ở phía Console hoặc gateway, thay vì key cá nhân. UI ghi rõ khuyến nghị này cạnh ô nhập key.
- Ngoài phạm vi v3: ngân sách/giới hạn chi phí trong hub (Monitor đã hiện token; giới hạn đặt ở Console/gateway).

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
- **Repo layer**: `.dtech-aidlc/agents|templates/` của các repo trong `repos[]`. Plan và Design chưa biết repo nên chỉ dùng hub layer; từ Build trở đi ghép thêm repo layer của mọi repo ảnh hưởng. Hai repo có heading template trùng nhau thì là lỗi validation như xung đột giữa các tầng. Repo nào đã cài Mode 1 thì extension sẵn có được dùng lại, không phải khai báo lại.
- **Ghép**: standard, rồi hub, rồi repo (cụ thể hơn đứng sau). Brief liệt kê đường dẫn của từng tầng để agent và người duyệt biết hướng dẫn tới từ đâu.
- **Xung đột**: heading của template trùng giữa hai tầng hoặc trùng heading chuẩn thì là lỗi validation, intent không chạy stage đó. Board hiện lỗi để người sửa, không tự chọn bên nào thắng (giữ nguyên tắc "conflicts for human review").
- **Ưu tiên không đổi**: system/developer instruction, ràng buộc bắt buộc của agent chuẩn, template chuẩn và gate của người luôn đứng trên mọi extension.

### Chống agent tự sửa extension

Agent `claude -p` có quyền ghi trong worktree, nên có thể sửa `.dtech-aidlc/agents|templates/` của repo đích và lén thay hướng dẫn cho stage sau.

- Repo layer đọc từ **commit gốc lúc tạo worktree** (`origin/<default_branch>` khi Build bắt đầu; `git show <base>:.dtech-aidlc/agents/<agent>.md`), không đọc từ working copy.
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
