# Provaneo recorder

An audit trail for AI agent actions: a signed, checkable record of what your agent did,
written as it happens.
Free and open source, Apache-2.0. No account and no key from us: recording, checking and
reading a receipt reach no network at all, and nothing leaves your machine unless you turn
on shipping or anchoring yourself.

## Where this fits

Provaneo, in one line: connect it to your agent, it writes a signed receipt for each tool
call that goes through it, and anyone can check that receipt offline, with no account.

That is three repositories. **Start here, with this one.** It is the only one you need to
get a record of your own.

| Step | What it is | Where |
| --- | --- | --- |
| Connect | The recorder, which stands in the path of your agent's tool calls | Here: [provaneo-recorder](https://github.com/provaneo/provaneo-recorder) |
| Record | The format a receipt is written in, with the specification and the conformance vectors | [provaneo-receipt](https://github.com/provaneo/provaneo-receipt) |
| Check | The `provaneo` command, which checks a receipt | [provaneo-receipt](https://github.com/provaneo/provaneo-receipt), on its releases page |
| Countersign | The witness, which stamps a batch of your records with a key you do not hold | [provaneo-witness](https://github.com/provaneo/provaneo-witness) |

Open the format repository when you want to know what a receipt holds field by field, or
when somebody hands you a receipt and you want to check it without this program. Open the
witness repository only when you turn anchoring on, which is off until you set it up.

## What this is, in plain words

An agent is a program you gave a job to, that uses tools on its own to get it done.

A tool call is one thing the agent actually did with a tool: sent a message, moved a
file, made a refund.

The recorder is one program on your own machine. It sits between your agent and its
tools, and writes down each call that passes through it.

Each thing it writes down is a receipt: one record of one tool call. A receipt is signed,
which means stamped with a key that only you hold, so a later change to the record shows
up.

**What you will be holding in five minutes.** A folder with your own signing key in it. A
file called `receipts.jsonl`, on your disk, with one line for each tool call. The list of
public keys you hand to anybody who wants to check those lines. And the output of one
command that says, line by line, whether anything in a record has changed since it was
written.

**You do not need an agent of your own to try this.** The download carries a small tool
server you can point the recorder at, so you can watch the whole thing work without
touching anything you run. Step 1 says which file it is.

**Taking an agent's access away is a separate command.** Recording says what happened
and stops nothing. This repository also carries the connectors and the executor for a
command that withdraws an agent's access across the systems you have connected, in a
fixed order, and writes a receipt for the revocation itself, naming every step and what
each one answered. It reaches the systems you gave it credentials for and nothing else,
and it reports what each step did rather than telling you an agent has been contained.

Read this part before you plan around it. **What the repository does not carry is the
half that compiles and signs a plan.** Every verb that changes anything asks a control
plane for a signed plan and checks it against a trust root, and the token and the trust
root arrive with an invitation rather than with the download, so they are not something
this repository can give you. The verbs are also behind a build flag that is off by
default, which is why no published archive or package lists them. What you can run from
the repository alone is `switch systems`, which prints what a build could reach.
[docs/switch.md](docs/switch.md) says what it reaches and what it does not, and the last
section of that page is the one to read first.

**Who this is not for.** If you want a program that stops an agent in the middle of a
call, this is not it: in front of a command it can refuse nothing. If you want proof
that an action was correct, permitted or a good idea, this is not it: a record says what
happened, never whether it should have. If you want to read back what your agent
actually sent, this is not it either: a receipt holds the names of the arguments and a
fingerprint of them, not the values, unless you declared a value you wanted kept.

One action, if that is enough to go on: **[Try it in five minutes](#try-it-in-five-minutes)**.

## Why a log line is not enough

Your agent went off and did things: moved files, sent a message, spent money, changed a
setting somewhere. You would like to know exactly what it did, and be able to show somebody
else, next week, that your account of it is the real one.

The tool it called probably wrote a log line. That line says what the tool did. It does not
say which agent asked, who the agent was acting for, what it was allowed to do at that
moment, or whether a word of the record has been changed since. An audit log you can edit
without anybody noticing answers the first question and none of the rest.

**Connect it to your agent. It writes a signed receipt for each tool call that goes through
it. Anyone can check that receipt offline, with no account.**

Three words carry it: connect, record, check.

## Try it in five minutes

Five steps, three of them commands. The steps carry the commands and nothing else. Every
caveat that used to sit inside a step is now in
[The notes behind the steps](#the-notes-behind-the-steps), numbered to match. They are later
reading than the first command, and not lighter reading: go through them before you rely
on any of this.

**1. Get it, and get something to point it at.**

Two routes carry the same program. Take either.

The package, if you already have Node and npm. It wants Node 18.17.0 or newer:

```
npm install -g provaneo-recorder
```

The release archive, which needs nothing installed at all: download the one for your
machine from
[the latest release](https://github.com/provaneo/provaneo-recorder/releases/latest) and
unpack it. The program is one file, `provaneo-recorder`, with the documentation, the
licence and a few examples beside it. Put it on your path, or call it by its full path
below.

Which machines each route covers, and how each of the two is checked, is in note 1.

**No tool server of your own? Use the one in the box.** Both routes carry a small echo
server, `examples/mcp-echo-server.mjs`, and a client that drives it,
`examples/session.mjs`. From the archive they sit beside the binary you unpacked. From the
package they sit inside the installed package, in the folder that `npm root -g` names.

You need both, because the echo server is a server: it answers nobody until a client speaks
to it. So with no agent of your own, replace steps 3 and 4 with this one command, which
runs a short session — initialise, list the tools, then three calls, one refused and one
for a tool that does not exist — through the recorder and writes receipts for them. Give it
the path to wherever the examples landed:

```
node examples/session.mjs provaneo-recorder recorder.toml
```

```
provaneo-recorder: configuration receipt 01MBAFTJE1A30W7T6DFFR5C00K at sequence 0
provaneo-recorder: receipt 01MBAFTJESKH74KARWXSYZVCJ1 sequence 1 sha256:99f520b5…
provaneo-recorder: receipt 01MBAFTJETFAFPRVVZYV5SXYYJ sequence 2 sha256:78e9bc13…
provaneo-recorder: receipt 01MBAFTJEV2YRAK07E4ZYFPG2B sequence 3 sha256:07d457ed…
provaneo-recorder: 4 receipts written, 0 dropped, head sha256:07d457ed…
```

Then go straight to step 5, which reads one of those back. If you do have an agent that
calls tools over [MCP](https://modelcontextprotocol.io), skip all of that: point the
recorder at that agent's tool server and the five steps are the same.

**2. Set the folder up.**

```
provaneo-recorder init --fail-mode open --when-full keep-oldest --for your-username \
  --tenant acme
```

```
Ready. In .:
  recorder.toml        what you chose
  keys/tenant.private  the signing key. Nobody else needs this file
  trust-root.json      the public half. Hand this to anybody checking a receipt

Receipts will say the agent acted for your-username.

Put the recorder in front of the tool server your agent calls:
  provaneo-recorder tap --config recorder.toml -- <your server command>
Then read the receipt it wrote:
  provaneo-recorder verify
```

The two flags in that command have no default, and `--for` is a name nothing checked.
Notes 2 and 3.

**3. Put the recorder in front of the tools.** Your agent already names a command for its
tool server. Put the recorder in front of it, with your own command after the `--`:

```
provaneo-recorder tap --config recorder.toml -- node server.mjs
```

Using the echo server from step 1 instead. On its own this records only the configuration
receipt, because nothing is calling the server; `examples/session.mjs` in step 1 is what
gives it calls to record:

```
provaneo-recorder tap --config recorder.toml -- node examples/mcp-echo-server.mjs
```

In a client that keeps its servers in a configuration file, the same change looks like
this:

```json
{
  "command": "provaneo-recorder",
  "args": ["tap", "--config", "recorder.toml", "--", "node", "server.mjs"]
}
```

Which file to open in your own app, and how to undo it: note 4.

**4. Run your agent as you normally would.** Each recorded tool call prints one line:

```
provaneo-recorder: configuration receipt 01MAKW0H62877WEBMVZZX3BKS2 at sequence 0
provaneo-recorder: receipt 01MAKW0HJKPFG330VZHNYSSE46 sequence 1 sha256:e0c2eb47ef752c289157a377836bef2c06f071bdd3f72197060aed6dbc6c67aa
provaneo-recorder: 2 receipts written, 0 dropped, head sha256:e0c2eb47ef752c289157a377836bef2c06f071bdd3f72197060aed6dbc6c67aa
```

**5. Check what it wrote.**

```
provaneo-recorder verify
```

```
receipt_id   01MAKW0HJKPFG330VZHNYSSE46
digest       sha256:e0c2eb47ef752c289157a377836bef2c06f071bdd3f72197060aed6dbc6c67aa
canonical    ok               (jcs/rfc8785, 982 bytes)
signature    valid            (ecdsa-p256-sha256, key acme/2026-12,
                               epoch valid 2026-12-01 to 2027-12-01)
chain        contiguous       (2 receipts, sequence 0 to 1,
                               the segment starts at the genesis digest)
inclusion    not yet anchored (the receipt carries no anchor member,
                               until a receipt is anchored, nothing here would show a
                               change made by whoever holds the signing key)

This output states what was checked. It is not a statement that the
recorded action was correct, permitted or compliant.
```

That is the whole path. What those four lines mean, what the closing statement is doing
there, and how to watch a check fail on purpose: notes 5, 6 and 7.

## The notes behind the steps

Everything the steps left out. The steps are shorter than they were; nothing they used to
say has been dropped.

**1. Which machines each route covers, and how each is checked.** The release archives are
Linux and Windows, on Intel and on Arm, and the package covers the same four machines and
no more. The package wants Node 18.17.0 or newer; the archive needs nothing installed at
all. The two routes are checked in two different ways: our published checksums and our
sigstore signature cover the release archives, not the package. **There is no Mac archive
in this release.** On a Mac, either build from
source as in [INSTALL.md](INSTALL.md), which takes one command and works on both chips, or
take the last release that did carry Mac archives,
[v0.1.4](https://github.com/provaneo/provaneo-recorder/releases/tag/v0.1.4). Neither Mac
archive there is notarised, so the first run needs one step: `xattr -d
com.apple.quarantine ./provaneo-recorder`, or right-click and Open once. On Windows the
archive is not code signed, so double-clicking it shows an unknown publisher warning;
running it from a terminal does not. [INSTALL.md](INSTALL.md) has every route in full,
including from source and a container image, what was run on which distribution, the
checksums, the signature over the checksums and the parts list beside the archives.

**2. The two choices with no default.** Two choices have no default anywhere in this
product, because both decide what happens to somebody else's traffic and somebody else's
evidence: what happens when policy cannot be evaluated, and which receipts are lost if the
spool fills. Run `init` with neither flag and it prints both questions and stops. The pair
in step 2 is the safe one to try: nothing is ever blocked, and no history is overwritten.

**3. `--for` is declared, not checked.** `--for` is who the agent is acting for, in
whatever your own systems call them. It is what you declare, not an identity the recorder
checked, because the protocol carries no human identity at all. Leave it out and every
receipt honestly says nobody was named. One name covers the whole run in the tap shape. A
gateway stands in front of many callers, so it can take the name from a request header you
nominate, recorded as declared and never checked: see
[docs/gateway.md](docs/gateway.md).

**4. What step 3 changes, and how to undo it.** The recorder starts your server itself and
passes every byte through in both directions. Your agent and your server are unchanged,
and neither one knows it is there.
[docs/connecting-your-app.md](docs/connecting-your-app.md) names the file to open for
Claude Desktop, Claude Code, VS Code and Cursor, and says how to undo the change.

**5. The four checks.** Four checks, each reported on its own line: the record has not
changed since it was issued, it was signed by a key that was valid at the time, the
records either side of it line up, and whether it has been anchored anywhere public yet.

**6. The closing statement.** It is part of the output, not a disclaimer about it. A valid
signature says this is the record the recorder issued and that nothing in it has changed.
It says nothing about whether the action was a good idea. That judgment is not ours to
make.

**7. Watching a check fail.** To see a failure, open `receipts.jsonl` and change one
character of a recorded value, the tool's name for instance, then run `verify` again. The
signature line turns `invalid` and the command exits 1. You will not find the file path or
the file's contents in there to change, because a receipt does not hold them.

**8. The key window.** The key window `init` writes runs from the start of the month the
key was made in to a year later. The check requires a receipt to have been issued inside
the window of the key that signed it, so a window that ended with the month would make
every later receipt fail its own check and look like tampering. Rotating is a new epoch and
a new key; receipts signed under an earlier epoch stay checkable, because the trust root
keeps it.

## If the codes mean nothing to you

`verify` answers an engineer's question. `read` answers everybody else's: what actually
happened, in sentences. This is the same receipt step 5 just checked, read back. On your
machine the ids will differ, and so will the agent's name, which is whatever your own client
calls itself rather than anything the recorder decides. The time it reports is how long the
call itself took, your tool server's own work included, not what the recorder added.

```
provaneo-recorder read
```

```
Receipt 1 of this chain, written at 11:12 UTC on 24 December 2026.

The agent example-agent asked example-files to run write_file. It worked. It took
less than a millisecond.

It was acting for your-username, a person. That name was declared, and nothing
anywhere in the chain checked it, so it tells you who was named rather than who was
at the keyboard.

No rules were set up, so nothing was evaluated and nothing was blocked. This receipt
records what happened, not whether it was allowed.

The call passed 2 things, called contents and path. What those were set to is not in
this receipt: the recorder puts no value in a receipt on its own, so this cannot
tell you which file, which account or how much. The fingerprint below can confirm a
value somebody already has, and can never reveal one.

Nothing in this receipt has been changed since it was signed. It also sits in an
unbroken run with the receipts around it, so none between them has been removed.

The codes behind each of those sentences:

  receipt         01MAKW0HJKPFG330VZHNYSSE46
  sequence        1
  tool            write_file
  protocol        mcp/2026-07-28
  values          sha256:bca13a2311dff5f4ddd5ff61cc912a62f0fc101dcf02764f7591e6fdb3593daa
  outcome         succeeded
  decision        not_evaluated
  signed with     acme/2026-12
```

It takes the same arguments as `verify`, runs the same checks on the same receipt, and
exits the same way, so a receipt that fails its checks cannot be made to read as a
reassuring story. When a check fails, the warning is the first thing printed, above the
description, and the description is then labelled as what the receipt claims.

The sentences are written to be exact about what a receipt cannot tell you, because that
is where a reader is most likely to assume too much:

- The person is **declared**, not checked. A name in a receipt says who was named.
- A rule in observed mode **stopped nothing**. The receipt records what your rules would
  have decided, beside a call that went ahead.
- Argument values are **not in the receipt at all**, only a fingerprint of them, so no view
  of it can say which file, which account or how much. The one exception is a facet you
  declare yourself, in your own configuration, and reduce on the way in: see
  [configuration.md](docs/configuration.md).

## Anybody can check it, not just you

`verify` is not our own opinion of the receipt. It is built from the published reader in
[provaneo-receipt](https://github.com/provaneo/provaneo-receipt), at the version these
release notes name, so the answer you get here and the answer a customer, an auditor or a
stranger gets are the same answer. The binary cannot show you which version of the reader
is inside it, so if that matters to you, check the receipt with the reader's own download
as well: it is the same check, run by a program we did not build for you.

To let somebody else check a receipt, send them the receipt, the `trust-root.json` that
`init` wrote, and nothing else. That file holds public keys only. They check it with the
published reader on their own machine. That reader is `provaneo`, a separate download from
[provaneo-receipt's releases page](https://github.com/provaneo/provaneo-receipt/releases/latest),
and it is not this binary:

```
provaneo verify receipt.json --trust-root trust-root.json
```

This binary takes the same flags for the same job, so whichever of the two somebody has in
front of them, the command in that output is the command that works:

```
provaneo-recorder verify receipt.json --trust-root trust-root.json
```

Your signing key never leaves your folder, and no part of checking a receipt involves us.

Be plain about what that proves. A trust root handed over by the same party that handed
over the receipts shows the records have not been changed since they were signed. It does
not show that party is honest, and nothing here claims it does. If you want a recipient to
be able to satisfy themselves independently, publish your trust root at an address of your
own, so they fetch it from you rather than taking it from whoever sent them the receipt.

The larger gap is you. A signature is a question about a key, and you hold the key, so you
can change a receipt, sign it again, fix every link after it and sign those too, and all
three of those checks still pass. `anchor` is what closes that: a hash of each batch is
countersigned by a witness that keeps its own key and will not countersign a second
version of the same stretch of history. After that, a record you change stops matching a
root somebody else signed before you changed it. It is off until you turn it on, and
`validate` says, either way, whether anything leaves this machine. Turning it on needs a
witness you have access to: there is no default address, and the one Provaneo runs is not
open to outside users.
See [docs/anchoring.md](docs/anchoring.md).

## Where it sits: recording MCP and A2A tool calls

The default shape is a **tap**. It starts your tool server and forwards every message in
both directions, in both cases unchanged, and it has no way to refuse an action: there is
no code path in it that can answer the agent itself or hold a call back. It relays line by
line, so what is preserved is each message, not the exact bytes of the stream.

It does add a little time, because the traffic passes through it, and that is measured
rather than claimed: at 1,000 calls a minute the same traffic took 0.46 ms at the median
straight to the tool server and 0.74 ms through the recorder, so recording added 0.28 ms,
and 0.42 ms at the 99th percentile. Measured on 28 December 2026 against the 0.1.15
binary; the machine, the method and the other rates are in
[docs/load.md](docs/load.md).
Signing happens off the hot path, so a slow disk does not become a slow agent.

Being honest about the failure case, because it is the one that matters: if the recorder is
killed, your tool server is not killed with it, but the agent's connection runs through the
recorder, so that connection breaks and the agent has to start its server again, as it would
after any crash. What the tap guarantees is that it cannot block or alter a call, not that
it cannot fail.

Receipts are written to a file in your own folder, one JSON object per line, and nothing
is sent anywhere. If you want them collected somewhere central, `ship` sends them to an
endpoint you name, in its own pass, so recording never waits for a network. See
[docs/shipping.md](docs/shipping.md).

The other shape is a **gateway**, for the two things that have no pipe to sit inside: one
agent handing work to another, and an app reaching its tools at a web address. Both are
HTTP between two services, so the recorder becomes the address the caller sends to,
forwards every byte, passes a streamed answer back frame by frame, and writes a receipt
for each handover and each tool call. Which of the two a request is, it reads from the
request. Unlike the tap it *can* refuse a call, which is why it is the shape where
enforced policy and `fail_closed` mean anything, and why `init` asks that question
separately. Added round trip at 1,000 handovers a minute, the same rate as the tap's
figure above: 0.73 ms at the median and 0.82 ms at the 99th percentile, 9 MB resident. A
handover costs more than a tool call through the tap, because an HTTP request and its
receipt carry more than a line through a pipe, and a handover receipt also carries the task
and the context. See [docs/gateway.md](docs/gateway.md).

A gateway needs a configuration of its own, because the `init` in the quickstart writes one
for the tap and the recorder refuses to run a tap's configuration here.

```
provaneo-recorder init --shape gateway --fail-mode open --when-full keep-oldest --for your-username
provaneo-recorder gateway --config recorder.toml \
  --listen 127.0.0.1:8930 --upstream https://tools.internal
```

Two protocols are recorded today: MCP, over a pipe through the tap and over a web address
through the gateway, and A2A, live through the gateway or from a captured exchange. What
each one records, field by field, is in [docs/mcp.md](docs/mcp.md) and
[docs/a2a.md](docs/a2a.md).

## What it can and cannot see

It records the tool calls and agent-to-agent handovers that pass through it, and nothing
else. An agent that reaches a system another way, through a library it imported or an
HTTP call of its own, is not recorded, because the recorder never saw it. What you put the
recorder in front of is what gets receipts. With the gateway there is one more way to go
around it, and it is worth knowing: an A2A client sends to the address the called agent's
card publishes, so that card has to publish the recorder's address. An app reaching tools
at a web address has no such trap; it connects to the address you give it. See
[docs/gateway.md](docs/gateway.md).

It can also lose one, in two different ways, and they are not equally visible. Whatever is
lost is counted either way, and the count is printed at the end of the run alongside what
was written, so the number is never quietly wrong.

If the spool fills up, the receipt was already made and already holds a sequence number, so
it takes that number with it. The summary names the sequence numbers that are missing, in
the same words a reader checking your chain will use, and the reader sees the same gap. If
instead traffic arrives faster than the recorder can sign and write it, the observation is
dropped before it ever becomes a receipt, so there is no sequence number and the chain
cannot show it at all. The recorder says so in plain words when it happens, and this is the
case that anchoring exists to close. See [docs/anchoring.md](docs/anchoring.md).

Which end gets dropped when the spool fills is your choice, not ours, and the summary says
so by naming the option you picked. That distinction matters the first time somebody has to
explain a gap to a third party: a receipt was lost by the policy its operator configured,
which is a different sentence from the recorder having failed.

## What it does not put in a receipt

No argument value, no file content, no message body, no prompt. A receipt holds the
*names* of the arguments and the shape of the parts, never what was in them. Recording
somebody's traffic is one thing; copying their data is another, and this does not do it.

The one exception is yours to make, which is why this heading says what the recorder does
rather than what can never happen. You may declare facets about your own arguments in
`recorder.toml`, and two of the four kinds reveal something: `prefix` records part of a
value and `enumerate` records a value you listed. The promise is that the recorder puts no
value in a receipt on its own, not that no facet you declare can carry one. See
[docs/configuration.md](docs/configuration.md).

## What a receipt looks like

The format is not ours to explain twice. `receipt/v1` has its own repository, with the
specification, the field-by-field reference, a set of conformance vectors, and a sample
that fails on purpose so you can watch a tampered record get caught:
[provaneo/provaneo-receipt](https://github.com/provaneo/provaneo-receipt).

## Your own rules, if you have any

Without a policy bundle, every receipt says the rules were `not_evaluated`, and says why.
There is no code path in here that can produce an allow your rules did not ask for.

Given a bundle of [Cedar](https://www.cedarpolicy.com/) policies, the recorder evaluates
it in process and records what your rules decided, naming the rule by its own id. The
decision is yours, evaluated deterministically from your policies; we neither write them
nor approve of them. See [docs/policy.md](docs/policy.md).

## Reference

| | |
| --- | --- |
| [INSTALL.md](INSTALL.md) | Every way to get it: package, archive, source, container, a service unit |
| [docs/connecting-your-app.md](docs/connecting-your-app.md) | The file to edit in each app, and how to undo it |
| [docs/configuration.md](docs/configuration.md) | Every key in `recorder.toml`, including the facets you may declare and the counters it serves |
| [docs/mcp.md](docs/mcp.md) | What is recorded from MCP traffic |
| [docs/a2a.md](docs/a2a.md) | What is recorded from A2A exchanges |
| [docs/gateway.md](docs/gateway.md) | Recording handovers and web-address tools, live |
| [docs/policy.md](docs/policy.md) | Policy bundles and what a decision records |
| [docs/anchoring.md](docs/anchoring.md) | Having a witness countersign your records, so a later change shows |
| [docs/switch.md](docs/switch.md) | Withdrawing an agent's access across connected systems, and what that does not reach |
| [docs/shipping.md](docs/shipping.md) | Sending receipts to a collector |
| [docs/load.md](docs/load.md) | What it costs under load, and how that was measured |

## State of the work

Working today: the MCP tap, the gateway for both live A2A handovers and MCP at a web
address, A2A from captures, policy evaluation, the signed hash chain, `verify`, `read`,
anchoring to a witness, delivery to a collector, facets you declare about your own
arguments, the recorder's own counters and spans for a monitoring tool you already run,
and a signature over a rule bundle that the recorder checks before it uses the rules. The tap, measured at 1,000 actions a
minute for five minutes: 6.8 MB resident, 0.28 ms added to a tool call at the median and
0.42 ms at the 99th percentile, nothing dropped. The gateway, at the same rate of 1,000
handovers a minute: 9 MB resident, 0.73 ms added at the median and 0.82 ms at the 99th,
nothing dropped. At 1,000 a second it is 0.38 ms added at the median, which is lower
because each call is a fraction of its size at that rate, so it is quoted with its rate or
not at all. Every figure in this paragraph was taken on 28 December 2026 against the
published 0.1.15 binary. [docs/load.md](docs/load.md) has those and their method;
[docs/gateway.md](docs/gateway.md) has the gateway at higher rates and streamed, taken the
next day against the same binary.

In this repository, behind a build flag that is off by default, and so in no published
download: `switch`, which withdraws an agent's access across the systems you have
connected and records the revocation. The repository carries its connectors and its
executor; compiling and signing a plan is done by a control plane, reached with a token
and a trust root that come with an invitation, so the download alone does not give you a
working off switch. Which systems a build can reach, and what has been run against a real
account of each kind rather than against a stand-in, is printed by `switch systems`;
neither this page nor [docs/switch.md](docs/switch.md) keeps its own copy of that list,
because a copy of a status is a status that goes stale. A tap cannot carry a switch,
because a tap cannot refuse anything; the gateway and sidecar shapes can. See
[docs/switch.md](docs/switch.md).

What this download does not do, so that nothing above is read as more than it says. It
records what passes through it: an agent that reaches a tool another way is not recorded,
and A2A over gRPC is not read. The person named on a receipt is declared at setup and
checked by nothing. Anchoring is off until you configure it, and it needs a witness you
have access to; until a batch is anchored, `inclusion` reads `not yet anchored`, which is
the reader saying that every other check on that record is a question about the key that
signed it. A witness establishes that a root was shown to somebody the key holder does not
control, which is narrower than proving it to the world.

## Licence

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
