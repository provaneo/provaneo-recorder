# Shipping receipts

The recorder writes every receipt to a local spool file first. Shipping is the
separate step that moves those lines to a collector over HTTP. The two are
deliberately separate: the recorder never waits for a network, and a collector
that is down costs nothing but disk.

    [ tap / replay ] --> spool.jsonl --> [ ship ] --> collector

## Configuration

```toml
[ship]
endpoint = "https://receipts.example.com/v1/receipts"
token_file = "/etc/provaneo/ingest.token"
# token_endpoint = "https://your-collector/v1/token"   # optional, see below

batch_max_receipts = 100       # how many receipts in one request
batch_max_bytes = 1048576      # or this many bytes, whichever comes first
backoff_initial_ms = 500       # first wait after a failed attempt
backoff_max_ms = 60000         # the wait never grows past this
timeout_ms = 10000             # per request
interval_ms = 5000             # pause between passes under --follow
```

`endpoint` must be `https`, unless it points at the loopback address, which is
there so that a local stand-in can be used in testing. A plain `http` endpoint
on any other host is refused at startup rather than quietly sending receipts in
the clear.

`token_file` holds a bearer token on one line. It is read again before every
attempt, so a rotated token takes effect without restarting the process.

## A token that expires

Set `token_endpoint` and the token in the file stops being the token that travels.
Before each batch the recorder exchanges it for one scoped to this tenant and to
submitting receipts, good for an hour, and renews that five minutes before it runs
out. What goes over the wire with every batch can then do one thing for one customer
for one hour, so a token read off a terminal, kept in a proxy's log or left in a crash
report stops working on its own.

Three things this does not do, so that nothing here is read as more than it says:

- **It does not protect the long-lived token.** That still sits in `token_file` on this
  machine and is what asks for each short-lived one. `token_endpoint` must be `https`,
  or the loopback address for a local test, and a plain `http` endpoint on any other
  host is refused at startup, because that request carries it.
- **It never falls back.** If a renewal fails, the recorder waits and tries again with
  the same backoff it uses for an unreachable collector, and the receipts stay spooled.
  It does not send the long-lived token instead, which is the thing this setting exists
  to stop. A token already in hand and still inside its hour is used while renewals are
  failing.
- **It is not stored.** The short-lived token stays in memory. A restart costs one
  request for a new one.

The ledger you ship to has to offer the exchange, and `token_endpoint` is whichever
address it documents for it. The contract is one request: the long-lived token in the
authorization header and `{"tenant":"<your tenant>"}` as the body, answered with
`{"token": "...", "expires_in": 3600}`.

## Sending them to Provaneo

Everything above works against any collector, ours included. If you have an account,
this is the configuration for it:

```toml
[ship]
endpoint = "https://receipts.provaneo.com/v1/receipts"
token_endpoint = "https://receipts.provaneo.com/v1/token"
token_file = "/etc/provaneo/ingest.token"
```

<!-- These two addresses are published in one other place, as the ship block on
     provaneo.com/start/ and as the ship field of provaneo.com/recorder/install.json.
     If the collector ever moves, this copy is the one that goes stale quietly, because
     it ships inside an archive a reader may have downloaded months earlier. -->

The credential for `token_file` is issued in the console. It is shown once, it looks
like `prvk1.<identifier>.<secret>`, and it belongs in a file of its own that only the
user the recorder runs as can read. It submits receipts for one account and does
nothing else: it cannot read a receipt, read the account or list credentials.
Revoking it in the console stops it being accepted, and a revoked credential stays
listed as revoked rather than disappearing.

`token_endpoint` is optional here as everywhere, and setting it means the credential
in that file stops being what travels, on the terms described above. Everything in
this guide that is true of a collector you run yourself is true of this one: the
shipper moves signed bytes, keeps the spool until the collector has answered for a
batch, and refuses to send a long-lived credential in place of a short-lived token.

## Running it

```
provaneo-recorder ship --config recorder.toml            # one pass, then exit
provaneo-recorder ship --config recorder.toml --follow   # a pass every interval
```

One pass reads from the cursor to the end of the spool and stops. `--follow`
keeps going and is what a service unit would run.

## What the guarantees are

**At least once, never fewer.** The cursor is the chain sequence of the last
receipt the collector has answered for, saved only after that answer. It is a
sequence rather than a position in the file because the overflow policy
rewrites the spool from the front, and a position would then point into the
middle of receipts that had never been sent. A crash between sending and
saving costs a repeated batch, which the collector removes
by `receipt_id`. The reverse order would cost evidence, which is the one thing
this component exists to protect.

**Duplicates are expected and harmless.** The collector answers with how many
receipts it accepted and how many it already held. A pass that sends five
receipts a second time reports five duplicates and changes nothing.

**Order is preserved.** Receipts are sent in spool order, in batches, and a
batch is never split or reordered.

## How it answers each kind of failure

| What happened | What the shipper does |
| --- | --- |
| Nothing listening, connection reset, timeout | Waits and tries the same batch again. Nothing is discarded. |
| HTTP 408, 429, or any 5xx | The same. The collector is up but not ready. |
| Any other 4xx (401, 403, 404, 422) | Stops the pass, keeps every receipt and leaves the cursor alone. Exit status 2. |

The split matters. A refusal means retrying will not help: a wrong token, a
tenant that is not known, an endpoint that is not there. Hammering it is noise,
and a shipper that treats a refusal as an outage will retry a bad token for
ever. So the process stops and says so, in plain words, and the receipts stay
where they are until somebody fixes the cause.

Waiting uses exponential backoff with full jitter: the wait doubles after each
failed attempt, capped at `backoff_max_ms`, and the actual wait is a random
value between zero and that figure. Jitter matters when many recorders come
back at once after a collector restarts.

## What the collector has to do

Very little, which is the point.

1. Accept `POST` with `content-type: application/x-ndjson`, one receipt per
   line, and a `authorization: Bearer <token>` header.
2. Reject a wrong token with 401, not 500.
3. Store each line by its `receipt_id`, ignoring one it already holds.
4. Answer 2xx with `{"accepted": <n>, "duplicates": <n>}`.

`examples/ingest-stub.mjs` is a 60-line Node implementation used in testing. It
is a stand-in, not a product: it appends to a file and keeps the identifiers it
has seen in memory.

```
INGEST_TOKEN=a-token node examples/ingest-stub.mjs 8787 ledger.jsonl
```

## What it does not do

The shipper does not sign, chain, anchor or verify. It moves bytes that were
already signed where they were produced. A receipt that arrives at a collector
carries exactly the digest it had on the machine that recorded it, which is why
anyone can check it later without trusting either the collector or the wire.
