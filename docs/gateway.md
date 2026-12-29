# Recording what goes past over HTTP

The tap records a tool server by sitting inside the pipe between the app and the server.
Two things have no pipe to sit inside: one agent handing work to another, and an app
reaching its tools at a web address. Both are HTTP between two services, so to see either
as it happens the recorder has to be the address the caller sends to. That is the gateway
shape, and it reads both.

```
  calling agent  ->  provaneo-recorder gateway  ->  the agent being called
  or an app                   |                     or the tool server
                              writes a signed receipt for each handover
                              and each tool call
```

Which of the two a request is, the gateway reads from the request. The two protocols name
nothing in common, so no call can be read as the wrong one, and there is no flag to set
and get wrong.

```
provaneo-recorder init --shape gateway --fail-mode open --when-full keep-oldest --for your-username
provaneo-recorder gateway --config recorder.toml \
  --listen 127.0.0.1:8080 --upstream https://invoice-agent.internal
```

Then point the calling agent at `http://127.0.0.1:8080` instead of at the agent itself.

## The one piece of setup nobody expects

This section is about agents. An app reaching tools at a web address is simpler: see
[tools at a web address](#tools-an-app-reaches-through-a-web-address) below.

An A2A client reads the called agent's card and then sends to the address **the card
publishes**. If that card names the agent's own port, every client goes around the
recorder and the recorder records nothing.

So the agent being recorded must publish the recorder's address in
`supportedInterfaces[].url`, exactly as any service behind a reverse proxy publishes the
proxy's address.

The gateway will not rewrite the card to fix this for you. A card can be signed (A2A 1.0
section 8.4), a rewritten card does not verify, and a recorder that silently broke
signature checking on the way past would be a strange thing to buy from a company selling
evidence.

## The question a gateway is asked that a tap is not

A tap cannot refuse a call, so it is always `--fail-mode open` and policy is always
`observed`. A gateway can refuse one, which is why `init --shape gateway` accepts
`--fail-mode closed` and why the configuration will load with `policy.mode = "enforced"`.

That choice is yours and the recorder will not make it for you, because it decides what
happens to your own agents on your worst day:

| | |
| --- | --- |
| `fail_mode = "fail_open"` | The rules could not be evaluated. The call goes ahead and the receipt records `not_evaluated`. Nothing is ever stopped. |
| `fail_mode = "fail_closed"` | The rules could not be evaluated. The call is refused with the reason, and your agents stop until it can be. |
| `policy.mode = "observed"` | A `deny` is recorded and the call goes ahead. A denied decision beside a successful outcome is the finding, not a contradiction. |
| `policy.mode = "enforced"` | A `deny` means the call is not forwarded. The called agent never sees it. |

A refused call is answered with `403` and an error that says which of your rules refused
it: a JSON-RPC error with code `-32000` in the JSON-RPC binding, a `google.rpc.Status`
with `reason: POLICY_DENIED` and `domain: provaneo.com` in the HTTP+JSON binding. It is
deliberately not one of A2A's own error codes: the called agent never saw the call, and
an A2A error would put the refusal on the wrong party. The receipt records
`outcome.status = "failed"` with `error_class = "refused_by_policy"`, and the policy
member beside it names the rule.

## Who the work is for

A tap reads one name from the configuration and every receipt of that run carries it. A
gateway stands in front of many callers, so the name can arrive with the call:

```
--principal-header X-Provaneo-Principal
```

A request that carries that header is recorded as `principal.type = "human"`, the subject
as sent, and `declared_by: "request_header:X-Provaneo-Principal"`. A request that does
not carry it falls back to the configured principal. Without the flag the header is
ignored entirely, so a header nobody configured can never become a principal.

It is **declared, not authenticated**, exactly as in the tap. A2A has no field for the
human behind a delegation, nothing in this path can check the value, and the receipt says
where the value came from so that a reader is never misled about it. Reach the gateway
only from callers you trust to tell the truth about who they are acting for.

The header is forwarded to the called agent like any other. A delegation that passes
through several agents needs that name to travel, or the first recorder names the person
and every recorder after it records that nobody was named. Each agent still has to put the
header on its own outgoing call: nothing in the path can do that for it.

The calling agent is named the same way, with `--caller-header`, or once with
`--caller-name` where there is only one. The agent being called is not declared at all:
it comes from its own published card, which is the one identity on this path that is
observed rather than asserted.

## The called agent's card

At startup, and then every `--card-refresh-secs` (300 by default, 0 for once), the
gateway fetches `/.well-known/agent-card.json` from the upstream origin. It takes the
name, the version and the digest of the card as published, and each receipt carries that
digest in `action.tool_digest`. An agent whose skills change under the same name is
visible there and nowhere else, and a change is printed when it happens.

A card that cannot be read is not a failure: traffic is forwarded as normal and the
receipt says the agent being called was never named. While nothing answers at all the
gateway asks again every two seconds, because a gateway is often started before the agent
it stands in front of. An address that answers and has no card settles the question: it is
said once, and a tool server is expected to have none.

## What it records of a handover, and what it lets past

Recorded: a send, in either HTTP binding. `SendMessage` and `SendStreamingMessage` in the
JSON-RPC binding; `POST /message:send` and `POST /message:stream` in HTTP+JSON. The
operation is recorded in the spelling that arrived, because which binding a caller used
is a fact about the call.

Forwarded and not recorded: everything else. Reading a task, listing tasks, cancelling,
push notification configuration, card fetches, health checks. Asking how an action went
is not an action, and a receipt per status poll would bury the record it exists to
produce.

A streamed answer is passed back frame by frame and read in passing. The receipt is
finished when the stream is, and it records where the task ended up:

| What the stream showed | `outcome.status` | `error_class` |
| --- | --- | --- |
| A terminal state | from that state | from that state |
| An error event | `failed` | `stream_error` |
| A message and no task | `succeeded` | |
| Closed before any terminal state | `unknown` | `stream_ended_without_terminal_state` |
| No events at all | `unknown` | `stream_carried_no_events` |

If the caller hangs up in the middle of a stream, that is an ending too, and it is
recorded as one: `unknown`, with what had been seen so far.

## Tools an app reaches through a web address

The tap covers an app that starts its tool server as a child process. An app that reaches
the same tools over HTTP has no pipe, and this is the same gateway in front of that:

```
provaneo-recorder init --shape gateway --fail-mode open --when-full keep-oldest --for your-username
provaneo-recorder gateway --config recorder.toml \
  --listen 127.0.0.1:8930 --upstream https://tools.internal
```

Then give the app `http://127.0.0.1:8930/mcp` as the server address instead of the tool
server's own. That is the whole change: one address, in one place. The app's own path is
kept under the upstream's, so whatever endpoint path the server uses still works.

Recorded: `tools/call`. Read and not recorded: `initialize` and `tools/list`, whose
answers say what the server is and what each tool looked like when it was offered.
Forwarded untouched: everything else, including reading a resource, fetching a prompt and
every notification. Reading is not an action.

The operation is read from the body, never from the `Mcp-Method` and `Mcp-Name` headers
that mirror it. A server is required to check that the two agree and an intermediary is
not, so a record built from those headers could name a tool the server never ran.

| Receipt field | Where it comes from |
| --- | --- |
| `action.protocol` | `mcp` and the revision, as one string. The revision comes from the `MCP-Protocol-Version` header, then from `params._meta`, then from the handshake, verbatim in each case. |
| `action.transport` | `http`. The tap writes `stdio` here, and that is the only difference between a call recorded there and the same call recorded here. |
| `action.tool_digest` | The definition this server presented for that tool, hashed. Absent for a tool this gateway never saw listed. |
| `action.resource.server` | The server's own name from the handshake. Where there was no handshake, the address the call was forwarded to, because nothing else observed anything about the server. |
| `agent` | The client's own name, from `params._meta` on the call or from the handshake. `--caller-name` fills the gap where there is neither. |
| `invocation.session_id` | The protocol's session where there is one, and this run's own grouping where there is not. |
| `principal` | The `--principal-header` on the request, or the configured name. Declared, never checked. |

Two revisions of the transport are in use and the gateway reads both. Revision 2026-07-28
removed the handshake and sessions altogether and carries the client's name on every
request, so a gateway can read each call on its own. The revisions before it, 2025-03-26
through 2025-11-25, open with `initialize` and a session id, and name both sides there
and nowhere else; those two answers are read in passing so that a later call can still say
who was talking to whom. The official SDK speaks up to 2025-11-25 at the time of writing,
so that is the path the demo in `examples/mcp-web-tools` exercises.

A streamed answer is read for the response and nothing else:

| What the stream showed | `outcome.status` | `error_class` |
| --- | --- | --- |
| A result | `succeeded` | |
| A result with `isError: true` | `failed` | `tool_error` |
| An error | `failed` | `jsonrpc_error`, with the code |
| Closed before any response | `unknown` | `stream_ended_without_response` |
| No events at all | `unknown` | `stream_carried_no_events` |

What a tool was given and what it returned are the customer's, and the recorder puts
neither in a receipt on its own. The arguments are recorded as names and a hash; the
answer is read for how the call went and then forgotten. The exception is yours to make:
a facet you declare in `recorder.toml` can be told to record part of a value or a value
you listed. See [configuration.md](configuration.md).

## What it does not do

- **gRPC.** A2A 1.0 has three bindings and this gateway speaks the two HTTP ones. A gRPC
  call is not understood, so it is forwarded and left out of the record rather than
  guessed at.
- **TLS on the listening side.** It listens on plain HTTP and expects TLS to be
  terminated in front of it, by your ingress, mesh or proxy. It speaks HTTPS upstream.
- **Rewrite anything.** Not the card, not the message, not the headers that belong to the
  call. The only headers removed are the ones that belong to one hop by RFC 9110.
- **Read a body larger than `--max-body-bytes`** (16 MB by default), in either direction.
  A component beside somebody else's agent must not grow to fit whatever arrives, so a
  body above the cap is not buffered and therefore not understood. Your rules cannot be
  evaluated for a request above the cap, so the fail mode decides what happens to it: with
  `fail_closed` it is refused with 413 and never reaches the agent, and with `fail_open` it
  is forwarded in full, counted, and reported to the operator as a call that went past
  unread. Either way it leaves a receipt holding only what was seen: the tool is `unknown`,
  the body is marked unread, there is no fingerprint of the arguments and no argument
  names, and the decision is `not_evaluated` with the reason naming the cap and your fail
  mode. A refused call is recorded as failed, because this program is what failed it; a
  forwarded one is recorded as `unknown`, because it reached the agent and nothing here
  watched how it went. Without that, padding a request past the cap
  would be a way round the rules. An answer above the cap, which is what a tool
  that returns a file looks like, leaves a receipt whose outcome is `unknown` with
  `error_class = "answer_above_cap"`: the call was made and how it ended was not read.

## What it costs

Taken on 29 December 2026, against the published 0.1.15 binary, on 4 cores of an Intel Xeon
at 2.10GHz, with the recorder and the load generator on the same machine. Traffic is real
A2A over JSON-RPC, and the same traffic is sent twice, once straight to the agent and once
through the recorder; the difference is what the recorder added.
`examples/a2a-agents/measure.sh` is the harness.

| | Added p50 | Added p99 | Resident | Dropped |
| --- | --- | --- | --- | --- |
| 200 handovers a second, blocking | 0.52 ms | 0.54 ms | 9 MB | none of 2,000 |
| 1,000 handovers a second, blocking | 0.41 ms | 0.37 ms | 10 MB | none of 10,000 |
| 200 handovers a second, streamed | 0.48 ms | 0.60 ms | 9 MB | none of 2,000 |

The same measurement for tool calls at a web address, with every call carrying a tool
digest so that the hashing is in the figure. `examples/mcp-web-tools/measure.sh` is the
harness.

| | Added p50 | Added p99 | Resident | Dropped |
| --- | --- | --- | --- | --- |
| 200 tool calls a second, blocking | 0.51 ms | 0.35 ms | 9 MB | none of 2,000 |
| 1,000 tool calls a second, blocking | 0.43 ms | 0.46 ms | 10 MB | none of 10,000 |
| 200 tool calls a second, streamed | 0.42 ms | 0.43 ms | 9 MB | none of 2,000 |

Above about 2,000 handovers a second the recorder forwards faster than it can sign. Calls
fired all at once are all forwarded, and the observations the writer cannot keep up with
are dropped before they become receipts rather than held in memory. That is the designed
behaviour and not a graceful one: a dropped observation holds no sequence number, so the
chain cannot show the gap. It is counted and printed, and it is the case public anchoring
exists to close.

Measuring is also how the streamed path got its real figure. It first measured 44 ms added
per streamed call, which was Nagle's algorithm meeting the delayed-acknowledgement timer
on a small frame. Both sides now set `TCP_NODELAY`, and the figure is in the table above.

## Rebuilding a longer delegation

One recorder sees one handover: the caller, the agent it called, and the identifiers A2A
carried. `invocation.chain` has exactly two hops and will never have more, because a hop
nobody observed is not going in the record.

A delegation three agents deep is rebuilt afterwards by joining receipts on
`invocation.session_id` (A2A's `contextId`), `invocation.task_id` and
`invocation.reference_task_ids`. Where the caller named no task, the identifier the called
agent assigned is taken from the answer, which is the only place it exists. Where a
referenced task has no receipt, the join shows a gap rather than filling it.
