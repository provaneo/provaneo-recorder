# What the A2A adapter records

A2A covers one agent handing work to another: a task, its lifecycle, and the messages
either side of it. The protocol states that it is not a commitment, payment or dispute
protocol. The delegation is visible in the traffic and retained nowhere, and that gap is
what this adapter writes down.

## Three spellings, all live

Version 0.3 named the JSON-RPC operations in slash style, `message/send` and `tasks/get`.
Version 1.0 renamed them to `SendMessage` and `GetTask`, and deployments of both are in
the field. The HTTP+JSON binding of 1.0 names the operation in the path instead,
`POST /message:send` and `POST /message:stream`. The adapter accepts all of them, records
the operation exactly as the wire spelled it in `action.method`, and never rewrites one
into another: which binding a caller used is a fact about the call.

The revision comes from the `A2A-Version` header, which the specification says a client
must send. Where it is absent the specification reads the traffic as 0.3, so the record
says `a2a/0.3-assumed-absent-header` rather than `a2a/0.3`. The difference between an
observed version and an assumed one belongs in the record, not in a footnote.

## What counts as an action

A send: `message/send`, `message/stream`, `SendMessage`, `SendStreamingMessage`, and in
the HTTP+JSON binding `message:send` and `message:stream`. Reading a task's state is not
an action, it is somebody asking how an action went, and a receipt per status poll would
bury the record it is meant to produce.

## The fields, and where each one comes from

| Receipt field | Source |
| --- | --- |
| `action.protocol` | `a2a` and the revision, as one string. |
| `action.method` | The JSON-RPC method, verbatim, in whichever spelling arrived. |
| `action.tool` | The skill the caller named in `metadata.skillId`. Where none was named, the method, because A2A delegates work rather than calling a named function. |
| `action.tool_digest` | The digest of the called agent's card, where the deployment resolved one. A card that changes its skills under the same name is visible here and nowhere else. |
| `action.adapter` | `a2a/1`: which adapter read this handover, versioned apart from the binary. It changes when what is recorded about a handover changes, not when the recorder is released. |
| `action.params_hash` | The digest of the message parts, computed in this process. The instruction that was handed over is never carried. |
| `action.part_kinds` | Which kinds of part were sent. 0.3 carried an explicit `kind` of `text`, `file` or `data`; 1.0 made the part a oneof, so the member itself names it: `text`, `raw` (file bytes), `url` (a file by reference) or `data` (structured). The shape of what was handed over, never the thing itself. |
| `action.resource` | The configured estate, plus the called agent's name and version. |
| `agent` | The calling agent. An agent that never named itself is `a2a-agent:unidentified`. |
| `invocation.chain` | Two hops: the caller, then the agent it called. |
| `invocation.session_id` | `contextId`, which is A2A's own grouping of one conversation. As with the task id, a conversation the caller did not name is read from the answer. |
| `invocation.task_id`, `invocation.reference_task_ids` | The task this call created and the tasks it was built on. A fresh delegation names no task in the request, because the called agent assigns it, so the id is taken from the answer, or from the first event of a streamed answer. Where the request did name one, that is the one recorded. |
| `invocation.trigger` | `user_message` or `agent_delegation`, from the message role. An unrecognised role is recorded as `role:<value>`. |
| `outcome.status` | From the task state. |
| `outcome.code` | The task state as the wire spelled it, so a reader never has to guess which version produced the record. |
| `principal` | From configuration, or from the header the gateway was told to read, in which case `declared_by` names that header. A2A carries no identity for the human behind a delegation, so either way this is declared and not authenticated. |

## How a longer chain is rebuilt

A2A gives three links and no more: `contextId` groups the conversation, `taskId` names
this piece of work, and `referenceTaskIds` names the tasks this one was built on. The
chain in one receipt is therefore two hops, which is what that one call showed.

The format allows more than that. `invocation.chain` is an ordered list of hops, and a
reader should expect any length in it. This recorder writes the two it observed, because
two is what one call shows it, and a longer delegation is joined across receipts
afterwards rather than written into any one of them. So a receipt carrying two hops is not
a truncated chain: it is the whole of what that call could be seen to contain.

A delegation three agents deep is rebuilt by joining `reference_task_ids` across
receipts, which is the only link the protocol actually provides. The adapter carries the
identifiers and stops there. Inventing hops nobody observed would make the chain look
complete and make an incident report wrong.

## How an outcome is decided

| Task state, either spelling | Status | `error_class` |
| --- | --- | --- |
| `completed` | `succeeded` | |
| `failed` | `failed` | `task_failed` |
| `rejected` | `failed` | `task_rejected` |
| `canceled` | `failed` | `task_canceled` |
| `submitted`, `working`, `input-required`, `auth-required` | `unknown` | `task_not_terminal` |
| A state this build does not know | `unknown` | `task_state_unrecognised` |
| A send answered with a message rather than a task | `succeeded` | |
| A JSON-RPC error | `failed` | `jsonrpc_error`, with the code |
| An HTTP+JSON error, which is a status code and not a JSON-RPC error object | `failed` | `http_error`, with the status |
| A stream that ended with no terminal state | `unknown` | `stream_ended_without_terminal_state` |
| A call the gateway did not forward, because a rule denied it | `failed` | `refused_by_policy` |
| A call the called agent never received | `unknown` | `upstream_unreachable` |
| No response seen | `unknown` | `no_response_observed` |

A task still working has an outcome nobody has observed yet. That is `unknown`, and
where it ended up is a later receipt rather than a guess in this one.

## Recording A2A traffic

A2A runs over HTTP, so there is no pipe for the tap shape to sit inside. Live recording
is the gateway shape: the recorder becomes the address the caller sends to, forwards
every byte of a handover it allows, and writes a receipt for each one. Unlike the tap, a
gateway can refuse a call. How to set it up, what it refuses,
and what it costs are in [gateway.md](gateway.md).

```
provaneo-recorder gateway --config recorder.toml \
  --listen 127.0.0.1:8080 --upstream https://invoice-agent.internal
```

The other way in is `replay`, which records traffic another tool captured:

```
provaneo-recorder replay --config recorder.toml capture.jsonl
```

A capture is one exchange a line, and an adapter fixture is exactly the same shape, so a
fixture is a capture and a capture can be checked in as a fixture. Because the adapters
are pure functions, a capture replayed later produces the record the recorder would have
written at the time, which is what makes a customer's captured problem reproducible here.
