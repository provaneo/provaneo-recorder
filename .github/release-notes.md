Connect it to your agent. It writes a signed receipt for each tool call that goes through
it. Anyone can check that receipt offline, with no account.

Download the archive for your machine, unpack it, and you have one file. Then three
commands:

```
provaneo-recorder init --fail-mode open --when-full keep-oldest --for your-username
provaneo-recorder tap --config recorder.toml -- <the command your agent already uses>
provaneo-recorder verify
```

`init` sets the folder up and asks for the two choices that have no default anywhere in
this product. `tap` starts your tool server itself and passes every message through
unchanged, so your application does not change. `verify` checks a receipt using the
published reader's own code, so the answer you get is the answer anybody else gets. The
README walks the whole thing with real output.

## Why 0.1.1

**This release fixes a defect in 0.1.0 that could put a false statement in a receipt.**

0.1.0 let you set up a tap with `--fail-mode closed`. That choice means an action is refused
when your rules cannot be evaluated, and a tap can never refuse anything, so the action went
ahead while every receipt recorded `fail_mode: "closed"` beside `decision: "not_evaluated"`.
Somebody reading those receipts would reasonably conclude the action had been stopped. That
is the one kind of mistake this product cannot afford, so the pair is now refused: `init`
will not write it, and the recorder will not start with it.

**Who is affected.** Only a folder set up with `--fail-mode closed`, or a `recorder.toml`
edited to say `fail_mode = "fail_closed"` with `shape = "tap"`. If yours says `fail_open`,
nothing in your receipts was ever wrong and you can upgrade at your leisure. If it says
`fail_closed`, your past receipts are still genuine records of calls that really happened
and they still check out, but their policy block overstates what would have happened to a
call your rules could not cover. Change the file to `fail_mode = "fail_open"` and this
version will start; leave it and it will refuse and tell you why.

Three descriptions in the documentation were also stronger than the code. The tap does add
time, measured rather than waved away. If the recorder is killed, your tool server survives
but the agent's connection through it does not, so the agent restarts its server as it would
after any crash. And a receipt lost because traffic outran the writer leaves no gap in the
chain, unlike one lost because the spool filled, which is what anchoring is for.

0.1.0 stays published. Nothing is deleted.

What is in this release: the MCP tap, recording A2A exchanges from a capture, policy
evaluation in process against your own Cedar bundle, the signed hash chain, `verify`, and
at-least-once delivery to a collector. Measured at 1,000 tool calls a minute for five
minutes: 11 MB of memory, and 1.25 ms added to a call at the 99th percentile, with the
method and the machine in docs/load.md.

What is not: the sidecar, gateway and library shapes, and public anchoring of a chain,
which is why a receipt's `inclusion` line reads `not yet anchored`.

Each archive holds the binary, the documentation, the examples and the licence. The
checksums are signed by this repository's release workflow through its own identity, so
the signature says these bytes came from this commit and nothing more.

macOS is not in this release, because GitHub gives this organisation no Mac machine.
Build it from source with `cargo build --release`, which takes a couple of minutes.
INSTALL.md has the steps.

The record's format, its specification and its conformance vectors live in
<https://github.com/provaneo/provaneo-receipt>.
