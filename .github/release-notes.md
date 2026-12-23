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
this product. `tap` stands beside your agent's traffic, starts your tool server itself and
passes every byte through, so your application is unchanged. `verify` checks a receipt
using the published reader's own code, so the answer you get is the answer anybody else
gets. The README walks the whole thing with real output.

What is in this release: the MCP tap, recording A2A exchanges from a capture, policy
evaluation in process against your own Cedar bundle, the signed hash chain, `verify`, and
at-least-once delivery to a collector. Measured at 1,000 tool calls a minute for five
minutes: 11 MB of memory and about a millisecond added to a call at the 99th percentile.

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
