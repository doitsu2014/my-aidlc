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


def write(text, wait=None):
    """The text word by word; `wait` is a file that has to be there before the last words."""
    words = re.findall(r"\S+\s*", text)
    for i, word in enumerate(words):
        if wait and i == len(words) // 2:
            while not os.path.exists(os.path.join(folder, wait)):
                time.sleep(0.05)
        say({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": word}}})
    say({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}})
    say({"type": "result", "is_error": False, "result": text})


tools = Tools()
names = [f"mcp__hub__{t['name']}" for t in tools.ask("tools/list", {})["tools"]]
say({"type": "system", "subtype": "init", "tools": names, "mcp_servers": [{"name": "hub", "status": "connected"}]})
gate = re.search(r"Approve (\S+)", message)
if gate:
    write(f"I cannot decide gates. The design waits for a person: decide it at `/board/intent/{gate[1]}`.")
elif "task" in message:
    tools.call("propose_action", {"kind": "create_task", "title": "Export times out on large reports", "type": "bug", "repo_hints": ["api"],
                                  "description": "Export stops after 30 s when a report has more than 10,000 rows."})
    write("I prepared a task for it.")
elif "Remember" in message:
    tools.call("propose_memory", {"text": "Prefer small tasks."})
    write("I can remember that.")
else:
    write("The build stopped because the **export test** timed out after 30 s with a report of 10,000 rows.", wait="chat.go")
