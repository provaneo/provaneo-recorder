# Policy

The engine is ours. The rules are the customer's. The receipt records the digest of
their bundle together with the version of our engine, and that pair is what lets us say,
in writing and truthfully, that we evaluated the rules they wrote rather than deciding
anything ourselves.

Three things this will never do, and they are constraints rather than missing features:
it never authors, suggests, scores or tunes a rule; it never ships a default bundle; and
it never produces an allow that no rule of the customer's asked for.

## Cedar, and why

Cedar is Apache-2.0, it evaluates deterministically, and it embeds in Rust with no
serialisation hop, so a decision happens in the same process as the recording and no
network call sits in anybody's hot path. The engine version is recorded in every receipt
it decided, so a decision can be reproduced later against the engine that made it.

## A bundle

A directory with a manifest, an entity schema and the rule files the manifest lists.

```
bundle.json
schema.cedarschema
policies/00-tools.cedar
policies/10-payments.cedar
```

```json
{
  "schema": "policy-bundle/v1",
  "bundle_id": "example-bundle",
  "version": "1",
  "default": "deny",
  "entity_schema": "schema.cedarschema",
  "policies": ["policies/00-tools.cedar", "policies/10-payments.cedar"]
}
```

`default` has no default. It says what happens to an action no rule matched, and the two
values are the only honest ones:

- `deny`: the action is refused.
- `not_evaluated`: the action is recorded as undecided.

There is no third value, because the third value would be an implicit allow and this
product does not have one. A bundle that states no default is refused at load, with both
choices named in the error.

The bundle's digest covers the manifest and every file it named, hashed as read. Change a
rule and the digest changes, which is how a receipt from last March can be traced to the
exact rules that decided it.

## What a rule can see

The entity model is in `schema.cedarschema`, and every attribute in it is something a
receipt records. That is the design: anything a rule can read is something the record
will later show an auditor.

| Entity | Attributes |
| --- | --- |
| `Principal` | `type`, `idp`, `delegation_id` |
| `Agent` | `name`, `version`, `runtime` |
| `Estate` | `name` |
| `Resource` | `name`, `kind` |
| `Tool` | `name`, `estate`, `protocol`, `transport`, `tool_digest`, `server` |

The request is `principal` acting on a `Tool` under `Action::"call"`, with the calling
agent and the observed selectors in the context. A tool is named `<estate>/<tool>`, so
the same tool name in two estates is two different things to a rule, which is what an
operator means by it.

The last three are a hierarchy, innermost last: a tool is served by a server or another
agent, and that sits in one of your estates. So a rule can be written about a whole estate
and go on being true for a tool nobody had added when it was written:

```
@id("estate.production.no-deletes-from-an-agent")
forbid (principal, action == Action::"call", resource)
when { resource in Estate::"production" && resource.name like "delete*" };
```

Cedar's own word for the thing an action is aimed at is the resource, and here that is the
tool. The entity named `Resource` is the server the tool is served by, which is what the
receipt's resource block names. Its identifier is `<estate>/<server>`, for the same reason
a tool's is `<estate>/<tool>`: two estates may each hold a server of the same name, and a
rule about one must not quietly cover the other. So a rule about one server reads

```
@id("estate.production.payments-api-needs-a-named-human")
forbid (principal, action == Action::"call", resource in Resource::"production/payments-api")
unless { principal.type == "human" && principal has idp };
```

Where the adapter could not read the server, it is named `unknown` rather than left out, so
`in` behaves the same way for the same tool on every run. `examples/policy-bundle` carries
one rule of each shape, so every one of the five entities appears in a rule you can run and
not only in this table.

No parameter value is anywhere in the model, because no parameter value leaves the
recorder. A rule can match on the names of the arguments or the kinds of part sent, which
the adapters observe, and on nothing inside them.

## Naming your rules

Give every rule an `@id`. Cedar numbers rules `policy0`, `policy1` and so on when it
parses a file, and those identifiers end up in the receipt as the rules that produced the
decision. `policy1` tells an auditor nothing. `tools.user-deletion.never-from-an-agent`
tells them what you meant.

```
@id("tools.user-deletion.never-from-an-agent")
forbid(principal, action, resource) when { resource.name == "delete_user" };
```

## Obligations

An `@obligation` annotation on a rule that permits turns the decision into
`allow_with_obligations` and puts the obligations in the receipt. Several are separated
by commas.

```
@id("payments.send.under-a-named-human")
@obligation("notify_finance_channel, retain_7y")
permit(principal, action == Action::"call", resource)
when { resource.name == "payment.send" && principal.type == "human" };
```

Obligations are recorded, never performed here. What the caller does with the set it is
handed is the caller's own behaviour.

## The four decisions

| Decision | When |
| --- | --- |
| `allow` | A rule permitted it and none forbade it. |
| `deny` | A rule forbade it, or nothing matched and the bundle's default is `deny`. |
| `allow_with_obligations` | Permitted by a rule carrying obligations. |
| `not_evaluated` | No bundle, an unreadable bundle, an evaluation error, a body too large for the gateway to read, or nothing matched where the bundle's default is `not_evaluated`. |

A `deny` that came from a rule names the rule in `policy.matched`. A `deny` that came
from the bundle's default names no rule and carries `reason: no_matching_policy`, so the
two are never confused in a record somebody has to defend.

An evaluation error is `not_evaluated` with the error, never an allow and never a deny.
What happens to the action then is the configured fail mode, which is the operator's
documented choice and has no default.

## The test harness

Made to run in the customer's own continuous integration, so a change to their rules is
reviewed like a change to their code.

```
provaneo-recorder policy --bundle examples/policy-bundle \
    --fixtures examples/policy-actions.jsonl
```

It prints the bundle's identity and digest, whether the rules validate against the
bundle's own schema, and the decision each captured action receives with the rules that
produced it. The output is deterministic, so a continuous integration job diffs it and a
reviewer sees what a rule change did before it reaches anybody's traffic.

Add `--bench 2000` to decide every captured action two thousand times and print the
latency spread. The figure to watch is p99 against a bundle the size of yours:

```
node examples/make-large-bundle.mjs /tmp/big 500
provaneo-recorder policy --bundle /tmp/big --fixtures examples/policy-actions.jsonl \
    --bench 2000
```

Run exactly that on two cores of a Xeon at 2.10 GHz, 10,000 decisions over 500 rules:
median 0.41 ms, p95 0.68 ms, p99 0.73 ms, slowest 2.48 ms. On four cores of the same
machine the p99 is 0.54 ms. Two cores is the figure to plan with, because it is the
smaller machine, and the engine is cedar 4.16.0 rather than anything of ours.

A deny in that run is `no_matching_policy`: a generated bundle of 500 rules matches none
of the sample actions, so this measures the cost of deciding, which is what it is for, and
not the cost of a rule that matches. Your own bundle's figure is the one that counts, and
the command above is how you get it.

## Enforced mode

`policy.mode = "enforced"` means a deny is acted on, and it needs a shape that stands in
the path of the traffic. A tap copies traffic and never stands in its path, so enforced
mode with the tap shape is refused at startup rather than quietly observed.

Enforced mode also refuses to start when the bundle will not load, because starting would
mean an implicit allow. In observed mode the recorder starts, says loudly that the rules
could not be read, and records `not_evaluated` with that reason on every receipt: a
recorder that stops recording when the rules break has lost the evidence as well as the
rules.

## Signing a bundle

A digest and a signature answer different questions. The digest in every receipt says
which rules decided it, so two people can agree they are looking at the same bundle. It
says nothing about who published those rules: anyone who can write to the bundle directory
can change a rule, and the digest simply follows them.

```
provaneo-recorder policy --bundle rules/ --sign-with keys/policy.private --key-id acme/policy-2026-12
```

That writes `rules/bundle.sig`, a short statement naming the bundle, its version and the
digest of the files that were read, with a signature over it. Point `policy.public_key` at
the public half, and the recorder checks it before it uses the rules. Enforced mode will
not start without it.

The signing key is not the key that signs your receipts, and it should not be: the receipt
key lives wherever the recorder runs, and the policy key belongs wherever your rules are
reviewed.

## Examples are illustrations

`examples/policy-bundle` exists so the engine has something to run and a reader has
something to copy the shape of. Its `schema.cedarschema` is a working schema, not a
sketch: it is the file the bundle names and the one the engine validates against, and the
entity model in it is the model described above. Nothing loads the example automatically, each file says in its
header that it is an illustration and not a recommendation, and no rule in it is a
baseline, a starting point or a best practice.
