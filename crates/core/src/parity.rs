//! The CLI and web parity table (P3b R10, spec §4): every board route, the CLI command that does
//! the same thing, and the core function both call. `route` is the path pattern (`*` for an id
//! segment); `body` names the body variant when one route has several (`""` otherwise); `cli` is
//! the command prefix `dtech-aidlc help` must contain (`none` when there is no CLI command).

pub struct Row {
    pub method: &'static str,
    pub route: &'static str,
    pub body: &'static str,
    pub cli: &'static str,
    pub core_fn: &'static str,
}

const fn row(
    method: &'static str,
    route: &'static str,
    body: &'static str,
    cli: &'static str,
    core_fn: &'static str,
) -> Row {
    Row {
        method,
        route,
        body,
        cli,
        core_fn,
    }
}

pub const ROWS: &[Row] = &[
    row(
        "GET",
        "/api/settings/general",
        "",
        "settings general",
        "hub::general",
    ),
    row(
        "PUT",
        "/api/settings/general",
        "",
        "settings general",
        "hub::set_general",
    ),
    row(
        "GET",
        "/api/settings/workflow",
        "",
        "settings workflow",
        "hub::workflow",
    ),
    row(
        "PUT",
        "/api/settings/workflow",
        "",
        "settings workflow",
        "hub::set_workflow",
    ),
    row("GET", "/api/settings/repos", "", "repos", "repos::list_hub"),
    row(
        "PUT",
        "/api/settings/repos",
        "add",
        "repos add",
        "repos::add_hub",
    ),
    row(
        "PUT",
        "/api/settings/repos",
        "edit",
        "repos edit",
        "repos::edit_hub",
    ),
    row(
        "PUT",
        "/api/settings/repos",
        "delete",
        "repos delete",
        "repos::delete_hub",
    ),
    row(
        "POST",
        "/api/settings/repos/check",
        "",
        "repos check",
        "repos::check",
    ),
    row("GET", "/api/settings/ai", "", "ai status", "ai::view"),
    row(
        "PUT",
        "/api/settings/ai",
        "active",
        "ai use",
        "ai::set_active",
    ),
    row(
        "PUT",
        "/api/settings/ai",
        "profile",
        "ai profile set",
        "ai::upsert_profile",
    ),
    row(
        "PUT",
        "/api/settings/ai",
        "delete",
        "ai profile delete",
        "ai::delete_profile",
    ),
    row(
        "PUT",
        "/api/settings/ai",
        "key",
        "ai set-key",
        "ai::set_key",
    ),
    row(
        "PUT",
        "/api/settings/ai",
        "remove_key",
        "ai remove-key",
        "ai::remove_key",
    ),
    row(
        "POST",
        "/api/settings/ai/test",
        "",
        "ai test",
        "runner_loop::ai_test",
    ),
    row(
        "POST",
        "/api/settings/ai/models",
        "",
        "ai models",
        "ai_models::fetch",
    ),
    row(
        "POST",
        "/api/settings/ai/login",
        "",
        "none",
        "claude_login::start",
    ),
    row(
        "GET",
        "/api/settings/ai/login",
        "",
        "none",
        "claude_login::poll",
    ),
    row(
        "DELETE",
        "/api/settings/ai/login",
        "",
        "none",
        "claude_login::cancel",
    ),
    row(
        "GET",
        "/api/settings/tools",
        "",
        "none",
        "toolbox::versions",
    ),
    row(
        "POST",
        "/api/settings/tools/install",
        "",
        "none",
        "toolbox::Toolbox::start",
    ),
    row(
        "GET",
        "/api/settings/agents",
        "",
        "config model",
        "ai::agents_view",
    ),
    row(
        "PUT",
        "/api/settings/agents",
        "model",
        "config model",
        "config::set",
    ),
    row(
        "PUT",
        "/api/settings/agents",
        "reload",
        "config reload",
        "config::set",
    ),
    row(
        "GET",
        "/api/settings/github",
        "",
        "github status",
        "github::view",
    ),
    row(
        "PUT",
        "/api/settings/github",
        "method",
        "github method",
        "github::set_method",
    ),
    row(
        "PUT",
        "/api/settings/github",
        "token",
        "github set-token",
        "github::set_token",
    ),
    row(
        "PUT",
        "/api/settings/github",
        "remove_token",
        "github remove-token",
        "github::remove_token",
    ),
    row(
        "PUT",
        "/api/settings/github",
        "switch",
        "github switch",
        "github::switch_account",
    ),
    row(
        "PUT",
        "/api/settings/github",
        "logout",
        "github logout",
        "github::logout_account",
    ),
    row(
        "POST",
        "/api/settings/github/test",
        "",
        "github test",
        "github::test",
    ),
    row(
        "POST",
        "/api/settings/github/login",
        "",
        "github login --device",
        "device_login::start",
    ),
    row(
        "GET",
        "/api/settings/github/login",
        "",
        "github login --device",
        "device_login::poll",
    ),
    row(
        "DELETE",
        "/api/settings/github/login",
        "",
        "github login --device",
        "device_login::cancel",
    ),
    row(
        "GET",
        "/api/extensions",
        "",
        "extensions list",
        "extension::listing",
    ),
    row(
        "GET",
        "/api/extensions/*/*",
        "",
        "extensions show",
        "extension::detail",
    ),
    row(
        "PUT",
        "/api/extensions/hub/*/*",
        "",
        "extensions save",
        "extension::save_hub",
    ),
    row("PUT", "/api/extensions/repo/*/*", "", "none", "none"),
    row(
        "POST",
        "/api/intents/*/retry",
        "",
        "intent retry",
        "runner::retry",
    ),
    row(
        "POST",
        "/api/intents/*/run",
        "",
        "intent run",
        "runner::run",
    ),
    row(
        "POST",
        "/api/intents/*/gate",
        "approve",
        "approve",
        "intent::gate",
    ),
    row(
        "POST",
        "/api/intents/*/gate",
        "reject",
        "reject",
        "intent::gate",
    ),
    row(
        "POST",
        "/api/intents/*/gate",
        "back",
        "back",
        "intent::gate_back",
    ),
    row(
        "POST",
        "/api/intents/*/followup",
        "",
        "start",
        "task::add_followup",
    ),
    row(
        "GET",
        "/api/intents/*/ci-failure",
        "",
        "none",
        "pr_status::ci_failure",
    ),
    row(
        "POST",
        "/api/intents/*/pause",
        "",
        "intent pause",
        "runner::pause",
    ),
    row(
        "POST",
        "/api/intents/*/resume",
        "",
        "intent resume",
        "runner::resume",
    ),
    row(
        "POST",
        "/api/intents/*/answer",
        "",
        "intent answer",
        "runner::answer",
    ),
    row("POST", "/api/intents/*/back", "", "back", "runner::go_back"),
    row("POST", "/api/intents/*/close", "", "close", "ship::close"),
    row(
        "POST",
        "/api/intents/*/commit",
        "",
        "intent commit",
        "ship::commit_push",
    ),
    row(
        "POST",
        "/api/intents/*/pr",
        "",
        "intent pr",
        "ship::open_pr",
    ),
    row(
        "POST",
        "/api/intents/*/ship",
        "",
        "intent ship",
        "ship::ship_close",
    ),
    row(
        "PUT",
        "/api/intents/*/model",
        "",
        "intent model",
        "intent::set_model",
    ),
    row(
        "POST",
        "/api/intents/*/ci",
        "",
        "status",
        "pr_status::attach",
    ),
    row("GET", "/api/intents", "", "status", "intent::status"),
    row(
        "GET",
        "/api/intents/*/removal",
        "",
        "intent remove",
        "removal::plan",
    ),
    row(
        "POST",
        "/api/intents/*/remove",
        "",
        "intent remove",
        "removal::remove",
    ),
    // The same commits are in the repo: `git log aidlc/<id>`.
    row(
        "GET",
        "/api/intents/*/commits",
        "",
        "none",
        "changes::commits",
    ),
    row(
        "GET",
        "/api/intents/*/commits/*/*",
        "",
        "none",
        "changes::patch",
    ),
    // The screenshots are files in the intent's `proof` folder.
    row("GET", "/api/intents/*/proof/*", "", "none", "proof::list"),
    row("GET", "/api/intents/*/proof/*/*", "", "none", "proof::read"),
    // Stage files are files in the intent's folder; `report` sends an edited one to its gate.
    row(
        "GET",
        "/api/intents/*/artifacts/*",
        "",
        "none",
        "intent::artifact",
    ),
    row(
        "PUT",
        "/api/intents/*/artifacts/*",
        "",
        "report",
        "stage_edit::save",
    ),
    // The mockups are files in the intent's `mockups` folder.
    row("GET", "/api/intents/*/mockups", "", "none", "mockups::list"),
    row(
        "GET",
        "/api/intents/*/mockups/*",
        "",
        "none",
        "mockups::read",
    ),
    // The CLI reads the same readable log file directly (`tail -f`).
    row("GET", "/api/intents/*/log", "", "none", "runner::live"),
    row(
        "GET",
        "/api/intents/*/session",
        "",
        "session",
        "session_live::view",
    ),
    row(
        "POST",
        "/api/intents/*/compact",
        "",
        "session",
        "session_live::request_compact",
    ),
    row("GET", "/api/intents/*", "", "status", "intent::detail"),
    // `top`, `free` and `df` in a terminal.
    row("GET", "/api/resources", "", "none", "host_stats::read"),
    // The Assistant is a page: a command would give agents a way to confirm its proposals.
    row("GET", "/api/assistant", "", "none", "assistant::messages"),
    row(
        "POST",
        "/api/assistant/messages",
        "",
        "none",
        "assistant::add_sent",
    ),
    row(
        "POST",
        "/api/assistant/stop",
        "",
        "none",
        "terminal::Session::handle",
    ),
    row(
        "POST",
        "/api/assistant/permissions/*",
        "",
        "none",
        "terminal_link::allow",
    ),
    row(
        "POST",
        "/api/assistant/actions/*",
        "",
        "none",
        "assistant::confirm",
    ),
    row(
        "POST",
        "/api/assistant/chats/*/delete",
        "",
        "none",
        "assistant_run::delete_chat",
    ),
    row(
        "GET",
        "/api/assistant/memory",
        "",
        "none",
        "assistant::memory",
    ),
    row(
        "POST",
        "/api/assistant/memory",
        "",
        "none",
        "assistant::add_memory",
    ),
    row(
        "PUT",
        "/api/assistant/memory/*",
        "",
        "none",
        "assistant::edit_memory",
    ),
    row(
        "POST",
        "/api/assistant/memory/*/delete",
        "",
        "none",
        "assistant::remove_memory",
    ),
    row(
        "POST",
        "/api/assistant/memory/clear",
        "",
        "none",
        "assistant::clear_memory",
    ),
    // Terminal view. Only `dtech-aidlc terminal on` turns it on; the route refuses that.
    row(
        "GET",
        "/api/assistant/terminal",
        "",
        "terminal",
        "terminal::settings",
    ),
    row(
        "PUT",
        "/api/assistant/terminal",
        "on",
        "terminal",
        "terminal::turn_off",
    ),
    row(
        "PUT",
        "/api/assistant/terminal",
        "skip_permissions",
        "none",
        "terminal::set_skip",
    ),
    row(
        "POST",
        "/api/assistant/terminal/open",
        "",
        "none",
        "terminal_pty::Shell::open",
    ),
    row(
        "POST",
        "/api/assistant/terminal/close",
        "",
        "none",
        "terminal_pty::Shell::close",
    ),
    row(
        "POST",
        "/api/assistant/terminal/input",
        "",
        "none",
        "terminal_pty::Shell::write",
    ),
    row(
        "POST",
        "/api/assistant/terminal/claude",
        "",
        "none",
        "terminal::enter",
    ),
    row(
        "GET",
        "/api/assistant/terminal/stream",
        "",
        "none",
        "terminal_pty::Shell::output",
    ),
    // Images are added on a page, where a person sees them and the notice.
    row("GET", "/api/images/*", "", "none", "images::read"),
    row(
        "POST",
        "/api/images/chat",
        "",
        "none",
        "images::store_draft",
    ),
    row(
        "POST",
        "/api/images/task",
        "",
        "none",
        "images::store_draft",
    ),
    row("GET", "/api/tasks", "", "task list", "task::list"),
    row("GET", "/api/tasks/*", "", "task show", "task::detail"),
    row("POST", "/api/tasks", "", "task new", "task::new"),
    row(
        "POST",
        "/api/tasks/*/intents",
        "",
        "start",
        "task::add_intent",
    ),
    row("POST", "/api/tasks/*/done", "", "task done", "task::done"),
    // A help for the form. In a terminal a person has `claude` itself.
    row(
        "POST",
        "/api/tasks/*/suggest-title",
        "",
        "none",
        "runner_loop::ask_once",
    ),
    row("PUT", "/api/tasks/*", "", "task edit", "task::update"),
    row(
        "GET",
        "/api/tasks/*/deletion",
        "",
        "task delete",
        "task_deletion::plan",
    ),
    row(
        "POST",
        "/api/tasks/*/delete",
        "",
        "task delete",
        "task_deletion::delete",
    ),
    row(
        "GET",
        "/api/settings/registry",
        "",
        "registry",
        "home::roots",
    ),
    row(
        "PUT",
        "/api/settings/registry",
        "remove",
        "registry remove",
        "home::remove_missing",
    ),
    row(
        "GET",
        "/api/settings/access",
        "",
        "port",
        "home::saved_port",
    ),
    row(
        "PUT",
        "/api/settings/access",
        "port",
        "port",
        "home::set_port",
    ),
    row(
        "PUT",
        "/api/settings/access",
        "rotate",
        "token rotate",
        "home::rotate_token",
    ),
];

/// Each non-GET method of each `(route, allow)` with no row of the same method and route, as
/// `"<METHOD> <route>"`: a web write the CLI cannot do.
pub fn missing(routes: &[(&str, &str)], rows: &[Row]) -> Vec<String> {
    let mut out = Vec::new();
    for (route, allow) in routes {
        for method in allow.split(", ").filter(|m| *m != "GET") {
            if !rows.iter().any(|r| r.method == method && r.route == *route) {
                out.push(format!("{method} {route}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parity_missing_reports_gap() {
        let routes = [
            ("/api/settings/general", "GET, PUT"),
            ("/api/x", "PUT"),
            ("/api/settings/github/login", "GET, POST, DELETE"),
        ];
        assert_eq!(missing(&routes, ROWS), ["PUT /api/x"]);
        assert_eq!(missing(&[("/api/y", "GET")], ROWS), Vec::<String>::new());
    }
}
