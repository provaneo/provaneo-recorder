The recorder writes a signed record of each action an agent takes, beside the agent, on
your own disk. It stands between an MCP client and the server it calls, replays traffic
another tool captured, evaluates your own policy bundle in process, and ships the
receipts to a collector at least once.

Each archive holds the binary, the documentation, the examples and the licence. The
checksums are signed by this repository's release workflow through its own identity, so
the signature says these bytes came from this commit and nothing more.

Verify a receipt with the reader from the format repository:
<https://github.com/provaneo/provaneo-receipt/releases>

macOS is not in this release. Build it from source with `cargo build --release`, which
takes a couple of minutes. INSTALL.md has the steps.
