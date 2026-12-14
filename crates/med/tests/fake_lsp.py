"""A language server that only tells what it was told, for tests/lsp_config.rs.

It is started as `python3 fake_lsp.py NAME`. Each open file gets one
diagnostic from it, whose message is JSON: its name, the init options it was
started with, what it was answered when it asked for its configuration, what
it was sent with didChangeConfiguration, and the commands it was asked to
run, and a second diagnostic, "old name", with all a diagnostic can have: a
source and a code, a page to read, tags, and another place it is about. It
has a code action called after it, which runs a command of its own; a fix,
which fake-b says is the one to prefer; and, when asked for it by its kind,
one that organizes imports. The last two come without their edit, which is
a first line that it says when asked for the whole action.
Its one completion is its name as a word; asked what else goes with it, it
says a first line that imports the word. It asks to be told of the `.seen`
files that are made or deleted, and tells which it was told of. Once it has
its configuration it has a message shown, and writes a line to its stderr.
It then asks whether to go on, with the answers "yes", which has more to it
than its title, and "no", and tells what it was answered.

Asked for the diagnostics of a file, it gives one that tells how it was
asked: "pulled by NAME (IDENTIFIER): pull N after PREVIOUS as ID", where ID
names the text by how many times it changed, and PREVIOUS is the ID it was
told it gave last. The first time it is asked it gives up, and says to ask
again; told the ID it would give, it says nothing changed. A command it runs
counts as a change to the text, and it then says its diagnostics are to be
asked for again.
"""

import json
import os
import sys

NAME = sys.argv[1]
WORD = NAME.replace("-", "_")
seen = {"name": NAME, "init": None, "asked": None, "pushed": None, "ran": [],
        "answered": "nothing yet",
        "watched": []}
files = []
changes = 0
pulls = 0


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
            }, {
                "range": {"start": {"line": 0, "character": 0},
                          "end": {"line": 0, "character": 3}},
                "severity": 4,
                "message": "old name\nuse the new one",
                "source": NAME,
                "code": 7,
                "codeDescription": {"href": "https://example.com/" + NAME},
                "tags": [1, 2],
                "relatedInformation": [{
                    "location": {"uri": uri, "range": {
                        "start": {"line": 0, "character": 1},
                        "end": {"line": 0, "character": 2}}},
                    "message": "named here by " + NAME,
                }],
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
            "codeActionProvider": {"resolveProvider": True},
            "diagnosticProvider": {"identifier": NAME + "-id",
                                   "interFileDependencies": False,
                                   "workspaceDiagnostics": False},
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
        send({"jsonrpc": "2.0", "id": "question", "method": "window/showMessageRequest",
              "params": {"type": 3, "message": "go on, %s?\nor not" % NAME,
                         "actions": [{"title": "yes", "more": NAME},
                                     {"title": "no"}]}})
        publish()
    elif method is None and message.get("id") == "question":
        seen["answered"] = message.get("result")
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
    elif method == "textDocument/didChange":
        changes += 1
    elif method == "textDocument/diagnostic":
        pulls += 1
        current = "%s-%d" % (NAME, changes)
        previous = params.get("previousResultId")
        if pulls == 1:
            send({"jsonrpc": "2.0", "id": message["id"], "error": {
                "code": -32802, "message": "not now",
                "data": {"retriggerRequest": True}}})
        elif previous == current:
            send({"jsonrpc": "2.0", "id": message["id"], "result": {
                "kind": "unchanged", "resultId": current}})
        else:
            send({"jsonrpc": "2.0", "id": message["id"], "result": {
                "kind": "full", "resultId": current, "items": [{
                    "range": {"start": {"line": 0, "character": 0},
                              "end": {"line": 0, "character": 1}},
                    "severity": 3,
                    "message": "pulled by %s (%s): pull %d after %s as %s" % (
                        NAME, params.get("identifier"), pulls, previous, current),
                }]}})
    elif method == "textDocument/codeAction":
        only = params["context"].get("only")
        actions = [{
            "title": "fix by " + NAME, "kind": "quickfix.fake",
            "isPreferred": NAME == "fake-b", "data": NAME,
        }]
        if only is None:
            actions.insert(0, {
                "title": "from " + NAME,
                "command": {"title": "from " + NAME, "command": "fake.run",
                            "arguments": [NAME]},
            })
        elif "source.organizeImports" in only:
            # With one of a kind that was not asked for.
            actions.append({
                "title": "organize by " + NAME, "kind": "source.organizeImports",
                "data": NAME,
            })
        send({"jsonrpc": "2.0", "id": message["id"], "result": actions})
    elif method == "codeAction/resolve":
        start = {"line": 0, "character": 0}
        did = "organized" if params["kind"].startswith("source") else "fixed"
        send({"jsonrpc": "2.0", "id": message["id"], "result": dict(
            params,
            edit={"changes": {files[0]: [{
                "range": {"start": start, "end": start},
                "newText": "%s by %s\n" % (did, params["data"]),
            }]}},
        )})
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
        changes += 1
        send({"jsonrpc": "2.0", "id": "refresh",
              "method": "workspace/diagnostic/refresh"})
    elif method == "shutdown":
        send({"jsonrpc": "2.0", "id": message["id"], "result": None})
    elif method == "exit":
        break
    elif "id" in message and method is not None:
        send({"jsonrpc": "2.0", "id": message["id"], "result": None})
