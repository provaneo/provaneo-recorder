# Connect your app

Your agent already names the tool server it calls, somewhere in a configuration file.
Put the recorder in front of that command and the agent keeps working as before,
with a signed receipt written for each tool call that goes through it.

Here is the whole change. One entry, before and after.

```json
"files": {
  "command": "npx",
  "args": ["-y", "@modelcontextprotocol/server-filesystem", "/Users/dana/Documents"]
}
```

```json
"files": {
  "command": "/Users/dana/provaneo/provaneo-recorder",
  "args": [
    "tap", "--config", "/Users/dana/provaneo/recorder.toml", "--",
    "npx", "-y", "@modelcontextprotocol/server-filesystem", "/Users/dana/Documents"
  ]
}
```

The rule, in one line: the recorder becomes the command, and everything that used to be
the command and its arguments moves after `--`, in the same order.

Use full paths for the recorder and for `recorder.toml`. An app starts a tool server from
whatever folder the app itself was started in, which is rarely yours, so a relative path
is the most common reason this does not work first time.

That is the connection. The rest of this page is where to find the file, and what to do
when something does not look right.

## If the entry has a `url` instead of a `command`

Then your app connects to a tool server already running somewhere else, and there is no
command to put the recorder in front of. Put it in front of the address instead:

```
provaneo-recorder gateway --config recorder.toml \
  --listen 127.0.0.1:8930 --upstream https://tools.example.com
```

Then change the `url` in your app's own entry to `http://127.0.0.1:8930/mcp`, keeping
whatever path the server used. Everything else stays as it is, headers included: the
recorder forwards them untouched, so an API key your app sends still reaches the server.
[docs/gateway.md](gateway.md) covers what is recorded and what is not.

## Who this does not work for yet

- **An agent that calls tools in its own code.** If the agent imports a library and calls
  it directly, the call never passes through a tool server, so the recorder never sees it.
  The [README](../README.md) says the same thing under "What it can and cannot see".

That is a real gap, not an oversight. The recorder records what goes through it.

## Before you edit anything

Set up a folder once, and note the two full paths you will need.

```
provaneo-recorder init --dir ~/provaneo --tenant your-name \
  --fail-mode open --when-full keep-oldest --for your-username
```

That writes `recorder.toml`, the signing key and `trust-root.json`. `--for` is the name
that appears in every receipt as the person the agent acted for. It is recorded as given,
not checked against anything, and leaving it out records that nobody was named.

## Where the file is

| App | File to open |
| --- | --- |
| Claude Desktop | macOS `~/Library/Application Support/Claude/claude_desktop_config.json`, Windows `%APPDATA%\Claude\claude_desktop_config.json`, Linux `~/.config/Claude/claude_desktop_config.json` |
| Claude Code | `.mcp.json` in the project folder (tested on Windows) |
| VS Code | `.vscode/mcp.json` in the workspace, or the `mcp.json` in your user profile (tested on Windows) |
| Cursor | `.cursor/mcp.json` in the project, or `~/.cursor/mcp.json` for every project |

Two notes on that table, because the detail bites.

The top-level key is not the same everywhere. Most apps use `mcpServers`. VS Code's own
format uses `servers` instead, so do not paste an entry between the two without checking
which one the file already has. Whichever it is, the `command` and `args` inside the entry
work the same way. Claude Desktop's file may have no `mcpServers` key at all; where it does
not, add it as a new top-level key rather than looking for it.

**Two of these have been tested by us, and two have not.** Claude Code on Windows was run
end to end against `.mcp.json` exactly as described here, with full paths: it listed the
tools, called one, and the receipt for that call checks out. VS Code on Windows was run the
same way against `.vscode/mcp.json`, with the `servers` key and full paths: the recorder
started, the receipt it writes at startup checks out, and a tool call made from the
editor's own chat was recorded and checks out too. One honest note on that receipt, because
it is the kind of thing this product exists to be careful about: the agent it names is what
the client calls itself, so it shows a client identifying as VS Code's agent host, not an
independent proof of which program ran. Claude Desktop and Cursor are not on that list, and
their paths here are what each app's own documentation gives. The change is the same in all
four. If one of them does something different,
[tell us](https://github.com/provaneo/provaneo-recorder/issues) and this page gets fixed.

A call that Claude Desktop had been set up to make on Windows was recorded and the receipt
checks out, but it is not listed as tested and the difference is worth saying.
Claude Desktop builds the agent name out of whatever you called the entry in
claude_desktop_config.json and adds a prefix, so the receipt named the tool server
rather than the app, at a version that reads like a default. Nothing in it says Claude
Desktop. VS Code reports its own agent host at its own version, which is weak evidence of
which program ran but is at least evidence.
Here there is none, so the honest statement is that a client in some local agent mode made
the call. Expect that name, and do not read it as the app identifying itself.

Claude Desktop also started the server twice when it launched, so two configuration
receipts before your first call are normal rather than a sign of anything wrong.

## Any other app

If your app starts a tool server by running a command, it works, whatever the file is
called. Find the entry that names the server, then apply the one rule above: the recorder
becomes the command, the old command and its arguments move after `--`.

If the app takes a single command line rather than a command and a list of arguments, it
is the same change written differently:

```
/Users/dana/provaneo/provaneo-recorder tap --config /Users/dana/provaneo/recorder.toml -- npx -y @modelcontextprotocol/server-filesystem /Users/dana/Documents
```

## If you start the server from your own code

When your own program launches the tool server, change what it launches. Where you have

```
spawn("node", ["server.mjs"])
```

run the recorder instead, with the same command after `--`:

```
spawn("/Users/dana/provaneo/provaneo-recorder",
      ["tap", "--config", "/Users/dana/provaneo/recorder.toml", "--", "node", "server.mjs"])
```

The recorder speaks the protocol on stdin and stdout and passes everything through
untouched, so your client code does not change at all. `examples/session.mjs` in this
repository does exactly this with the official client library.

## How to tell it is working

Restart the app, then ask the agent to do something that uses the tool. VS Code needs no
restart: by its own documentation the entry in `mcp.json` gains a **Start** link above it,
and it also starts the first time chat asks for one of the tools. Afterwards:

```
provaneo-recorder verify --config ~/provaneo/recorder.toml
```

It prints what it checked and ends with a verdict. A receipt the recorder just wrote
reads `canonical ok`, `signature valid`, and exits 0.

For the same receipt in sentences rather than codes, which is the version to show somebody
who is not an engineer:

```
provaneo-recorder read --config ~/provaneo/recorder.toml
```

You can also just look. `~/provaneo/receipts.jsonl` gains one line per tool call, plus one
line written at startup that records the choices you made. If the file is empty after the
agent has used the tool, the recorder is not in the path: check that you saved the file,
restarted the app, used full paths, and in VS Code that the folder is trusted.

The recorder keeps stdout for the protocol, so its own notes go to the app's error log.
In Claude Desktop that is `mcp-server-NAME.log`, in `~/Library/Logs/Claude` on macOS and
`%APPDATA%\Claude\logs` on Windows.

## When it does not start

- **VS Code: nothing happens at all and there is no error.** A folder opened in Restricted
  Mode will not start a tool server, and says nothing about it, so `receipts.jsonl` never
  appears. Trust the folder: the banner's **Manage**, then **Trust**. Check this first in
  VS Code, because nothing in the app points at it.
- **Nothing happens and the tool disappears from the app.** The app could not start the
  recorder. Almost always a path: use the full path to the binary, and on Windows include
  `.exe`.
- **The tool server itself does not start.** Launchers like `npx` are scripts rather than
  programs on Windows. Write the full file name, `npx.cmd`, and its full path if that is
  still not found.
- **`No such file or directory` naming the key or the spool.** `recorder.toml` holds paths
  relative to itself, so this means the file was moved away from the folder `init` made.
  Pass the full path to `--config`.
- **It refuses to start and names a choice.** The recorder has no default for what happens
  when your rules cannot be evaluated, or when the spool fills. It says both choices in
  plain words and exits. That is deliberate.

## How to undo it

Put the entry back as it was: the recorder's own command and the two arguments before `--`
come out, and what follows becomes the command and its arguments again. Restart the app.

Nothing else was changed. The receipts stay where they are and remain checkable, and the
folder `init` wrote can be deleted whenever you want. Deleting the signing key means no
further receipts can be written for that tenant, so keep it if you intend to carry on.
