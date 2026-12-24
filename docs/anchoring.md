# Anchoring: the check your own key cannot pass

A receipt is signed with a key you hold. That signature establishes two things, and it is
worth being exact about which: the record was written by the holder of that key, and
nobody without the key has altered it since. Everything the reader checks offline rests on
those two facts.

Neither of them is a statement about you.

Given the key and the spool, the operator of a recorder can open a receipt, change a
value, sign it again, recompute the `prev_hash` of every receipt after it and sign those
too. It takes a few lines of script. The result passes the canonical-form check, the
signature check and the chain check, because all three are questions about that key, and
the key answered them.

Anchoring brings in a party that cannot be asked twice.

## What it does

The digests of a batch of receipts are hashed into a Merkle tree. The root of that tree,
32 bytes, goes to a **witness**: a service that keeps its own signing key, stamps the root
with its own clock, signs it as a checkpoint, publishes it where anyone can read it, and
refuses to sign a second, different root for a range it has already covered.

After that, a rewritten receipt has a different digest, so it no longer sits under the
root that was witnessed, and the inclusion check fails. The key holder can still change
the receipt. They cannot make the change fit a root that was signed before they made it,
and they cannot get a second root signed for the same stretch of history.

## What leaves this machine

Five values, and the command prints them before it sends them:

```
{
  "log": "acme-prod",
  "root": "sha256:17822e3206e36394a22b941932048a4866722b60cf7c7c69274196d3ffaae705",
  "tree_size": 8,
  "sequence_from": 0,
  "sequence_to": 7
}
```

No receipt, no tool name, no argument, no file path, nobody's name. The log name is the
only string you choose, and it does not have to be, and should not be, your company's
name. There is no code in the anchoring path that reads a receipt's content, which is a
stronger statement than an assurance that it does not send one.

Run `provaneo-recorder anchor --dry-run` to see the request and send nothing.

## Turning it on

Anchoring is off until you add an `[anchor]` section. Without one, nothing is anchored and
nothing leaves the machine, and `provaneo-recorder validate` says so in as many words.

It is also the one part of this that needs something outside the download. You need a
witness you have access to, and its address and token go in the section below. There is no
default, deliberately: a default would be a default answer to the question of whom you are
asking to hold you to your own records. Provaneo runs a witness for its own records, and it
is not open to outside users, so this means a witness you run.

Running one is a deploy rather than a build. The code is published at
[provaneo/provaneo-witness](https://github.com/provaneo/provaneo-witness) under Apache-2.0,
and it is a single Cloudflare Worker with a database and a signing key of its own. What it
has to answer is small: this command posts a batch to `/v1/checkpoints`, and a reader asks
for `/v1/logs/<log>` and `/v1/key`. The checkpoint format is in the receipt specification,
and `provaneo-recorder anchor --dry-run` prints exactly what yours would receive, so you can
see the whole exchange before you stand anything up.

```toml
[anchor]
witness = "https://witness.example.com"
log = "acme-prod"
token_file = "witness.token"
min_receipts = 1
```

`token_file` holds the bearer token the witness issued you, on its own line. It is read
before every attempt, so rotating it needs no restart. `min_receipts` is the smallest
batch worth anchoring: 1 suits a quiet estate, a busy one is better served by waiting.

Then:

```
provaneo-recorder anchor --config recorder.toml
```

It writes, beside the spool:

```
anchors/state.json                        how far this history has been anchored
anchors/ckpt_00000000.checkpoint.json     the signed checkpoint
anchors/ckpt_00000000.receipts.jsonl      the receipts it covers, each with its anchor
anchors/index.jsonl                       one line a receipt: digest and anchor
```

The spool itself is not touched. It is append-only and a running recorder owns it, so
anchoring adds files and never rewrites a line.

Run it on a timer. Every minute is reasonable; so is every hour. The interval is the size
of the window described under "What this does not cover".

## Checking an anchored receipt

Give the reader the receipt, the chain segment and the checkpoint:

```
provaneo verify receipt.json \
  --trust-root trust-root.json \
  --chain anchors/ckpt_00000000.receipts.jsonl \
  --checkpoint anchors/ckpt_00000000.checkpoint.json
```

```
inclusion    proved           (checkpoint ckpt_00000000, log index 3, logged
                               2026-12-24T08:47:09.457Z,
                               checkpoint signed by provaneo-witness/2026, covering
                               sequence 0 to 7)
```

**Take the checkpoint from the witness, not from the person handing you the receipts.**
This is the part that matters and the part that is easy to get wrong. A checkpoint that
arrives in the same folder as the receipts was chosen by whoever assembled the folder. The
witness publishes every checkpoint it holds, with no token required:

```
curl https://witness.example.com/v1/logs/acme-prod
```

Compare the two:

```
provaneo checkpoints from-the-witness.json anchors/ckpt_00000000.checkpoint.json \
  --trust-root trust-root.json
```

The same applies to the witness's public key. If you take that from a trust root the
tenant published, you are checking the tenant's signature against the tenant's claim about
whose key it is. `GET /v1/key` on the witness gives you the key from the witness.

## What a rewrite looks like from the outside

An operator who edits a receipt and re-signs the chain, leaving the anchor in place:

```
canonical    ok
signature    valid
chain        contiguous
inclusion    not proved       (the path does not reach the root the proof names)
```

An operator who takes the anchor member off instead:

```
inclusion    anchor removed   (checkpoint ckpt_00000000 covers sequence 3, and this
                               copy of that receipt carries no anchor member,
                               a receipt the log has covered cannot stop being
                               covered)
```

That line is only reached from a checkpoint whose own signature verifies against a log in
the trust root. Sequence numbers run per tenant, so a checkpoint from another log can
cover the same numbers with nothing wrong having happened, and anybody can write a file
claiming any range. Where the reader cannot authenticate the checkpoint it says the weaker
true thing instead: the receipt is not yet anchored, and a checkpoint was supplied that
could not be checked.

An operator who asks the witness to anchor the rewritten history:

```
The witness refused this batch: the witness already holds a checkpoint for this
range, with a different root.

  witnessed  sha256:17822e32... as ckpt_00000000
             at 2026-12-24T08:30:54.289Z
  offered    sha256:4b886f89...
```

None of these says who changed the record, or why. They say that the copy in front of you
is not the copy that was anchored.

## What this does not cover

Four things, stated plainly because each of them is the first question a careful reader
asks.

**A change made before the batch was anchored.** Between a receipt being written and its
batch being witnessed, the record is held entirely by the key holder, and a change in that
window leaves nothing behind. Anchoring bounds that window to the interval you choose. It
does not remove it. Anchoring every minute means a minute of exposure; anchoring once a
day means a day of it.

**A stretch nobody anchored.** A history anchored from sequence 500 onward says nothing
about sequences 0 to 499. `provaneo checkpoints` reports an uncovered stretch for exactly
this reason, and reports it as information rather than as a failure, because starting to
anchor at some point is normal and not suspicious.

**What the witness itself says.** The witness tells you that a root was shown to a party
the key holder does not control. It does not prove that to the world. A reader is trusting
the witness not to have signed two histories under one log name and shown each of them to
a different person. A public transparency log replaces that trust with a proof, and this
is not one.

**Anything about whether the action was right.** An anchored receipt is evidence that a
record has not changed. It is not evidence that the action it records was permitted,
correct, or safe, and the reader says so at the end of every run.
