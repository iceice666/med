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
Its one completion is its name as a word, with a command to run once it is
put in; asked what else goes with it, it says what it is all about, and a
first line that imports the word. It asks to be told of the `.seen`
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

Asked what would be renamed, it says the first three characters of the
line, by the name "name-of-NAME". Its signature of a call tells how it was
asked: "sigN kind=K char=C again=A after=LAST", where LAST is the first
word of the signature it was told it gave last.

It has one inlay hint, ": T" after the third character of the first line,
with nothing else to it until it is asked for the whole hint: then it has
the edit that writes it there, and its part names the second line.

It has two lenses at the first line: "run NAME #N", N being how many times
it was asked for its lenses, and one that is called "more of NAME" once it
is asked for whole. The first time it is asked, it says afterwards that
its lenses are to be asked for again.

It asks to be told of the `.moved` files that are moved. Told that one is
to be, it has a file made beside it, named after itself, with the two
names in it; told that one was, it tells which.

Asked to format a part of a file, it writes before it which part:
"fmt(LINE:CHARACTER-LINE:CHARACTER)". It does not say it formats a whole
file, and asked to anyway, it never answers, as slang-server does not.
Around a place it sees three parts, each in the next: the character
there, the first three of its line, and the first five. The type at a place is "T-of-NAME", made from the
interface "Super-of-NAME" on the second line, and the class "Sub-of-NAME"
is made from it; each has more tags than one. The first three characters
of the first line lead somewhere: to the second line of the file, which it
says only when asked for the whole link.

Those three characters are also a color to it, all red, half green and no
blue. The first two lines can be folded, and it names a fold of one line
too, which is none. With the cursor in the first three characters of the
first line, they and the first three of the second are to be the same, for
as long as they are letters. After a ";" or a new line is typed it writes
"<;>" or "<nl>" at the start of the line the cursor is on.

It tells the tokens of a part of a file, not of all of one: the first three
characters of the first line of the part are a keyword.

"fake-quiet" says it can do nothing but keep the text, and asked for
code actions anyway, it never answers, as slang-server does not.

"fake-a" says it is rust-analyzer, and every other says it is clangd; each
answers what is asked of that server alone. As rust-analyzer: the macro at
a place is "m-of-NAME" and comes to "fn made_by_NAME() {}"; the page that
tells of a place is "https://example.com/docs/NAME/LINE"; the module of a
place is declared on the second line of the file; the Cargo.toml of a file
is beside it; and one thing can be run at a place, "test by NAME", a cargo
test with a name of two words. Told to read the project again, it says so
as a command it ran, "reloaded", and then that it is not well; told to
build the macros again, "rebuilt", and that it is well again. Given a rule
to make code of one shape into another, it writes "ssr(RULE|N)" where the
first of the N selections it was given starts, or at the start of the file
with none; a rule that starts with "nothing" changes nothing, and one with
no "==>>" in it is an error. As clangd:
the file that goes with one has its name with ".header" for what follows
the last dot.
"""

import json
import os
import sys

NAME = sys.argv[1]
WORD = NAME.replace("-", "_")
seen = {"name": NAME, "init": None, "asked": None, "pushed": None, "ran": [],
        "answered": "nothing yet", "renamed": [],
        "watched": []}
files = []
changes = 0
pulls = 0
signatures = 0
lenses = 0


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
        send({"jsonrpc": "2.0", "id": message["id"], "result": {"serverInfo": {
            "name": "rust-analyzer" if NAME == "fake-a" else "clangd version 1",
        }, "capabilities": {"textDocumentSync": 1} if NAME == "fake-quiet" else {
            "textDocumentSync": 1,
            "codeActionProvider": {"resolveProvider": True},
            "diagnosticProvider": {"identifier": NAME + "-id",
                                   "interFileDependencies": False,
                                   "workspaceDiagnostics": False},
            "completionProvider": {"resolveProvider": True},
            "executeCommandProvider": {"commands": ["fake.run"]},
            "renameProvider": {"prepareProvider": True},
            "inlayHintProvider": {"resolveProvider": True},
            "codeLensProvider": {"resolveProvider": True},
            "documentRangeFormattingProvider": True,
            "selectionRangeProvider": True,
            "typeHierarchyProvider": True,
            "documentLinkProvider": {"resolveProvider": True},
            "colorProvider": True,
            "semanticTokensProvider": {
                "legend": {"tokenTypes": ["keyword"], "tokenModifiers": []},
                "range": True},
            "foldingRangeProvider": True,
            "linkedEditingRangeProvider": True,
            "documentOnTypeFormattingProvider": {
                "firstTriggerCharacter": ";", "moreTriggerCharacter": ["\n"]},
            "workspace": {"fileOperations": {
                "willRename": {"filters": [
                    {"scheme": "file", "pattern": {"glob": "**/*.moved", "matches": "file"}}]},
                "didRename": {"filters": [{"pattern": {"glob": "**/*.moved"}}]},
            }},
            "signatureHelpProvider": {"triggerCharacters": ["("],
                                      "retriggerCharacters": [","]},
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
    elif method == "workspace/willRenameFiles":
        moved = params["files"][0]
        made = moved["oldUri"].rsplit("/", 1)[0] + "/by-%s.txt" % NAME
        start = {"line": 0, "character": 0}
        names = [uri.rsplit("/", 1)[1] for uri in (moved["oldUri"], moved["newUri"])]
        send({"jsonrpc": "2.0", "id": message["id"], "result": {"documentChanges": [
            {"kind": "create", "uri": made, "options": {"ignoreIfExists": True}},
            {"textDocument": {"uri": made, "version": None},
             "edits": [{"range": {"start": start, "end": start},
                        "newText": "%s to %s\n" % tuple(names)}]},
        ]}})
    elif method == "workspace/didRenameFiles":
        for moved in params["files"]:
            seen["renamed"].append([moved["oldUri"].rsplit("/", 1)[1],
                                    moved["newUri"].rsplit("/", 1)[1]])
        publish()
    elif method == "textDocument/codeLens":
        lenses += 1
        first = {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}
        send({"jsonrpc": "2.0", "id": message["id"], "result": [
            {"range": first, "command": {
                "title": "run %s #%d" % (NAME, lenses), "command": "fake.run"}},
            {"range": first, "data": NAME},
        ]})
        if lenses == 1:
            send({"jsonrpc": "2.0", "id": "lenses", "method": "workspace/codeLens/refresh"})
    elif method == "codeLens/resolve":
        send({"jsonrpc": "2.0", "id": message["id"], "result": dict(
            params, command={"title": "more of " + params["data"], "command": "fake.run"})})
    elif method == "textDocument/inlayHint":
        send({"jsonrpc": "2.0", "id": message["id"], "result": [{
            "position": {"line": 0, "character": 3},
            "label": [{"value": ": T"}],
            "data": params["textDocument"]["uri"]}]})
    elif method == "inlayHint/resolve":
        at = params["position"]
        below = {"line": 1, "character": 0}
        send({"jsonrpc": "2.0", "id": message["id"], "result": dict(
            params,
            label=[{"value": ": T", "location": {
                "uri": params["data"], "range": {"start": below, "end": below}}}],
            textEdits=[{"range": {"start": at, "end": at}, "newText": ": T"}],
        )})
    elif method == "textDocument/rangeFormatting":
        start, end = params["range"]["start"], params["range"]["end"]
        send({"jsonrpc": "2.0", "id": message["id"], "result": [{
            "range": {"start": start, "end": start},
            "newText": "fmt(%d:%d-%d:%d)" % (
                start["line"], start["character"], end["line"], end["character"]),
        }]})
    elif method == "textDocument/selectionRange":
        at = params["positions"][0]
        line, character = at["line"], at["character"]

        def part(start, end, parent=None):
            around = {"range": {"start": {"line": line, "character": start},
                                "end": {"line": line, "character": end}}}
            if parent:
                around["parent"] = parent
            return around
        send({"jsonrpc": "2.0", "id": message["id"], "result": [
            part(character, character + 1, part(0, 3, part(0, 5)))]})
    elif method == "textDocument/prepareTypeHierarchy":
        at = {"start": params["position"], "end": params["position"]}
        send({"jsonrpc": "2.0", "id": message["id"], "result": [{
            "name": "T-of-" + NAME, "kind": 5, "tags": [1, 1],
            "uri": params["textDocument"]["uri"],
            "range": at, "selectionRange": at, "data": NAME}]})
    elif method in ("typeHierarchy/supertypes", "typeHierarchy/subtypes"):
        item = params["item"]
        up = method.endswith("supertypes")
        line = 1 if up else 0
        at = {"start": {"line": line, "character": 0},
              "end": {"line": line, "character": 1}}
        send({"jsonrpc": "2.0", "id": message["id"], "result": [{
            "name": ("Super-of-" if up else "Sub-of-") + item["data"],
            "kind": 11 if up else 5, "tags": [1, 1],
            "uri": item["uri"], "range": at, "selectionRange": at}]})
    elif method == "textDocument/documentLink":
        send({"jsonrpc": "2.0", "id": message["id"], "result": [{
            "range": {"start": {"line": 0, "character": 0},
                      "end": {"line": 0, "character": 3}},
            "data": params["textDocument"]["uri"]}]})
    elif method == "documentLink/resolve":
        send({"jsonrpc": "2.0", "id": message["id"], "result": dict(
            params, target=params["data"] + "#L2")})
    elif method == "textDocument/semanticTokens/range":
        send({"jsonrpc": "2.0", "id": message["id"], "result": {
            "data": [params["range"]["start"]["line"], 0, 3, 0, 0]}})
    elif method == "textDocument/documentColor":
        send({"jsonrpc": "2.0", "id": message["id"], "result": [{
            "range": {"start": {"line": 0, "character": 0},
                      "end": {"line": 0, "character": 3}},
            "color": {"red": 1, "green": 0.5, "blue": 0, "alpha": 1}}]})
    elif method == "textDocument/foldingRange":
        send({"jsonrpc": "2.0", "id": message["id"], "result": [
            {"startLine": 0, "endLine": 1}, {"startLine": 1, "endLine": 1}]})
    elif method == "textDocument/linkedEditingRange":
        at = params["position"]
        result = None
        if at["line"] == 0 and at["character"] <= 3:
            result = {"wordPattern": "[A-Za-z]+", "ranges": [
                {"start": {"line": line, "character": 0},
                 "end": {"line": line, "character": 3}} for line in (0, 1)]}
        send({"jsonrpc": "2.0", "id": message["id"], "result": result})
    elif method == "textDocument/onTypeFormatting":
        start = {"line": params["position"]["line"], "character": 0}
        send({"jsonrpc": "2.0", "id": message["id"], "result": [{
            "range": {"start": start, "end": start},
            "newText": "<;>" if params["ch"] == ";" else "<nl>"}]})
    elif method == "textDocument/prepareRename":
        line = params["position"]["line"]
        send({"jsonrpc": "2.0", "id": message["id"], "result": {
            "range": {"start": {"line": line, "character": 0},
                      "end": {"line": line, "character": 3}},
            "placeholder": "name-of-" + NAME}})
    elif method == "textDocument/signatureHelp":
        signatures += 1
        context = params.get("context") or {}
        last = context.get("activeSignatureHelp")
        last = last["signatures"][0]["label"].split()[0] if last else None
        send({"jsonrpc": "2.0", "id": message["id"], "result": {
            "signatures": [{"label": "sig%d kind=%s char=%s again=%s after=%s" % (
                signatures, context.get("triggerKind"), context.get("triggerCharacter"),
                context.get("isRetrigger"), last)}],
            "activeSignature": 0}})
    elif method == "textDocument/codeAction" and NAME == "fake-quiet":
        pass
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
            {"label": WORD, "data": NAME,
             "command": {"title": "done", "command": "fake.run",
                         "arguments": ["after " + WORD]}},
        ]})
    elif method == "completionItem/resolve":
        start = {"line": 0, "character": 0}
        send({"jsonrpc": "2.0", "id": message["id"], "result": dict(
            params,
            documentation={"kind": "markdown", "value": "all about " + params["data"]},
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
    elif method == "rust-analyzer/expandMacro":
        send({"jsonrpc": "2.0", "id": message["id"], "result": {
            "name": "m-of-" + NAME, "expansion": "fn made_by_%s() {}\n\n" % WORD}})
    elif method == "experimental/externalDocs":
        send({"jsonrpc": "2.0", "id": message["id"],
              "result": "https://example.com/docs/%s/%d" % (
                  NAME, params["position"]["line"])})
    elif method == "experimental/parentModule":
        at = {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 3}}
        send({"jsonrpc": "2.0", "id": message["id"], "result": [{
            "targetUri": params["textDocument"]["uri"],
            "targetRange": at, "targetSelectionRange": at}]})
    elif method == "experimental/openCargoToml":
        start = {"line": 0, "character": 0}
        send({"jsonrpc": "2.0", "id": message["id"], "result": {
            "uri": params["textDocument"]["uri"].rsplit("/", 1)[0] + "/Cargo.toml",
            "range": {"start": start, "end": start}}})
    elif method == "experimental/runnables":
        send({"jsonrpc": "2.0", "id": message["id"], "result": [{
            "label": "test by " + NAME, "kind": "cargo",
            "args": {"cwd": "/somewhere", "workspaceRoot": "/elsewhere",
                     "cargoArgs": ["test", "--package", "p"],
                     "executableArgs": ["two words", "--exact"]}}]})
    elif method in ("rust-analyzer/reloadWorkspace", "rust-analyzer/rebuildProcMacros"):
        again = method.endswith("reloadWorkspace")
        seen["ran"].append(["reloaded" if again else "rebuilt"])
        send({"jsonrpc": "2.0", "id": message["id"], "result": None})
        status = {"health": "ok", "quiescent": True}
        if again:
            status = {"health": "warning", "quiescent": True,
                      "message": "%s is not well\nand more" % NAME}
        send({"jsonrpc": "2.0", "method": "experimental/serverStatus", "params": status})
        publish()
    elif method == "experimental/ssr":
        rule, within = params["query"], params["selections"]
        if "==>>" not in rule:
            send({"jsonrpc": "2.0", "id": message["id"], "error": {
                "code": -32602, "message": "Parse error: Cannot find delimiter `==>>`"}})
        elif rule.startswith("nothing"):
            send({"jsonrpc": "2.0", "id": message["id"], "result": {}})
        else:
            at = within[0]["start"] if within else {"line": 0, "character": 0}
            send({"jsonrpc": "2.0", "id": message["id"], "result": {"changes": {
                params["textDocument"]["uri"]: [{
                    "range": {"start": at, "end": at},
                    "newText": "ssr(%s|%d)" % (rule, len(within))}]}}})
    elif method == "textDocument/switchSourceHeader":
        send({"jsonrpc": "2.0", "id": message["id"],
              "result": params["uri"].rsplit(".", 1)[0] + ".header"})
    elif method == "textDocument/formatting":
        pass
    elif method == "shutdown":
        send({"jsonrpc": "2.0", "id": message["id"], "result": None})
    elif method == "exit":
        break
    elif "id" in message and method is not None:
        send({"jsonrpc": "2.0", "id": message["id"], "result": None})
