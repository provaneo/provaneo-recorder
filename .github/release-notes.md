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

## The files in this release

<!-- files: this list is checked against the files actually published, and the release
     fails if the two differ. Keep one file a line and nothing else inside the markers. -->
<!-- files:begin -->
- `provaneo-recorder-<version>-linux-x86_64.tar.gz`
- `provaneo-recorder-<version>-linux-arm64.tar.gz`
- `provaneo-recorder-<version>-windows-x86_64.zip`
- `provaneo-recorder-<version>-windows-arm64.zip`
- `SHA256SUMS`
- `SHA256SUMS.sigstore.json`
- `provaneo-recorder-<version>-sbom.cdx.json`
<!-- files:end -->

There is no Mac archive in this release, and the sections further down about earlier
versions describe files that only those releases carried. On a Mac, build from source,
which is one command.

`init` sets the folder up and asks for the two choices that have no default anywhere in
this product. `tap` starts your tool server itself and passes every message through
unchanged, so your application does not change. `verify` checks a receipt using the
published reader's own code, so the answer you get is the answer anybody else gets. The
README walks the whole thing with real output.

## What is new in 0.1.11

**`read` said a refused call had not been blocked.** `read` is the view for somebody who
is not an engineer, and for a call too large to read that your settings refused, it said
your rules were not evaluated so nothing was blocked. The call had been blocked: it was
refused with a 413 and the server never saw it. The receipt itself was right in both
directions and still is, and so was `verify`; it was the sentence that contradicted it,
which is worse in that view than in any other, because the reader cannot check the fields
underneath. Both sentences now lead with the body being too large to read, which is the
reason for everything else on the receipt, and then say which way the call went.

Behind it, the sentence is no longer worked out from the decision alone. A refused call
and a forwarded one carry the same decision, and only the outcome tells them apart. Every
combination of decision, outcome, mode and code the recorder can write is now checked
against one question: does the sentence agree with the receipt about whether the call was
stopped. That is 600 combinations, and the check also found a second pair that would have
read the wrong way round.

## What is new in 0.1.10

**This release carries everything that was meant to go out as 0.1.9, which was never
published.** Nothing was ever released under that version: the build failed before it
could publish anything, so no file, checksum or signature has ever existed for it. The
tag is left where it is rather than moved, because a version pointing at one commit
should not later point at another. What follows describes the program in this release.

**What stopped 0.1.9.** This release fixes the release steps, not the recorder. The
recorder's compiler version is now fixed in the repository so that everyone building it
uses the same one, and the step that prepares a Linux build was preparing a different
one, so the two Linux downloads could not be built at all. The Windows downloads were
never affected. The step now names the compiler it is preparing and then checks that the
preparation worked, rather than reporting success and leaving the build to discover
otherwise.

## What is new in 0.1.9, and is in this release

**A call too large to read now leaves a receipt.** A send whose body is larger than the
gateway reads is not understood, so your rules cannot be evaluated for it, and your fail
mode decides whether it is refused or forwarded. Until now neither case left a record.
Refused, you could not afterwards show that anything had been refused. Forwarded, which
is what the open fail mode does, the call went ahead with nothing written about it at
all, and that is the worse of the two: an action nobody can account for is the one thing
this program exists to prevent. Both now write a receipt saying only what was seen. The
tool is `unknown`, because it is. There is no fingerprint of the arguments and no
argument names, because the body was never read and inventing either would be this
program making something up. The decision is `not_evaluated`, with the reason naming the
cause and your fail mode, beside the identifier and digest of the rules that never got to
see the call. A refused call is recorded as failed, because this program is what failed
it; a forwarded one is recorded as `unknown`, because it reached the agent and nobody here
watched how it went.

**Steps for rebuilding a download yourself, and an honest result.** You can check a
download's checksum and its signature, and both tell you the file is the one we published.
Neither tells you it came from the source you can read. `docs/reproducing-a-build.md` has
the steps for building it yourself, and says plainly what happened when we tried: two
builds of this commit still differ, in ways that are not caused by the build path, and we
have not yet found the cause. So this release makes NO claim that you can rebuild it and
match our bytes. The page is a method and a record of what we measured, not a promise, and
it stays that way until a release exists whose binary somebody can rebuild. The archives
are now built deterministically, with sorted entries and every file carrying the commit's
own time, which is one of the reasons removed rather than a result.

**The sending token can expire.** Set `ship.token_endpoint` and the recorder exchanges the
token in your file for one scoped to your tenant and to submitting receipts, good for an
hour and renewed before it runs out, so a copy of a token that leaks stops working on its
own. Off unless you set it, and it never falls back to sending the long-lived token when a
renewal fails: that failure is waited out like an unreachable ledger and your receipts stay
where they are. It does not protect the long-lived token, which still sits in a file on
your machine and is what asks for each short-lived one.

**The rules example models all five kinds of thing a rule can see**, rather than three,
with one rule about an estate and one about a server, neither naming a tool. The shipping
guide no longer describes the shipper's place in the file as a byte offset, which it
stopped being in 0.1.8, and one refusal message that trailed off mid-sentence is whole.

## What is new in 0.1.8

**Two of these could have cost you records or let a call past your rules. If you run 0.1.7
or earlier, update.**

**A full receipt store stopped shipping, silently.** When the store filled up and your
overflow policy dropped the oldest receipts, the file was rewritten from the front. The
shipper kept its place in that file as a position in bytes, so after a rewrite it was
pointing into the middle of receipts it had never sent, and every run after that reported
an empty store and sent nothing. Those receipts stayed on the machine and never reached
your ledger. The shipper now keeps its place by the chain's own sequence number, which
survives a rewrite, and an older marker is read once and converted. Where the file turns
out to be shorter than the old marker, everything still in it is sent again rather than
skipped; the receiving side has always discarded duplicates by receipt identifier.

**A caller could get past your rules by padding a request.** A gateway does not read a
body larger than its cap, because a component standing beside somebody else's agent must
not grow to fit whatever arrives. A body it has not read is a body it cannot understand,
so such a call was forwarded without being put to your rules at all. It is now the fail
mode's business, as any call your rules cannot be evaluated for is: with `fail_closed` it
is refused and never reaches the agent, and with `fail_open` it is forwarded, as that
setting says, and reported to you as a call that went past unread.

**Settings that promised something they did not do.** `overflow = "stop"` said, in the
guide and on screen, that it stops traffic in a shape that stands in its path. It stopped
recording and kept forwarding. A gateway or sidecar now refuses calls once it can no
longer record, which is what that setting is for, and a tap still forwards because a tap
cannot refuse a call. `fail_closed` is refused outside enforced mode instead of being
printed as a guarantee that nothing could keep. And `validate` now reads every file a
start would read, so it can no longer call a configuration valid that the recorder then
refuses.

**`verify` and `read` no longer pass a receipt they could not check.** With no trust root
they printed that the signature could not be checked and exited successfully, so a person
read the truth and a script was told the receipt had passed. They now refuse, and say
where the file belongs.

**Rules can be written about an estate, and a bundle can be signed.** The entity model now
carries the estate and the server as entities of their own, with the tool inside them, so
a rule about an estate goes on being true for a tool nobody had added when it was written.
And `provaneo-recorder policy --bundle rules/ --sign-with <key>` signs a bundle;
`policy.public_key` makes the recorder check that signature before it uses the rules.
Enforced mode will not start without one, because rules nobody signed are rules anyone who
can write to the directory can change.

**A receipt now says which adapter read the call**, as `action.adapter`, `mcp/1` or
`a2a/1`. It is versioned apart from the binary, because a protocol revision can change what
an adapter observes while nothing else changes, and somebody comparing two receipts needs
to know which of the two read the call. Nothing else about a receipt moves, and the
published reader covers the new member with the signature like any other.

**The token that ships receipts can now expire.** Until now one bearer token travelled with
every batch for as long as the process ran, so a copy of it read off a terminal, kept in a
proxy's log or left in a crash report went on working. Set `ship.token_endpoint` and the
recorder exchanges that token for one scoped to the tenant and to submitting receipts, good
for an hour and renewed five minutes before it runs out. Any ledger that offers such an
exchange can be used: a request carrying the long-lived token and the tenant, answered with
a token and the seconds it is good for, is the whole of it. The setting is off unless you
set it, so nothing about an existing installation changes. Two things it deliberately does
not do: it does not protect the long-lived token, which still sits in the file and is what
asks for each short-lived one, and it never falls back to sending the long-lived token when
a renewal fails. A failed renewal is waited out like an unreachable ledger and your receipts
stay where they are.

The tenant's private key is now written readable by its owner alone, and the recorder says
so when a file holding a secret can be read by other accounts on the machine.

## What is new in 0.1.7

**You can now ask a question of your own records.** A receipt carries the names of a
call's arguments and one fingerprint of all of them, and no value, which is what lets you
hand one to an outsider. It also means a question like "how many of last month's writes
went to the payroll folder" cannot be answered from receipts at all, because the folder is
not in them.

A selector closes that on your terms. In `recorder.toml` you declare which argument may
contribute a fact, what it is called, and how it is reduced on the way in:

```toml
[[selector]]
name = "size"
from = "amount"
transform = "bucket"
buckets = [100, 1000]

[[selector]]
name = "account"
from = "account_id"
transform = "hash"
key_file = "keys/facets.key"
```

Nothing is declared by default and nothing is recorded unless you declare it. `hash` is a
keyed hash under a key you hold, never a bare digest, because a bare digest of an account
number is guessed back in seconds. `bucket` records which interval a number fell in.
Neither can be read back to a value, so `size` answers the question above while telling a
reader nothing about any single call. `prefix` and `enumerate` are also there and both
reveal part of the value by design: `docs/configuration.md` says which is which in those
words rather than leaving you to find out. The configuration receipt at the start of each
run names the facets declared and carries a digest of the declaration, so a reader can see
when it changed, and `read` explains each facet in a sentence.

**You can watch it with the tools you already run.** A `[telemetry]` section turns on two
independent things: the recorder's own counters on an endpoint you scrape, in the text
format a Prometheus-compatible scraper reads and on the OpenTelemetry exporter's default
port, and one span per recorded action to an OTLP collector you name.

```toml
[telemetry]
metrics_addr = "127.0.0.1:9464"
otlp_endpoint = "http://127.0.0.1:4318/v1/traces"
```

Both are off until you set an address. What they carry is what a receipt carries and no
more: a tool, an outcome, a decision, the receipt's own id, never an argument or a value,
and no person in a span, because a trace usually lands somewhere with shorter retention
and a wider audience than your records. A collector that is down costs the record nothing:
spans go from their own thread, nothing is retried, and what cannot be queued is dropped
and counted. The metric names are in `docs/configuration.md`.

**A parts list travels with every release.** `provaneo-recorder-v0.1.7-sbom.cdx.json` sits
beside the archives: every dependency in the build with its version, its licence and where
it came from, in CycloneDX form, covered by the same checksums as everything else. It is
there so you can answer a question about what is inside this binary, such as whether an
advisory touches you, without cloning anything or asking us. Every run of our own checks
also refuses a dependency that is not a published crates.io release or whose licence is
not on a list kept in the open.

Nothing else changed, and nothing you already run changes: with no `[[selector]]` and no
`[telemetry]` in your configuration, this records exactly what 0.1.6 recorded.

## What is new in 0.1.6

**The Linux downloads now start on Linux.** Up to and including 0.1.5 they needed glibc
2.38, because the C part of the TLS library was compiled against the build machine's
headers and the archive quietly inherited that machine's floor. They ran on Ubuntu 24.04
and Debian 13 and refused to start on Ubuntu 22.04, Debian 12, Rocky 9, AlmaLinux 9,
Amazon Linux 2023 and Alpine: six of the eight server systems we now test on. On Alpine
the error reads "provaneo-recorder: not found", which sends a reader looking for a
download that is sitting in front of them.

Both Linux archives now carry their own C library. The names have not changed, so the
same download works on an old distribution and a new one. It costs nothing measurable at
a thousand calls a minute and holds about 2.5 MB less memory.

**The downloads are tested on the systems people run them on.** After every release, the
published x86-64 archive is run on those eight systems, taken as the distribution publishes
them, with the network off, and in front of four real tool servers at pinned versions. The
arm64 archive is built the same way and the build refuses it if it is not static, but it is
not yet run on the eight.
Nothing in that test builds from source: a release that cannot start is still a release,
and the only way to see it is to download it. The checksums were always right. They say
nothing about whether the program runs.

Nothing else changed. If 0.1.5 runs for you, this is the same program.

## What is new in 0.1.5

**Linux and Windows only.** This release has no Mac archive. GitHub gave this organisation
an Intel Mac when 0.1.4 was built and refused one twice on the day this was cut, each time
cancelling the job after fifteen minutes without starting a step, so the choice was a
release without Mac files or no release. On a Mac, build from source, which is one command,
or take [v0.1.4](https://github.com/provaneo/provaneo-recorder/releases/tag/v0.1.4), the
last release with Mac archives. One thing is better for it: every archive here was built on
a machine of its own kind and run by the workflow that built it, where 0.1.4's Apple-chip
archive was cross-built and had never been executed by anybody.

The release now refuses to publish at all if an archive it promises is missing, rather than
quietly shipping a checksum file that verifies cleanly and is short a download.

**The check your own key cannot pass.** Every check this product could offer until now was
a question about the key that signs your receipts, and you hold that key. Given it, an
operator can change a receipt, sign it again, recompute every link after it and sign the
rest, and the canonical form, the signature and the chain all still pass, because the key
answered all three.

`provaneo-recorder anchor` closes that. It hashes a batch of receipts into one root and
sends the root to a witness that keeps its own key, stamps it with its own clock, publishes
it where anyone can read it, and refuses to sign a second, different root for a stretch of
history it has already covered. After that, a record you change stops matching a root
somebody else signed before you changed it.

**Five values leave the machine, and the command prints them first.** The log name, the
root, the number of receipts and the two sequence numbers the batch covers. No receipt, no
tool name, no argument, no path, nobody's name. `--dry-run` prints the request and sends
nothing, and there is no code in that command that reads a receipt's content.

**It is off until you turn it on.** Without an `[anchor]` section in `recorder.toml`
nothing is anchored and nothing leaves the machine, and `validate` now says which of the
two is true either way rather than leaving it to be inferred. Anchoring adds files beside
the spool and never rewrites a line of it, so it costs the recording path nothing.

**What it still does not cover**, and this is said in full in `docs/anchoring.md`: a change
made between a receipt being written and its batch being anchored leaves nothing behind,
and anchoring bounds that window rather than removing it; a stretch nobody anchored says
nothing; and a witness establishes that a root was shown to a party you do not control, not
that it was shown to the world. A public transparency log would replace that trust with a
proof, and this is not one.

Checking an anchored receipt needs the reader from
[provaneo-receipt](https://github.com/provaneo/provaneo-receipt), which gained
`provaneo checkpoints` for comparing two checkpoints over one stretch of history.

## What is new in 0.1.4

**Why there is no 0.1.3.** The tag exists and nothing was ever published under it. Its
release stopped on its first step, on both Mac machines, because the check that the tag
and the version agree was written for GNU sed and every Mac runs BSD sed. The check never
found a disagreement; it could not run. The tag is left where it is rather than quietly
moved, which is the same rule this product asks of everybody else's records.

**The recorder now stands between two services, not only inside a pipe.** A new shape, the
gateway, records two things the tap could never see: one agent handing work to another,
and an app reaching its tools at a web address.

```
provaneo-recorder gateway --config recorder.toml \
  --listen 127.0.0.1:8930 --upstream https://tools.internal
```

Both are HTTP between two services, so the recorder becomes the address the caller sends
to, forwards every byte, passes a streamed answer back frame by frame, and writes a
receipt for each handover and each tool call. Which of the two a request is, it reads from
the request; there is no flag to set. Measured at 1,000 handovers a minute, which is the
rate the tap's own figure uses: 1.15 ms added at the 99th percentile, 9 MB resident,
nothing dropped. At 1,000 a second the added cost reads lower, 0.46 ms, because a higher
rate batches the work more tightly; both are in docs/load.md with the method.

Unlike the tap, a gateway CAN refuse a call, which is why it is the shape where enforced
policy and `fail_closed` mean anything, and why `init` now asks about the shape. A tap
that claims it can refuse is still refused, for the reason 0.1.1 gives below.

One trap worth knowing before you deploy it: an A2A client sends to the address the called
agent's card publishes, so that card has to publish the recorder's address. An app reaching
tools at a web address has no such trap, since it connects to the address you give it.
[docs/gateway.md](docs/gateway.md) has both.

**Mac downloads, for the first time, and one of them has not been run by anybody.** The
note further down says which and why. Nothing else about this release depends on it.

`read` gained the sentences for what a gateway can record: a call whose answer was larger
than the recorder reads, which is what a tool returning a file looks like, and two ways a
streamed answer can end without a result. All three are recorded as `unknown`, never as a
success or a failure, and the sentences say so.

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
  of a receipt can tell you which file, which account or how much. The exception is a facet
  you declare in your own configuration and reduce on the way in, which the view names as
  declared and points at the run's configuration receipt for how it was worked out.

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

What this program does, whichever version you have taken: the MCP tap, recording A2A
exchanges from a capture, policy evaluation in process against your own Cedar bundle, the
signed hash chain, `verify`, `read`, the gateway for live handovers and for tools at a web
address, at-least-once delivery to a collector, anchoring to a witness, facets you declare
about your own arguments, and counters and spans for a monitoring tool you already run. Measured at 1,000 tool calls a minute
for five minutes: 11 MB of memory, and 1.25 ms added to a call at the 99th percentile,
with the method and the machine in docs/load.md.

What it does not do: it records what passes through it, so a tool an agent reaches
another way is not recorded, and A2A over gRPC is not read. Until a batch is anchored, a
receipt's `inclusion` line reads `not yet anchored`.

Each archive holds the binary, the documentation, the examples and the licence. The
checksums are signed by this repository's release workflow through its own identity, so
the signature says these bytes came from this commit and nothing more. Which files a given
release carries is at the top of this page, under the version that carries them, and
nothing down here names a download: a footer that does goes stale the day the files
change, which is how three releases came to end with a paragraph about Mac archives they
did not have.

The record's format, its specification and its conformance vectors live in
<https://github.com/provaneo/provaneo-receipt>.
