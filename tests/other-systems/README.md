# Other systems

What this answers: does the archive somebody downloads today start, record and check on the
system they put it on, in front of the tool servers they already use.

Nothing here builds from source. A release that will not start is still a release, and
building it again on the machine that produced it cannot show that.

## The two jobs

`server-linux` takes the published Linux archive and runs `run-checks.sh` inside each
distribution, with the container network off, so a pass also says the recorder needs nothing
fetched. The checks are: it starts, `init` writes a usable folder, a fail mode a tap cannot
honour is refused and leaves nothing behind, a real stdio session is recorded, the receipts
name the tools and who the agent acts for, `verify` reports a valid signature and a
contiguous chain, `read` prints its sentences, and an edited receipt is caught with
signature invalid and exit 1.

The session is driven against `mcp-stub.sh`, a tool server written in POSIX shell. It exists
so the test needs nothing installed on the system under test: no Node, no package manager,
no network. What it answers is canned, but the traffic, the parsing and the receipts are
real.

`tool-servers` is the other half. It runs the same published archive on an ordinary runner
in front of real, pinned tool servers, drives one real call through each with
`mcp-probe.mjs`, and asserts that the receipt names that tool, that server and a successful
outcome. Only servers that run with no account and no secret are on the list. A pinned
version means a renamed tool shows up here as a failure with a version to point at:
`@modelcontextprotocol/server-everything` dropped `add` in favour of `echo` between 2.4 and
2.5, and a floating version would have hidden that behind a passing run.

## Running it yourself

    tests/other-systems/fetch-release.sh "" linux-x86_64 kit
    cp tests/other-systems/run-checks.sh tests/other-systems/mcp-stub.sh \
       tests/other-systems/session.jsonl kit/
    docker run --rm --network none -v "$PWD/kit:/kit" -w /kit \
      alpine:3.21 /bin/sh /kit/run-checks.sh /kit

Swap the image for any of the ones in the workflow. With no Docker, the same script runs
against an extracted root filesystem under `chroot`, which is how it was first rehearsed.

## What is not covered, and why

- **arm64 Linux.** That archive exists and nothing here runs it. These runners are x86_64,
  so an arm64 claim would rest on a cross-check rather than on a run.
- **Tool servers that need an account, a key or a running database.** Out by choice: a test
  that needs a secret is a test that breaks for everybody who forks this repository.
- **Windows and macOS.** The release workflow starts each of those archives on its own
  machine. The systems here are the ones a server runs.
