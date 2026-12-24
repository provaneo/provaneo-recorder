Connect it to your agent. It writes a signed receipt for each tool call that goes through
it. Anyone can check that receipt offline, with no account.

Download the archive for your machine and unpack it. The program is one file, with the
documentation and a few examples beside it. Then three commands:

```
provaneo-recorder init --fail-mode open --when-full keep-oldest --for your-username
provaneo-recorder tap --config recorder.toml -- <the command your agent already uses>
provaneo-recorder verify
```

Or `provaneo-recorder read` in place of the last one, for the same receipt in sentences.

`init` sets the folder up and asks for the two choices that have no default anywhere in
this product. `tap` starts your tool server itself and passes every message through
unchanged, so your application does not change. `verify` checks a receipt using the
published reader's own code, so the answer you get is the answer anybody else gets. The
README walks the whole thing with real output.

## What is new in 0.1.2

**A receipt now reads as sentences, for anybody who does not read hashes.**

```
provaneo-recorder read
```

It takes the same arguments as `verify`, runs the same checks on the same receipt, and
exits the same way. Instead of a column of verdicts it prints what happened: which agent
asked which server to run which tool, who it was acting for, what your rules decided, how
the call ended, and whether the signature and the chain hold. The codes sit underneath in a
short block, so a sentence can still be traced to a field.

It is written to be exact about the three things a reader is most likely to assume wrongly:

- The person is **declared, not checked**. A name in a receipt says who was named, not who
  was at the keyboard, and the view says so every time it prints one.
- A rule in **observed mode stopped nothing**. Where your rules would have refused a call
  that went ahead, the view says both halves of that in the same breath.
- **Argument values are not in the receipt at all**, only a fingerprint of them, so no view
  of a receipt can tell you which file, which account or how much.

When a receipt fails its checks, the warning is printed first, above the description, and
the description is then labelled as what the receipt claims rather than what happened. A
record that cannot be trusted must not read as a reassuring story.

`verify` is unchanged. Its output is still the published reader's output, line for line,
because the answer you get has to be the answer anybody else gets.

Nothing in the receipt format changed in this release, so receipts written by 0.1.0 and
0.1.1 read with this version and check out exactly as before.

## Why 0.1.1 exists, kept here because it matters

0.1.1 fixed a defect in 0.1.0 that could put a false statement in a receipt: a tap set up
with `--fail-mode closed` recorded `fail_mode: "closed"` beside `decision: "not_evaluated"`
while the action went ahead, which a reader would take as the action having been stopped.
That pair is refused from 0.1.1 onward. If a `recorder.toml` of yours still says
`fail_mode = "fail_closed"` with `shape = "tap"`, change it to `fail_open` and this version
will start; leave it and it refuses and tells you why. Receipts written before the fix are
genuine records of calls that really happened and still check out; only their policy block
overstates what would have happened to a call your rules could not cover.

Earlier releases stay published. Nothing is deleted.

What is in this release: the MCP tap, recording A2A exchanges from a capture, policy
evaluation in process against your own Cedar bundle, the signed hash chain, `verify`,
`read`, and at-least-once delivery to a collector. Measured at 1,000 tool calls a minute
for five minutes: 11 MB of memory, and 1.25 ms added to a call at the 99th percentile,
with the method and the machine in docs/load.md.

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
