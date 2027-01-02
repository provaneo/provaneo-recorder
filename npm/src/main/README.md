# Provaneo recorder

A signed, checkable record of what your agent did, written as it happens.
Free and open source, Apache-2.0. No account and no key from us: recording, checking and
reading a receipt reach no network at all, and nothing leaves your machine unless you turn
on shipping or anchoring yourself.

An agent is a program you gave a job to, that uses tools on its own to get it done. A tool
call is one thing the agent actually did with a tool: sent a message, moved a file, made a
refund. This package installs one program. It sits between your agent and its tools, and
writes down each call that passes through it.

Each call it writes down becomes a receipt: one record of one tool call. A receipt is
signed, which means stamped with a key that only you hold, so a later change to the record
shows up.

You do not need an agent of your own to try this. The package carries a small tool server
you can point the recorder at, and step 2 names it.

The tool your agent called probably wrote a log line. That line says what the tool did. It
does not say which agent asked, who the agent was acting for, what it was allowed to do at
that moment, or whether a word of the record has been changed since.

**Connect it to your agent. It writes a signed receipt for each tool call that goes through
it. Anyone can check that receipt offline, with no account.**

Three words carry it: connect, record, check.

## Install

```
npm install -g provaneo-recorder
```

Or run it without installing anything:

```
npx provaneo-recorder --version
```

This package carries a prebuilt binary. Nothing is downloaded and nothing is compiled when
you install it: each supported machine has its own package holding one binary, declared as
an optional dependency, and your package manager fetches only the one that matches. There
are no install scripts, so the package installs unchanged under npm 12, which does not run
them by default.

## Try it in five minutes

**1. Set the folder up.**

```
provaneo-recorder init --fail-mode open --when-full keep-oldest --for your-username \
  --tenant acme
```

It writes three files in the current folder: `recorder.toml` with what you chose,
`keys/tenant.private`, which is the signing key and which nobody else needs, and
`trust-root.json`, the public half, which you hand to anybody checking a receipt.

Two choices have no default anywhere in this product, because both decide what happens to
somebody else's traffic and somebody else's evidence. Run `init` with neither flag and it
prints both questions and stops. The pair above is the safe one to try: nothing is ever
blocked, and no history is overwritten.

`--for` is who the agent is acting for, in whatever your own systems call them. It is what
you declare, not an identity the recorder checked, because the protocol carries no human
identity at all. Leave it out and every receipt honestly says nobody was named.

**2. Put the recorder in front of the tools.** Your agent already names a command for its
tool server. Put the recorder in front of it, with your own command after the `--`:

```
provaneo-recorder tap --config recorder.toml -- node server.mjs
```

If you have no tool server of your own yet, this package carries one, and a client that
drives it. You need both: the echo server is a server and answers nobody until a client
speaks to it, so pointing the tap at it alone records the configuration receipt and nothing
else. Run the client instead and it writes real receipts. After a global install:

```
node "$(npm root -g)/provaneo-recorder/examples/session.mjs" provaneo-recorder recorder.toml
```

After installing it into a project, the path is
`node_modules/provaneo-recorder/examples/session.mjs`. Either way it runs a short session —
initialise, list the tools, then three calls, one refused and one for a tool that does not
exist — through the recorder in front of the echo server, and you can read the receipts
back in step 4. It can be run from any directory: it finds the echo server beside itself.

**3. Run your agent as you normally would.** Each recorded tool call prints one line.

**4. Check a receipt.**

```
provaneo-recorder verify
provaneo-recorder read
```

`verify` runs the same checks anybody else would run. `read` prints the same receipt and
the same checks in plain words.

## Putting it in an app's configuration

A client that keeps its tool servers in a configuration file names a command. The recorder
becomes the command, and whatever was the command and its arguments moves after `--`, in
the same order:

```json
{
  "command": "provaneo-recorder",
  "args": ["tap", "--config", "/full/path/to/recorder.toml", "--", "node", "/full/path/to/server.mjs"]
}
```

Use full paths for the binary and for `recorder.toml`. An app starts a server from its own
folder, and a relative path is the most common first failure.

On Windows, write `provaneo-recorder.cmd` and its full path. A command installed by npm is
a script there, and the recorder does not search `PATHEXT` for you.

`docs/connecting-your-app.md` in this package names the file to open for Claude Desktop,
Claude Code, VS Code and Cursor, and says how to undo the change. It works only where the
app starts the tool server by running a command. An entry with a `url` has no command to
stand in front of, and an agent that calls tools inside its own code never goes through a
server at all.

## Which machines this runs on

| Machine | Package installed |
| --- | --- |
| Linux x64 | `@provaneo/recorder-linux-x64` |
| Linux arm64 | `@provaneo/recorder-linux-arm64` |
| Windows x64 | `@provaneo/recorder-win32-x64` |
| Windows arm64 | `@provaneo/recorder-win32-arm64` |

Both Linux binaries are statically linked against musl, so they start on a distribution of
any age.

**There is no macOS build in this version.** On macOS the command says so and points at
the source, which compiles with a stable Rust toolchain. Nothing silently does the wrong
thing, and nothing is left half installed.

## What this adds to a tool call

The command this package installs is a small Node wrapper that starts the binary and gives
back its exit status. Standard input, output and error are inherited, so your agent's
traffic goes to the binary's own file descriptors and no bytes pass through Node. The
wrapper costs one process start, once per session rather than once per call: 27.1 ms
through the command this package installs against 1.0 ms for the binary called directly,
averaged over 30 runs of `--version` on the machine the package was built on.

What the recorder itself adds to a call is measured in `docs/load.md`, and the wrapper is
not in that path: at 1,000 calls a minute through the tap, added median 0.79 ms, p95
0.85 ms, p99 1.15 ms.

## The binaries are the published ones

Each binary in this package is byte for byte the binary inside the matching archive on
[the vVERSION_TAG release page](https://github.com/provaneo/provaneo-recorder/releases/tag/vVERSION_TAG).
You can check that yourself: unpack the archive for your machine, and compare SHA-256
digests with the file under `node_modules`.

| Machine | SHA-256 of the binary |
| --- | --- |
| Linux x64 | `SHA_LINUX_X64` |
| Linux arm64 | `SHA_LINUX_ARM64` |
| Windows x64 | `SHA_WIN32_X64` |
| Windows arm64 | `SHA_WIN32_ARM64` |

## What it does not do

The recorder records what goes through it. It does not see a call an agent makes any other
way. The person a receipt names is what you declared at setup, not an identity the recorder
checked. A receipt proves what happened, not that it was safe to happen.

## More

- Source, full documentation and release archives:
  [github.com/provaneo/provaneo-recorder](https://github.com/provaneo/provaneo-recorder)
- The receipt format and the standalone checker:
  [github.com/provaneo/provaneo-receipt](https://github.com/provaneo/provaneo-receipt)
- [provaneo.com](https://provaneo.com)

Apache-2.0.
