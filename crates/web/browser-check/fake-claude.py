"""The fake Claude Code of a session in the hub's terminal. It reads what the launcher gives it: runs the real
`assistant-hook`, starts the real `assistant-link` as the chat mod does, writes a transcript and uses the hub's real tool
server. So hub, launcher, socket and page are the real ones; only this program is not. It proves the screens; what the
real Claude Code does is tested in `tests/claude_contract.rs`.

Started by the fake `claude` of fixture.mjs: fake-claude.py <temp folder> <the arguments of claude>.
A word in the message picks the reply, see `Session.reply`. In the terminal: a line is a message, Esc ends a reply,
`/clear` and `/exit` do what they say."""
import datetime
import glob
import json
import os
import re
import select
import signal
import subprocess
import sys
import termios
import threading
import time
import tty
import uuid

folder, args = sys.argv[1], sys.argv[2:]


def value(name):
    return args[args.index(name) + 1] if name in args else None


SKIPS = "--dangerously-skip-permissions" in args
with open(value("--settings")) as f:
    SETTINGS = json.load(f)
CONFIG = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(os.environ["HOME"], ".claude")
RULE = "─" * 56
REFUSED_AFTER_ESC = "the session was stopped; waiting for a prompt typed in the terminal"

TASK = {"kind": "create_task", "title": "Export times out on large reports", "type": "bug", "repo_hints": ["api"],
        "description": "Export stops after 30 s when a report has more than 10,000 rows."}
REPORT = """Three runs failed this week. Two of them have the same cause.

## Failed runs

| Intent | Stage | Ended | Reason | Session |
|---|---|---|---|---|
| export-the-orders-as-csv | build | 25 Dec, 09:12 | export test timed out after 30 s with a report of 10,000 rows | 6f1c02aa |
| page-the-invoices | test | 24 Dec, 17:40 | export test timed out after 30 s | 91b7de10 |
| rename-orders | deploy | 23 Dec, 11:05 | push refused, no workflow permission | c03a5f7e |

## Run the test on your machine

```bash
cd api
EXPORT_ROWS=10000 cargo test --test export -- --nocapture --test-threads=1 large_report_is_exported
```

- The query reads all rows before it writes the first one.
- See [the test report](https://example.invalid/report) for the full log.

```sql
SELECT id FROM orders;
```
"""
WHY = "The build stopped because the **export test** timed out after 30 s with a report of 10,000 rows."
LOGS = "find ~/app/logs -name '*.log' -mtime +30 -delete"
QUESTION = {"questions": [{"header": "Logs", "question": "How old may a log be?", "multiSelect": False,
                           "options": [{"label": "30 days", "description": "Keeps the last month."}, {"label": "90 days", "description": "Keeps a quarter."}]}]}


def has(name):
    return os.path.exists(os.path.join(folder, name))


def show(text):
    """One or more lines above the input line of the terminal."""
    sys.stdout.write("\r\x1b[K" + text.replace("\n", "\r\n") + "\r\n❯ ")
    sys.stdout.flush()


class Stopped(Exception):
    """The reply was ended by Stop or Esc."""


class Tools:
    """The hub's tool server, which `--mcp-config` names, over its stdio."""

    def __init__(self):
        with open(value("--mcp-config")) as f:
            config = json.load(f)["mcpServers"]["hub"]
        env = {**os.environ, **config.get("env", {})}
        self.server = subprocess.Popen([config["command"], *config["args"]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
        self.last = 0
        self.ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "fake", "version": "1"}})

    def ask(self, method, params):
        self.last += 1
        self.server.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.last, "method": method, "params": params}) + "\n")
        self.server.stdin.flush()
        return json.loads(self.server.stdout.readline())["result"]

    def call(self, name, arguments):
        result = self.ask("tools/call", {"name": name, "arguments": arguments})
        if result.get("isError"):
            raise RuntimeError(f"{name}: {result}")


class Session:
    def __init__(self):
        self.id = value("--resume") or value("--session-id")
        self.lock = threading.RLock()
        self.turn = False
        self.stop_asked = threading.Event()
        self.waiting = None  # the one message that the mod keeps until the turn ends
        self.esc = False
        self.terminal_answer = None  # a list while a prompt is open
        self.tools = None
        self.link = None
        if not has("chat.nomod"):
            self.link = subprocess.Popen([os.environ["DTECH_AIDLC_ASSISTANT_LINK"], "assistant-link"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    # What the hub hears

    def hook(self, event, **more):
        """Runs the hook of the settings with its real input; what it printed."""
        done = self.start_hook(event, **more).communicate()[0]
        return json.loads(done) if done.strip() else {}

    def start_hook(self, event, **more):
        command = SETTINGS["hooks"][event][0]["hooks"][0]["command"]
        running = subprocess.Popen(["sh", "-c", command], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, start_new_session=True)
        mode = "auto" if has("chat.auto") else "bypassPermissions" if SKIPS else "default"
        told = {"session_id": self.id, "transcript_path": self.transcript(), "cwd": os.getcwd(), "permission_mode": mode, "hook_event_name": event, **more}
        running.stdin.write(json.dumps(told))
        running.stdin.close()
        running.stdin = None
        return running

    def say(self, line):
        """As the chat mod does."""
        if not self.link:
            return
        with self.lock:
            try:
                self.link.stdin.write(json.dumps(line) + "\n")
                self.link.stdin.flush()
            except OSError:
                pass

    def transcript(self):
        known = glob.glob(os.path.join(glob.escape(CONFIG), "projects", "*", f"{self.id}.jsonl"))
        project = re.sub(r"[^A-Za-z0-9]", "-", os.getcwd())
        return known[0] if known else os.path.join(CONFIG, "projects", project, f"{self.id}.jsonl")

    def write(self, kind, content, **more):
        os.makedirs(os.path.dirname(self.transcript()), exist_ok=True)
        now = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
        message = {"role": kind, "content": content}
        if kind == "assistant":
            message |= {"id": f"msg_{uuid.uuid4().hex}", "type": "message", "model": "claude-fake", "stop_reason": "end_turn", "usage": {"input_tokens": 1, "output_tokens": 1}}
        row = {"parentUuid": None, "isSidechain": False, "type": kind, "message": message, "uuid": str(uuid.uuid4()), "timestamp": now,
               "sessionId": self.id, "cwd": os.getcwd(), "version": "2.1.352", "userType": "external", **more}
        with open(self.transcript(), "a") as f:
            f.write(json.dumps(row) + "\n")

    # Messages

    def submit(self, number, text):
        """What `$.prompt.submit` does with a message of the chat."""
        with self.lock:
            if self.turn and self.waiting:
                return self.say({"id": number, "drop": "one message already waits"})
            if self.turn:
                self.waiting = (number, text)
                return self.say({"id": number, "waits": True})
            if self.esc:
                return self.say({"id": number, "drop": REFUSED_AFTER_ESC})
            self.turn = True
        if has("chat.silent"):
            # It never says that it took the message.
            self.turn = False
            return None
        threading.Thread(target=self.take, args=(text, number)).start()
        return None

    def type(self, text):
        """A line from the terminal."""
        with self.lock:
            self.esc = False
            if self.turn:
                return show("(a reply runs)")
            self.turn = True
        threading.Thread(target=self.take, args=(text, None)).start()
        return None

    def take(self, text, number):
        self.stop_asked.clear()
        prompt = str(uuid.uuid4())
        told = self.hook("UserPromptSubmit", prompt=text, prompt_id=prompt)
        note = told.get("hookSpecificOutput", {}).get("additionalContext", "")
        if number is not None:
            self.say({"id": number, "entered": text})
        self.say({"turn": True})
        show(("› Prompt from the hub-chat plugin\n" if number is not None else "") + f"❯ {text}")
        self.write("user", text, promptId=prompt, origin={"kind": "human" if number is None else "plugin"})
        with open(os.path.join(folder, "chat.calls"), "a") as log:
            log.write(json.dumps({"text": text, "note": note}) + "\n")
        try:
            self.reply(text, note)
            self.hook("Stop", stop_hook_active=False)
        except Stopped:
            self.write("user", [{"type": "text", "text": "[Request interrupted by user]"}])
            show("  ⎿  Interrupted")
        with self.lock:
            self.turn = False
            self.say({"turn": False})
            kept, self.waiting = self.waiting, None
        if kept:
            self.submit(*kept)

    def stop(self, number):
        with self.lock:
            back, self.waiting = self.waiting, None
            if back:
                self.say({"id": back[0], "back": True})
            ran = self.turn
            self.stop_asked.set()
            self.say({"id": number, "stopped": ran, "held": []})
        if ran:
            # With this file there is a command that Stop could not end.
            self.say({"id": number, "ended": [{"task": "b1", "ok": False}] if has("chat.stuck") else []})

    def escape(self):
        with self.lock:
            if self.turn:
                self.esc = True
                self.stop_asked.set()

    # Replies

    def wait_for(self, name):
        while not has(name):
            self.pause()

    def pause(self, seconds=0.05):
        if self.stop_asked.wait(seconds):
            raise Stopped

    def words(self, text, wait=None):
        """The text line by line, as `MessageDisplay` gives it; `wait` is a file that has to be there before the second half."""
        parts = re.findall(r"[^\n]*\n|[^\n]+", text)
        if len(parts) == 1:
            middle = text.index(" ", len(text) // 2) + 1 if " " in text[len(text) // 2:] else len(text)
            parts = [text[:middle], text[middle:]]
        message, turn, shown = str(uuid.uuid4()), str(uuid.uuid4()), ""
        try:
            for i, part in enumerate(parts):
                if wait and i == len(parts) // 2:
                    self.wait_for(wait)
                self.hook("MessageDisplay", turn_id=turn, message_id=message, index=i, final=i == len(parts) - 1, delta=part)
                shown += part
                self.pause(0.01)
        except Stopped:
            self.write("assistant", [{"type": "text", "text": shown}], isAbortedMidStream=True)
            raise
        self.write("assistant", [{"type": "text", "text": text}])
        show(f"● {text}")

    def use(self, tool, tool_input, asks=True, seconds=0.0):
        """One tool call with its hooks; false when a person denied it."""
        number = f"toolu_{uuid.uuid4().hex}"
        known = {"tool_name": tool, "tool_input": tool_input, "tool_use_id": number}
        self.write("assistant", [{"type": "tool_use", "id": number, "name": tool, "input": tool_input}])
        self.hook("PreToolUse", **known)
        allowed = tool_input if SKIPS or not asks else self.ask(known)
        if allowed is None:
            self.write("user", [{"type": "tool_result", "tool_use_id": number, "is_error": True, "content": "The user doesn't want to proceed with this tool use."}])
            return None
        detail = allowed.get("command") or allowed.get("file_path") or ""
        show(f"● {tool}({detail})")
        if seconds:
            self.pause(seconds)
        self.hook("PostToolUse", **{**known, "tool_input": allowed, "tool_response": {}})
        self.write("user", [{"type": "tool_result", "tool_use_id": number, "content": "ok"}])
        return allowed

    def ask(self, known):
        """A permission prompt or a question: open in the terminal and, by its hook, in the chat. The first answer counts."""
        tool_input = known["tool_input"]
        if "questions" in tool_input:
            question = tool_input["questions"][0]
            options = [o["label"] for o in question["options"]]
            head = question["question"]
        else:
            options = ["Yes", "No"]
            head = f"{known['tool_name']} command\n\n  {tool_input.get('command') or tool_input.get('plan', '')}\n\nDo you want to proceed?"
        lines = [f"{'❯' if i == 0 else ' '} {i + 1}. {o}" for i, o in enumerate(options)]
        show("\n".join([RULE, head, *lines, "", "  enter a number to answer · esc to cancel"]))
        self.terminal_answer = []
        hook = self.start_hook("PermissionRequest", **{k: known[k] for k in ("tool_name", "tool_input")})
        try:
            while hook.poll() is None and not self.terminal_answer:
                self.pause()
            if not self.terminal_answer:
                told = hook.stdout.read()
                answer = json.loads(told)["hookSpecificOutput"]["decision"] if told.strip() else None
                if answer:
                    return answer.get("updatedInput", tool_input) if answer["behavior"] == "allow" else None
            # Without an answer of the hub it stays open here.
            while not self.terminal_answer:
                self.pause()
            chosen = self.terminal_answer[0]
            if "questions" in tool_input:
                return {**tool_input, "answers": {head: options[chosen - 1]}}
            return tool_input if chosen == 1 else None
        finally:
            self.terminal_answer = None
            if hook.poll() is None:
                os.killpg(hook.pid, signal.SIGKILL)

    def reply(self, text, note):
        images = re.findall(r"/\S+?\.(?:png|jpe?g|webp)", note)
        if images:
            if "Ignore" not in text:
                for image in images:
                    self.use("Read", {"file_path": image}, asks=False)
            return self.words(f"I see {len(images)} image{'s' if len(images) > 1 else ''}. The card covers the second column.")
        gate = re.search(r"Approve (\S+)", text)
        if gate:
            return self.words(f"I cannot decide gates. The design waits for a person: decide it at `/board/intent/{gate[1]}`.")
        if "Fail" in text:
            if "after" in text:
                self.words("I looked at the first run.")
            self.write("assistant", [{"type": "text", "text": "API Error: 529 overloaded"}], isApiErrorMessage=True, error="overloaded")
            show("● API Error: 529 overloaded")
            return self.hook("StopFailure", error="overloaded", error_details="529 overloaded")
        if "Think" in text:
            self.wait_for("chat.first")
            return self.words("One gate waits for you.")
        if "report" in text:
            return self.words(REPORT)
        if "logs" in text:
            self.words("I will remove the files that are older than 30 days.")
            done = self.use("Bash", {"command": LOGS, "description": "Delete the old logs"})
            return self.words("12 files are deleted." if done else "I left the files as they are.")
        if "Ask me" in text:
            done = self.use("AskUserQuestion", QUESTION)
            return self.words(f"I will use: {', '.join(done.get('answers', {}).values())}." if done else "Then I do nothing.")
        if "Plan it" in text:
            done = self.use("ExitPlanMode", {"plan": "1. Read the export test. 2. Make the query smaller."})
            return self.words("I start with the first step." if done else "I keep planning.")
        if "hello.txt" in text:
            self.words("I will create the folder and then the file.")
            self.use("Bash", {"command": "mkdir -p ~/spike-test"}, asks=False, seconds=0 if has("chat.go") else 3600)
            return self.words("Done. `~/spike-test/hello.txt` exists and has one line.")
        if "explain" in text:
            # A proposal, and then a reply that goes on, so it can be stopped.
            self.propose(text)
            return self.words("I prepared it. The cause is that the export reads all rows before it writes the first one.", wait="chat.go")
        if "task" in text or "Remember" in text:
            self.propose(text)
            return self.words("I can remember that." if "Remember" in text else "I prepared a task for it.")
        return self.words(WHY, wait="chat.go")

    def propose(self, text):
        self.tools = self.tools or Tools()
        if "Remember" in text:
            self.tools.call("propose_memory", {"text": "Prefer small tasks."})
        else:
            self.tools.call("propose_action", TASK)

    # The life of the session

    def begin(self, source):
        self.hook("SessionStart", source=source, model="claude-fake")

    def clear(self):
        self.hook("SessionEnd", reason="clear")
        self.id = str(uuid.uuid4())
        self.begin("clear")
        show("(no content)")

    def end(self):
        self.hook("SessionEnd", reason="prompt_input_exit")
        if self.tools:
            self.tools.server.kill()
        if self.link:
            self.link.kill()

    def listen(self):
        for line in self.link.stdout:
            message = json.loads(line)
            if message.get("stop"):
                self.stop(message["id"])
            else:
                self.submit(message["id"], message["text"])


def key():
    """One key: a character, or "esc"; "" for what has no meaning here."""
    char = os.read(0, 1)
    if char != b"\x1b":
        while True:
            try:
                return char.decode()
            except UnicodeDecodeError:
                char += os.read(0, 1)
    if not select.select([0], [], [], 0.1)[0]:
        return "esc"
    os.read(0, 16)
    return ""


def first_question(title, lines, yes):
    """A question of Claude Code before its session starts; only the terminal can answer it."""
    sys.stdout.write("\r\n".join([RULE, title, *lines, "", "❯ No, exit", f"  {yes}", "", "enter y to confirm · esc to cancel", ""]))
    sys.stdout.flush()
    while True:
        pressed = key()
        if pressed == "y":
            return
        if pressed == "esc":
            raise SystemExit(1)


def main():
    before = termios.tcgetattr(0)
    tty.setcbreak(0)
    try:
        if has("chat.trust"):
            first_question(" Trust this folder?", [" ~/.dtech-aidlc/assistant"], "Yes, I trust this folder")
        if has("chat.warns") and SKIPS:
            first_question(" WARNING: Claude Code running in Bypass Permissions mode", [" By proceeding, you accept all responsibility for actions taken", " while running in this mode."], "Yes, I accept")
        session = Session()
        if session.link:
            threading.Thread(target=session.listen, daemon=True).start()
        session.begin("resume" if "--resume" in args else "startup")
        show("\n".join([" Claude Code v2.1.352", " ~/.dtech-aidlc/assistant", ""]))
        line = ""
        while True:
            pressed = key()
            if pressed == "esc":
                session.escape()
            elif pressed in ("\r", "\n"):
                typed, line = line.strip(), ""
                if session.terminal_answer is not None:
                    if typed.isdigit():
                        session.terminal_answer.append(int(typed))
                elif typed == "/exit":
                    return session.end()
                elif typed == "/clear":
                    session.clear()
                elif typed:
                    session.type(typed)
            elif pressed in ("\x7f", "\b"):
                line = line[:-1]
                sys.stdout.write("\b \b")
                sys.stdout.flush()
            elif pressed.isprintable() and pressed:
                line += pressed
                sys.stdout.write(pressed)
                sys.stdout.flush()
    finally:
        termios.tcsetattr(0, termios.TCSANOW, before)


main()
# The threads of a reply that still runs do not keep the program.
os._exit(0)
