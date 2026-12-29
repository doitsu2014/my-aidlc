"""The fake `claude` of a reply of the Assistant. It has the tools of the hub's real tool server, as the
`init` event must show them, and answers by a word in the message. Started by the fake `claude` of
fixture.mjs: fake-chat.py <temp folder> <the arguments of claude>."""
import json
import os
import re
import subprocess
import sys
import time

folder, args = sys.argv[1], sys.argv[2:]
message = sys.stdin.read()
images = 0
if "--input-format" in args:
    # One user message: the images first, then the text.
    content = json.loads(message)["message"]["content"]
    images = sum(1 for part in content if part["type"] == "image")
    message = "".join(part["text"] for part in content if part["type"] == "text")
with open(os.path.join(folder, "chat.calls"), "a") as log:
    log.write(json.dumps({"images": images, "text": message, "model": args[args.index("--model") + 1] if "--model" in args else None}) + "\n")


def say(event):
    print(json.dumps(event), flush=True)


class Tools:
    """The tool server that `--mcp-config` names, over its stdio."""

    def __init__(self):
        config = json.loads(args[args.index("--mcp-config") + 1])["mcpServers"]["hub"]
        env = {**os.environ, **config["env"]}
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
            raise SystemExit(f"{name}: {result}")
        return result["content"][0]["text"]


def wait_for(name):
    while not os.path.exists(os.path.join(folder, name)):
        time.sleep(0.05)


def fail(why):
    say({"type": "result", "is_error": True, "result": why})


def write(text, wait=None):
    """The text word by word; `wait` is a file that has to be there before the last words."""
    words = re.findall(r"\S+\s*", text)
    for i, word in enumerate(words):
        if wait and i == len(words) // 2:
            wait_for(wait)
        say({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": word}}})
    say({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}})
    say({"type": "result", "is_error": False, "result": text})


tools = Tools()
names = [f"mcp__hub__{t['name']}" for t in tools.ask("tools/list", {})["tools"]]
say({"type": "system", "subtype": "init", "tools": names, "mcp_servers": [{"name": "hub", "status": "connected"}]})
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
TASK = {"kind": "create_task", "title": "Export times out on large reports", "type": "bug", "repo_hints": ["api"],
        "description": "Export stops after 30 s when a report has more than 10,000 rows."}

if images:
    write(f"I see {images} image{'s' if images > 1 else ''}. The card covers the second column.")
    raise SystemExit
# "Run for 2 s: <command>": a command for the hub's machine with this time limit.
command = re.search(r"Run for (\d+) s: (.+)", message)
ended = re.search(r"Read the result of host command (\d+)", message)
gate = re.search(r"Approve (\S+)", message)
if command:
    tools.call("propose_action", {"kind": "host_command", "command": command[2].strip(), "limit_s": int(command[1]), "reason": "Shows what you asked for."})
    write("I propose one command. It runs only if you confirm it.")
elif ended:
    result = json.loads(tools.call("host_result_read", {"proposal": int(ended[1])}))
    write(f"The command ended as {result['state']}. It printed: {result['output'].split()[0]}")
elif gate:
    write(f"I cannot decide gates. The design waits for a person: decide it at `/board/intent/{gate[1]}`.")
elif "Fail" in message:
    if "after" in message:
        say({"type": "assistant", "message": {"content": [{"type": "text", "text": "I looked at the first run."}]}})
    fail("529 overloaded")
elif "Think" in message:
    wait_for("chat.first")
    write("One gate waits for you.")
elif "report" in message:
    write(REPORT)
elif "explain" in message:
    # A proposal, and then a reply that goes on, so it can be stopped.
    tools.call("propose_memory", {"text": "Prefer small tasks."}) if "Remember" in message else tools.call("propose_action", TASK)
    write("I prepared it. The cause is that the export reads all rows before it writes the first one.", wait="chat.go")
elif "task" in message:
    tools.call("propose_action", TASK)
    write("I prepared a task for it.")
elif "Remember" in message:
    tools.call("propose_memory", {"text": "Prefer small tasks."})
    write("I can remember that.")
else:
    write("The build stopped because the **export test** timed out after 30 s with a report of 10,000 rows.", wait="chat.go")
