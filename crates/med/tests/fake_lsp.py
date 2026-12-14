"""A language server that only tells what it was told, for tests/lsp_config.rs.

It is started as `python3 fake_lsp.py NAME`. Each open file gets one
diagnostic from it, whose message is JSON: its name, the init options it was
started with, what it was answered when it asked for its configuration, what
it was sent with didChangeConfiguration, and the commands it was asked to
run. Its one code action is called after it, and runs a command of its own.
Its one completion is its name as a word; asked what else goes with it, it
says a first line that imports the word. It asks to be told of the `.seen`
files that are made or deleted, and tells which it was told of. Once it has
its configuration it has a message shown, and writes a line to its stderr.
"""

import json
import os
import sys

NAME = sys.argv[1]
WORD = NAME.replace("-", "_")
seen = {"name": NAME, "init": None, "asked": None, "pushed": None, "ran": [],
        "watched": []}
files = []


def send(message):
    body = json.dumps(message).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    sys.stdout.buffer.flush()


def read():
    length = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        line = line.strip()
        if not line:
            break
        name, _, value = line.partition(b":")
        if name.lower() == b"content-length":
            length = int(value)
    return json.loads(sys.stdin.buffer.read(length))


def publish():
    for uri in files:
        send({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": uri, "diagnostics": [{
                "range": {"start": {"line": 0, "character": 0},
                          "end": {"line": 0, "character": 1}},
                "severity": 2,
                "message": json.dumps(seen, sort_keys=True),
            }]},
        })


while True:
    message = read()
    if message is None:
        break
    method = message.get("method")
    params = message.get("params") or {}
    if method == "initialize":
        seen["init"] = params.get("initializationOptions")
        send({"jsonrpc": "2.0", "id": message["id"], "result": {"capabilities": {
            "textDocumentSync": 1,
            "codeActionProvider": True,
            "completionProvider": {"resolveProvider": True},
            "executeCommandProvider": {"commands": ["fake.run"]},
        }}})
    elif method == "initialized":
        send({"jsonrpc": "2.0", "id": "config", "method": "workspace/configuration",
              "params": {"items": [{"section": "fake.sub"}, {"scopeUri": "file:///"}]}})
        # Made or deleted (1 | 4), not changed.
        send({"jsonrpc": "2.0", "id": "watch", "method": "client/registerCapability",
              "params": {"registrations": [{
                  "id": "seen-files", "method": "workspace/didChangeWatchedFiles",
                  "registerOptions": {"watchers": [
                      {"globPattern": "**/*.seen", "kind": 5}]},
              }]}})
    elif method is None and message.get("id") == "config":
        seen["asked"] = message.get("result")
        sys.stderr.write("%s is up\n" % NAME)
        sys.stderr.flush()
        send({"jsonrpc": "2.0", "method": "window/showMessage",
              "params": {"type": 2, "message": "hello from %s\nand more" % NAME}})
        send({"jsonrpc": "2.0", "method": "window/logMessage",
              "params": {"type": 4, "message": "%s logs" % NAME}})
        publish()
    elif method == "workspace/didChangeWatchedFiles":
        for change in params["changes"]:
            seen["watched"].append([os.path.basename(change["uri"]), change["type"]])
        publish()
    elif method == "workspace/didChangeConfiguration":
        seen["pushed"] = params.get("settings")
        publish()
    elif method == "textDocument/didOpen":
        files.append(params["textDocument"]["uri"])
        publish()
    elif method == "textDocument/codeAction":
        send({"jsonrpc": "2.0", "id": message["id"], "result": [{
            "title": "from " + NAME,
            "command": {"title": "from " + NAME, "command": "fake.run",
                        "arguments": [NAME]},
        }]})
    elif method == "textDocument/completion":
        send({"jsonrpc": "2.0", "id": message["id"], "result": [
            {"label": WORD, "data": NAME},
        ]})
    elif method == "completionItem/resolve":
        start = {"line": 0, "character": 0}
        send({"jsonrpc": "2.0", "id": message["id"], "result": dict(
            params,
            additionalTextEdits=[{
                "range": {"start": start, "end": start},
                "newText": "use %s;\n" % params["data"].replace("-", "_"),
            }],
        )})
    elif method == "workspace/executeCommand":
        seen["ran"].append(params.get("arguments"))
        send({"jsonrpc": "2.0", "id": message["id"], "result": None})
        publish()
    elif method == "shutdown":
        send({"jsonrpc": "2.0", "id": message["id"], "result": None})
    elif method == "exit":
        break
    elif "id" in message and method is not None:
        send({"jsonrpc": "2.0", "id": message["id"], "result": None})
