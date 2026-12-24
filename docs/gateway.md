# Recording one agent handing work to another, live

The tap records an MCP server by sitting inside the pipe between the agent and the
server. A2A has no pipe: it is HTTP between two services, so there is nothing to sit
inside. To see a handover as it happens, the recorder has to be the address the caller
sends to. That is the gateway shape.

```
  calling agent  ->  provaneo-recorder gateway  ->  the agent being called
                            |
                            writes a signed receipt for each handover
```

```
provaneo-recorder init --shape gateway --fail-mode open --when-full keep-oldest --for your-username
provaneo-recorder gateway --config recorder.toml \
  --listen 127.0.0.1:8080 --upstream https://invoice-agent.internal
```

Then point the calling agent at `http://127.0.0.1:8080` instead of at the agent itself.

## The one piece of setup nobody expects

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
receipt says the agent being called was never named. The gateway keeps asking every two
seconds until it gets one, because a gateway is often started before the agent it stands
in front of.

## What it records, and what it lets past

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

## What it does not do

- **gRPC.** A2A 1.0 has three bindings and this gateway speaks the two HTTP ones. A gRPC
  call is not understood, so it is forwarded and left out of the record rather than
  guessed at.
- **TLS on the listening side.** It listens on plain HTTP and expects TLS to be
  terminated in front of it, by your ingress, mesh or proxy. It speaks HTTPS upstream.
- **Rewrite anything.** Not the card, not the message, not the headers that belong to the
  call. The only headers removed are the ones that belong to one hop by RFC 9110.
- **Read a body larger than `--max-body-bytes`** (16 MB by default). Such a call is
  forwarded in full and counted as one the recorder could not read, because a component
  beside somebody else's agent must not grow to fit whatever arrives.

## What it costs

Measured on 4 cores of an Intel Xeon at 2.10GHz, with the recorder and the load generator
on the same machine. Traffic is real A2A over JSON-RPC, and the same traffic is sent
twice, once straight to the agent and once through the recorder; the difference is what
the recorder added. `examples/a2a-agents/measure.sh` is the harness.

| | Added p50 | Added p99 | Resident | Dropped |
| --- | --- | --- | --- | --- |
| 200 handovers a second, blocking | 0.56 ms | 0.30 ms | 8 MB | none of 2,000 |
| 1,000 handovers a second, blocking | 0.53 ms | 0.43 ms | 9 MB | none of 10,000 |
| 200 handovers a second, streamed | 0.55 ms | 0.45 ms | 8 MB | none of 2,000 |

Above about 2,000 handovers a second the recorder forwards faster than it can sign.
20,000 calls fired at once were all forwarded, at 24 MB resident, and 15,653 observations
were dropped before they became receipts rather than held in memory. That is the designed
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
