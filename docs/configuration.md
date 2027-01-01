# Configuration

One file, read once at startup, validated before anything else happens. An unknown field
is an error rather than a shrug: a misspelled setting that is silently ignored is how a
recorder ends up in production doing something other than what the file says.

`provaneo-recorder init` writes this file for you, with both of the choices that have no
default stated in it and a line of explanation beside each. Read on if you are changing
one by hand.

Every path in this file is read as relative to the file itself, not to wherever the
recorder was started. A folder `init` wrote therefore keeps working when the recorder runs
as a service from another directory.

## `schema`

`recorder/v1`. Required.

## `[recorder]`

| Field | Values | Notes |
| --- | --- | --- |
| `shape` | `tap`, `sidecar`, `gateway` | All three are built. `sidecar` runs the gateway in front of a single agent. The shape is configuration, not a separate build. |
| `fail_mode` | `fail_open`, `fail_closed` | **No default.** What happens when policy cannot be evaluated at all. `fail_closed` needs a shape that can refuse (gateway or sidecar) and `policy.mode = "enforced"` with a bundle; it is refused with either missing, because nothing is refused in observed mode and a tap can never refuse an action. It covers a call whose body was too large to read, as well as rules that could not be evaluated. It changes nothing else: receipt writing is asynchronous in every shape. |
| `estate` | any string | The system the actions land in. It is the join key when actions are grouped by the system they landed in, and every receipt carries it, so it is worth agreeing on the name once. |
| `owner` | any string | Optional. Who is answerable for this agent, as your organisation names them. Copied verbatim into every receipt this recorder writes and signed with it, and checked by nothing, so it says who was declared responsible rather than who approved an action, knew of it, or could have stopped it. An empty value or one carrying a control character is refused at load rather than recorded. Leave it out and no receipt carries an owner, which is itself a finding rather than a blank to be filled in later. |

## `[tenant]`

| Field | Notes |
| --- | --- |
| `id` | Opaque. Never a customer name: it travels with every receipt. |
| `epoch` | The key epoch, which appears in `key_id` as `<tenant_id>/<epoch>`. |
| `private_key` | Path to the P-256 signing key. Generate one with `provaneo-recorder keygen`. |
| `trust_root` | Optional. Path to the trust root holding the public half of this tenant's keys, which is what `provaneo-recorder verify` reads. Defaults to `trust-root.json` beside this file. It holds no secret, so it is the file you hand to whoever is checking a receipt. |

Rotation is an epoch change plus a new key. Receipts signed under an earlier epoch stay
verifiable, because the trust root publishes every epoch with its validity window.

## `[policy]`

| Field | Values | Notes |
| --- | --- | --- |
| `mode` | `observed`, `enforced` | Defaults to `observed`. |
| `bundle` | path | Absent until you compile one. `enforced` with no bundle is refused at load, because it would mean an implicit allow. |
| `public_key` | path | The public half of the key the bundle is signed with, as `keygen` writes it. Set it and `bundle.sig` is checked before the rules are used. `enforced` without it is refused: rules nobody signed are rules anyone who can write to the directory can change, and the digest in your receipts would follow them. |

Sign a bundle with `provaneo-recorder policy --bundle <dir> --sign-with <private key>`,
which writes `bundle.sig` beside it. The signature covers the bundle's identifier, its
version and the digest of every file that was read, so a rule changed afterwards stops the
recorder rather than being used. In observed mode a signature that does not check out is
not fatal: the recorder starts, says so, and records `not_evaluated` on every receipt with
that as the reason.

With no bundle configured, every receipt records `decision: not_evaluated` with that as
the reason. That is the honest value. An action nobody evaluated has not been allowed, it
has been watched. With a bundle, the decision in the receipt is the one the engine
reached, beside the identifier and digest of the rules that reached it.

## `[spool]`

| Field | Values | Notes |
| --- | --- | --- |
| `path` | path | One receipt a line, JSON. The chain head lives in `chain.json` beside it. |
| `max_bytes` | integer | Defaults to 64 MiB. |
| `overflow` | `drop_oldest`, `drop_newest`, `stop` | **No default.** `drop_oldest` keeps recording and loses history. `drop_newest` keeps history and loses the present. `stop` records nothing further. A tap then goes on forwarding, because a tap cannot refuse a call; a gateway or sidecar refuses every call with 503 instead of letting it past unrecorded, and has to be restarted. |

A receipt the overflow policy discarded still spends its sequence number, so the loss
leaves a mark rather than disappearing. What the mark looks like depends on where the
loss fell:

- Dropped in the middle, which happens when the spool recovers between drops, the
  verifier names the sequence number where the chain breaks.
- Dropped at the front under `drop_oldest`, the segment no longer starts at the genesis
  digest and the verifier stops saying that it does.
- Dropped at the tip under `drop_newest` or `stop`, the segment is internally consistent
  and the loss is invisible to the chain. Truncation at the tip is what the anchor
  settles, which is the reason receipts are anchored at all.

In every case the recorder also says it on its own output and counts the drops, and the
first receipt of the run records which policy was chosen.

## `[principal]`

| Field | Notes |
| --- | --- |
| `type` | `human`, `scheduled` or `system`. Defaults to `system`. |
| `subject` | Who the agent is acting for, in whatever your own systems call them. `provaneo-recorder init --for <who>` writes this and sets `type` to `human`. |
| `idp`, `delegation_id` | Optional, and only where the deployment genuinely knows them. |

Three things about this field are worth being exact about, because it is the one an
incident report turns on.

**It is declared, not checked.** `subject` is what the operator wrote in this file. The
recorder does not authenticate anybody and cannot: MCP carries no human identity at all.
A receipt therefore says who the operator declared the agent was acting for, which is a
weaker and more honest claim than knowing who it was.

**One name covers the whole run, in the tap.** Every receipt from one tap carries the same
principal, because it comes from this file and the file is read once at startup. If you run
one agent per person, run one recorder per agent and the names are right.

**The gateway can be told per request.** `gateway --principal-header X-Provaneo-Principal`
records the name the call carried, with `declared_by` naming the header it came from, and
falls back to this file when a call carries none. Without the flag the header is ignored,
so a header nobody configured can never become a principal. It is still declared and still
not authenticated. See [gateway.md](gateway.md).

**Leave it out rather than guess.** With no `--for`, the receipt says `system`, meaning
nobody was named, and that absence is itself a finding. A wrong name in an incident report
is worse than an honest blank, so the recorder never infers a human from traffic.

One exception, and it only applies to `replay`. A capture file that carries its own
principal keeps it, because a capture records what was true where it was taken rather than
where it is replayed. The configured principal fills the gap only where the capture names
nobody.

`owner` follows the same rule one step further, and the difference is deliberate. A
capture that names an owner keeps it. A capture that names none gets none: the configured
owner is **not** used to fill that gap, because a capture is somebody else's traffic and an
owner read from this machine's file would be a claim about their agent, signed with your
key. An absent owner on a replayed receipt means nobody declared one, and that is readable
as what it is.

On privacy: `subject` is recorded verbatim in every receipt, so a username or a staff number
is a better thing to put there than an email address, and `init` says so if what you pass
looks like one. The format has a separate `email_hash` field for exactly this reason, a
keyed hash rather than an address, because a bare hash of a short address can be guessed
back. The recorder writes no `email_hash`.

## `[[selector]]`

Absent, and this is the usual case, no argument of any call reaches a receipt in any form.
A receipt carries the argument names and one fingerprint of all of them together, and
nothing else, which is what lets you hand one to an outsider.

That also means a question like "how many of last month's writes went to the payroll
folder" cannot be answered from receipts, because the folder is not in them. A selector is
how you answer it on your own terms: you declare, here, which argument may contribute a
fact, what that fact is called, and how it is reduced on the way in.

| Field | Notes |
| --- | --- |
| `name` | The facet's name in the receipt. Lower-case letters, digits and underscores, and not one of the names the recorder uses for its own settings. |
| `from` | A path into the call's arguments: `amount`, or `account.region` for a nested field. |
| `transform` | `hash`, `prefix`, `bucket` or `enumerate`. |
| `key_file` | `hash` only. A file holding 32 bytes or more of key material that you hold. |
| `length` | `prefix` only. How many characters to keep, 1 to 16. |
| `buckets` | `bucket` only. The interval edges, ascending. |
| `values` | `enumerate` only. The values that may be recorded as themselves. |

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

That records `size` as `<100`, `100-1000` or `>=1000`, and `account` as a keyed hash, so
receipts for the same account can be joined by anybody holding the receipts while the
account number itself is recoverable only by somebody holding your key.

**Two of these reveal nothing, and two of them reveal something.** `hash` and `bucket`
cannot be read back to a value: a bucket answers a question about a population while
telling a reader nothing about any single call. `prefix` records part of the value
literally, and `enumerate` records the value itself when it is one you listed. Both are
deliberate, partial disclosures about your own data, and they are in this file rather than
in the recorder because that choice is yours to make and to defend. The product's promise
is that the recorder puts no value in a receipt on its own, not that no facet you declare
can carry one.

**A facet that cannot be worked out is absent, not empty.** An argument that is not there,
or a bucket over something that is not a number, records nothing at all, rather than a
receipt saying that a fact was wanted and missed.

**The key is yours and is never recorded.** `hash` is HMAC-SHA256 under `key_file`, not a
bare digest, because a bare digest of a short value, an account number or an address, is
guessed back in seconds. The file is read at startup, so a key nobody can read stops the
recorder rather than quietly producing no facets for a week. The path is recorded in the
configuration receipt; the bytes behind it are not.

**Every change is on the record.** The configuration receipt at the start of each run
names the facets declared and carries a digest of the full declaration, so a reader asking
why a facet appears in March and not in February can see when it was declared rather than
take somebody's word for it. `read` says the same thing in a sentence.

## `[anchor]`

Absent means nothing is anchored and nothing at all leaves this machine. Present means a
hash of each batch of receipts, and where that batch sits in the sequence, goes to the
witness named here. `validate` prints which of the two is true, either way, rather than
leaving it to be inferred from a missing section.

| Key | |
| --- | --- |
| `witness` | The witness, as a URL. No default: a default here would be a default to sending something somewhere. |
| `log` | The name this history is anchored under, and the only string you choose that the witness ever sees. It need not be your company's name, and should not be. |
| `token_file` | A file holding the bearer token, on its own line. Read before every attempt, so a rotated token needs no restart. |
| `token_endpoint` | Optional. Where to exchange that token for one scoped to this tenant and to submitting receipts, good for an hour and renewed five minutes before it runs out. `https`, or the loopback address for a local test. A failed renewal waits and retries rather than sending the long-lived token. See docs/shipping.md. |
| `min_receipts` | The smallest batch worth anchoring. Default 1. |
| `max_receipts` | The largest batch sent at once. Default 1,000. |
| `timeout_ms` | Default 10,000. |

What leaves is five values: the log name, a 32-byte root, the number of leaves and the two
sequence numbers. No receipt, no tool name, no argument, nobody's name.
`provaneo-recorder anchor --dry-run` prints the request and sends nothing.

Why it matters is in [anchoring.md](anchoring.md), in one sentence: every other check on a
receipt is a question about the key that signed it, and the holder of that key can answer
it either way.

## `[telemetry]`

Absent, and this is the default, the recorder opens no port and sends nothing anywhere
about itself.

Present, it can do two independent things, either on its own. It serves its own counters
in the text format a Prometheus-compatible scraper reads, and it sends one span per
recorded action to an OTLP collector. Both exist for the same reason: a component you
cannot put on your own alert rota is a component you cannot run, and watching it through
our dashboard is not an answer.

| Field | Notes |
| --- | --- |
| `metrics_addr` | Where the counters are served, such as `127.0.0.1:9464`, which is the OpenTelemetry Prometheus exporter's own default port. Bind to the loopback unless the scraper is on another machine. |
| `otlp_endpoint` | A collector's traces endpoint, usually ending in `/v1/traces`. Plain HTTP is refused except to `127.0.0.1`. |
| `otlp_token_file` | A file holding the collector's bearer token, read before every request so a rotated token needs no restart. |
| `service_name` | How this recorder names itself to the collector. Defaults to `provaneo-recorder`. |
| `timeout_ms` | How long one request to the collector may take. Defaults to 10000. |

```toml
[telemetry]
metrics_addr = "127.0.0.1:9464"
otlp_endpoint = "http://127.0.0.1:4318/v1/traces"
```

What `GET /metrics` answers:

| Metric | Meaning |
| --- | --- |
| `provaneo_recorder_info` | The running version and shape, as labels. |
| `provaneo_receipts_written_total` | Receipts written to the spool. |
| `provaneo_actions_total{outcome}` | Recorded actions by outcome. One less than the receipts written, once per run, because the configuration receipt is not an action. |
| `provaneo_decisions_total{decision}` | Rule decisions by verdict. In observed mode a `deny` here stopped nothing. |
| `provaneo_receipts_dropped_total` | Receipts written and then lost because the spool was full. Each one leaves a gap in the chain. |
| `provaneo_observations_lost_total` | Observations lost before becoming a receipt, because the writer could not keep up. These carry no sequence number, so they leave no gap, which is why they are counted apart. |

**It carries nothing about the traffic that a receipt does not.** A tool name, an outcome,
a decision, the receipt's own id. No argument, no value, and no principal in the span,
because a trace usually lands somewhere with a shorter retention and a wider audience than
the records themselves. A test drives a real tap with a real collector and searches both
the counters and the span for the argument values, the same way the record's own paths are
checked.

**The tap and the gateway serve it, and nothing else does.** `ship` and `anchor` are
one-shot commands: an endpoint that appears and disappears with a command is worse than no
endpoint, and a second process trying to bind the same port while a tap holds it would
make shipping fail for the sake of a counter. What those two did is printed when they run.

**A port already in use stops the recorder at startup.** Somebody who asked to be able to
watch this should be told at once, not discover it from an empty dashboard a week later.
`validate` prints the address either way, including when nothing is configured.

**A collector having a bad afternoon costs the record nothing.** Spans are sent from their
own thread with a bounded queue, nothing is retried, and a span that cannot be queued is
dropped and counted. The receipts are the record; a trace is a convenience.

## Example

```toml
schema = "recorder/v1"

[recorder]
shape = "tap"
fail_mode = "fail_open"
estate = "example-files"

[tenant]
id = "ten_8f2c1a"
epoch = "2026-12"
private_key = "run/keys/tenant.private"

[policy]
mode = "observed"

[spool]
path = "run/spool/receipts.jsonl"
max_bytes = 67108864
overflow = "stop"

[principal]
type = "system"

# Leave this section out and nothing leaves the machine. The address below is a
# placeholder: anchoring needs a witness you have access to, and there is no default.
# See docs/anchoring.md.
[anchor]
witness = "https://witness.example.com"
log = "example-files"
token_file = "run/keys/witness.token"
min_receipts = 1
```

## Files holding a secret

`init` writes the tenant's private key readable by its owner alone, where the system has
such a thing. A token file is yours to place, and the recorder says so on startup when a
file holding a secret can be read by other accounts on the machine. It is a warning and
not a refusal, because you may have given another account deliberate access and a recorder
that will not start is a recorder that records nothing. Nothing in the product ever prints
a key or a token, in a log, a receipt or a span.
