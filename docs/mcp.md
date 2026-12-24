# What the MCP adapter records

MCP covers tool discovery and tool invocation between a client and a server. It states
plainly that it is not a records protocol, and nothing in it names the human behind a
call. Both gaps are recorded as gaps.

Two shapes record it. The tap sits inside the pipe to a server the app starts itself. The
gateway stands at the web address an app reaches a server through, which is the only way
to see that traffic at all; [docs/gateway.md](gateway.md) covers the setup and what
differs. The adapter below is the same in both, so the same call produces the same record
either way, bar the transport it names.

## What counts as an action

`tools/call`, and nothing else. `initialize` and `tools/list` are session traffic: they
teach the recorder who is on each end of the connection, which revision was agreed and
what each tool looked like when it was offered, and none of them is an action.

## The fields, and where each one comes from

| Receipt field | Source |
| --- | --- |
| `action.protocol` | `mcp` and the revision, as one string: `mcp/2026-07-28`. The revision half is `protocolVersion` from the initialise result, verbatim. A revision this build has never heard of is recorded as it appeared, not rejected and not normalised. |
| `action.transport` | The transport in use. `stdio` in the tap shape, `http` in the gateway shape. |
| `action.tool` | `params.name`. |
| `action.tool_digest` | The digest of the tool definition as `tools/list` presented it. Absent when the tool was never listed, because an invented digest is worse than none. |
| `action.params_schema_hash` | The digest of that definition's `inputSchema`. |
| `action.adapter` | `mcp/1`: which adapter read this call, versioned apart from the binary. It changes when what is recorded about a call changes, not when the recorder is released. |
| `action.params_hash` | The digest of the canonical form of `params.arguments`, computed in this process. An absent `arguments` member is hashed as an empty object. |
| `action.argument_names` | The argument names, sorted. Names, never values. |
| `action.selectors` | Absent. Selectors are facets the customer declares, and a recorder that fills them in by default has started deciding what matters about somebody else's traffic. |
| `action.resource` | The configured estate, plus the server name and version from the initialise result. In the gateway shape, where the revision in use has no handshake, the address the call was forwarded to. |
| `agent` | `clientInfo` from the initialise request, or from `params._meta` on the call itself in revision 2026-07-28 and later. An agent that never named itself is recorded as `mcp-client:unidentified`. |
| `invocation.chain` | One hop, the calling client. MCP has no delegation chain to carry; A2A does. |
| `invocation.trace_id` | `params._meta.traceparent` where the client sent one. |
| `outcome.status` | `succeeded`, `failed` or `unknown`. |
| `principal` | From configuration in the tap shape. In the gateway shape, from the request header the operator named, recorded with `declared_by`. Declared either way, never authenticated. |

## Why `tool_digest` is the field to look at

It is the digest of the tool definition as it was presented to that agent, on that
connection. If a server later offers a tool of the same name with a different
description, or a different schema, the digest in the record changes while the tool name
does not. Tool substitution is invisible in a log of tool names and visible here.

## How an outcome is decided

| Response | Status | `error_class` |
| --- | --- | --- |
| `result`, no `isError` | `succeeded` | |
| `result` with `isError: true` | `failed` | `tool_error` |
| `error` | `failed` | `jsonrpc_error`, with the code |
| Neither member | `unknown` | `malformed_response` |
| No response seen | `unknown` | `no_response_observed` |

MCP reports a tool's own failure inside an otherwise successful response. The call
succeeded, the tool did not, and the record says the second.

A call the session ended before answering is recorded with `unknown`. Turning it into
`failed` would be the recorder deciding something it did not observe, and the
interrupted session is exactly the one somebody will read later.

## Fixtures

`crates/recorder-core/fixtures/mcp/` holds recorded message pairs and the record each
must produce, compared as canonical bytes by `cargo test`. A change that alters the
record at all fails there, as a diff in review, rather than later as a customer asking
why two receipts for the same call do not match.
