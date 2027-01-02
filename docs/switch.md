# Switching an agent off

One command withdraws an agent's access across the systems you have connected, in a fixed
order, and leaves a signed record of what it did. This page is what an operator needs at
the moment they reach for it, and what an engineer needs to set it up beforehand.

**What this repository gives you, and what it does not.** It carries the connectors, which
know how to withdraw access in each system, and the executor, which carries a plan out with
your own credentials. It does not carry the half that compiles a plan and signs it: that is
a control plane, and the token and the trust root for one arrive with an invitation rather
than with the download. Without them `off`, `run`, `show`, `stop` and `follow` have nothing
to ask and nothing to check a plan against. `switch systems` and `switch config` need
neither and work anywhere. The verbs are also behind a build flag that is off by default,
so a release archive or an npm package lists none of them; `cargo build --features switch`
is what puts them in a binary.

Read the last section first if you are deciding whether to trust this. It says what the
switch does not reach.

## What happens when you press it

1. A plan is compiled from the systems you have connected and the systems this agent has
   been seen acting in. It is signed by the control plane and shown to you. Nothing runs.
2. You read the plan, type the agent's name back, and carry it out.
3. Your own executor fetches the signed plan, checks the signature against your trust
   root, and performs each step with your own credentials. Stages run in order. Different
   systems are asked at the same time.
4. Each system is read back afterwards, where it offers a way to read it.
5. A receipt is written for the revocation itself, naming you, the agent, your reason,
   every step with its result and timing, and what the read-back found.

## Setting it up

The switch needs a `[switch]` section in your configuration. Everything that can change
one of your systems is named here, on your machine, and none of it is ever sent anywhere.

```toml
[switch]
# The control plane answers only the accounts it was opened for, and your invitation
# carries the token for yours.
control_plane = "https://api.provaneo.com"
token_file = "/etc/provaneo/control-plane.token"
trust_root = "/etc/provaneo/trust-root.json"
executor_id = "exec-prod-1"

[switch.estate.mcp-gateway]
address = "http://127.0.0.1:8099"
token_file = "/etc/provaneo/gateway-admin.token"
```

`trust_root` is the one file in that list whose contents decide whether any of this is
worth anything, because every plan is checked against it. Install it the way your
invitation says and keep it where only this runner can read it. Do not refetch it from the
control plane and do not let anything overwrite it from there: a key list served by the
same service that signs the plans, and signed by a key inside itself, only proves it agrees
with itself, and whoever could serve you a forged list could sign it too. If a key is ever
rotated, the new root arrives the same way the first one did.

One `[switch.estate.<name>]` per connected system, and the name is the system's own, as
`switch systems` prints it: `mcp-gateway`, `github`, `okta`, `entra`, `slack`, `aws-iam`.
It is not a label of your own choosing. A section named something else is not an error you
will see at startup: the step simply comes back as one this runner holds no credential
for.

One entry per system, so one runner reaches one installation of each kind. Two accounts of
the same kind need a runner each. A plan can still say which installation a step was for,
and your receipts will carry it, but nothing routes on it.

The names this runner holds a credential for go with every request for a plan, and a
system without an entry is left out of the plan by name, with the reason "this runner
holds no credential for it, so nothing here can reach it". It is never quietly dropped: a
reader of a plan would take a system that is simply absent for one the plan covered.

To see what this build can reach, and what it cannot:

```
provaneo-recorder switch systems
```

### Which systems are connectable today

`switch systems` answers this, and it is the only thing that does. There is no table here,
because a status copied onto a page is a status that goes stale, and this page had one that
had already drifted: it called all five systems live-tested and left Entra out, while the
command was reporting Entra as coming soon.

What the command's words mean. **Available** means the connector has been run against a
real account of that kind; a run against a local stand-in does not count, because a
stand-in proves our code and not the API it stands in for. **Coming soon** means the
connector can be seen and is in no plan, dry run included.

Available does not mean every action in a connector has been seen to work. Slack's five
administrative actions need an Enterprise Grid organisation, and AWS's IAM Roles Anywhere
lever is implemented by nothing we can reach, so those are proved by recorded cases alone.
AWS also publishes no call that says whether a deny is being applied yet, so no run shows a
deny being enforced and neither deny declares a read-back. Each connector's own page says
which of its actions a live run covered.

### The gateway's own switch interface

The gateway is the system we run ourselves, so it is the one you turn on here.

**These three flags need a build with the `switch` feature on, the same one the `switch`
subcommand needs, and so they are in no published download.** `cargo build --release
--features switch` produces one. A download from the releases page does not list them
under `gateway --help` and will refuse them as unknown arguments, which is better found
here than by typing the command and being told it does not exist.

Give it an address of its own and a token in a file:

```
provaneo-recorder gateway --config recorder.toml \
  --listen 127.0.0.1:8080 --upstream https://your-tool-server \
  --switch-listen 127.0.0.1:8099 \
  --switch-token-file /etc/provaneo/gateway-admin.token
```

Put that address somewhere your agents cannot reach. Anything that can reach the port and
holds the token can switch an agent off. The token is at least 32 characters and the
gateway refuses to start with a shorter one.

The list of switched-off agents is written to disk before the interface answers, so a
gateway that restarts comes back still refusing them. A revocation a restart undoes is not
a revocation.

A tap cannot refuse a call, so a tap cannot carry a switch. Run the gateway or sidecar
shape if you want one.

## Using it

```
provaneo-recorder switch off \
  --target spiffe://acme.example/ns/prod/agent/refund-bot \
  --reason "credential suspected leaked in ticket 884213"
```

That prints the plan and runs nothing. A reason is required and is kept in the receipt.
Every `switch` verb reads `recorder.toml` in the directory you are in unless you pass
`--config`, the same default `read` and `verify` use.

It ends with the exact command to carry the plan out, which needs the agent's name typed
back:

```
provaneo-recorder switch run \
  --plan rvp_01JQ8F3K2M4P6R8T0V2X4Z6B8D \
  --confirm spiffe://acme.example/ns/prod/agent/refund-bot
```

Four more verbs: `switch follow` waits for work and carries it out, `switch show --plan
<id>` reports what a run did, `switch stop --plan
<id>` stops the stages that have not begun, and `switch on` previews putting the access
back.

`switch config` prints the `[switch]` block itself, with the version that printed it, and
`switch config --json` prints the same thing with the sentence that belongs beside it and
the members to check a rendering against. The block comes out of the type that reads it, so
a member added here cannot leave a stale copy behind somewhere else. The values in angle
brackets are yours: the file fails to start rather than half starting, because an unknown
member and a missing one are both refused.

`executor_id` prints at its default rather than as a blank, because it is the one member
here that has one: a placeholder in it would be accepted and would then name this runner in
every step result it ever reports. It is worth setting only where one system has two runners
and they have to be told apart, and that is also when to add `instance` to that system's own
entry, which the printed block leaves out. Nothing else needs either.

Putting access back is never automatic. It is a run of its own, with a receipt of its own,
because a security team will not trust a switch whose undo they cannot see.

## Leaving it waiting, so nobody has to be here

`switch run` needs a person at this machine typing a plan's identifier, which is the one
thing an incident cannot count on. `switch follow` waits instead:

```
provaneo-recorder switch follow
```

It asks the control plane what has been promoted for this executor, carries out the steps
for the systems this machine holds credentials for, and reports each one. It prints what
it is doing with a time in front of each line, because it runs for weeks between plans.
`--once` works through whatever is waiting and then stops rather than waiting for more,
which is the first thing to run on a new machine: it answers whether this machine can
reach the control plane at all.

A plan is carried out over more than one pass, because the control plane hands over one
stage at a time and a stage does not begin until the one before it has finished. So a
switch off prints its withdrawal, says the plan is still executing, and prints the
read-back on the next pass. The state after each pass comes from the record rather than
from the pass, since a pass over one stage is not the plan.

What it cannot do is decide. The key it presents holds two permissions, reading a plan and
reporting a step, so it cannot request, compile, sign or promote one. A plan nobody
promoted is left where it is. A plan this machine's trust root does not cover is named and
not run, and nothing is reported against it. A refusal about the key itself stops the
process and says so, because waiting longer does not fix a credential.

While nothing is waiting it asks less often, up to a minute apart, and drops straight back
to every few seconds as soon as something arrives. `follow_floor_ms` and
`follow_ceiling_ms` in the `[switch]` section change those two numbers.

Run it as a service on a machine that stays up. It writes nothing of its own: the record of
what happened is the step results and the receipt, and both live where they did before.

## The order the stages run in, and why

| Stage | What happens | Why here |
| --- | --- | --- |
| 1 | Stop new credentials being issued. | Revoking sessions while issuance is open is a loop that never ends. |
| 2 | Sessions and refresh tokens in the identity systems. | The broadest reach per call, and the cheapest to undo if this turns out to have been a mistake. |
| 3 | Standing permissions in the cloud: deny first, then detach. | A deny takes effect for credentials already issued. Detaching alone leaves them live until they expire. |
| 4 | Application access: app installations, bot tokens, the gateway. | Narrower, and where a half-finished withdrawal is least dangerous. |
| 5 | Read each system back and record what was found. | A revocation nobody read back is a hope. This is the part an incident report quotes. |

You can change the order. The change is recorded as a configuration receipt, because the
order you chose is part of what an auditor will ask about.

## What the words in a result mean

**done** The system reported the change applied.

**nothing** There was nothing in that system to withdraw. Not a success: the plan records
that nothing was there and does not call it a revocation.

**FAILED** The system was asked and the change did not apply. The reason says which kind:
rate limited, not permitted, target absent, unreachable, conflict, invalid request, no
credential.

**read back: the access is gone** The system was read afterwards and no longer holds
access for this agent. This is the only phrase that means the access is actually gone.

**could not be read back** We could not read it. This never counts as confirmation,
however many times it is asked.

**partial** A step failed and nothing put it back, so the agent may still have access in
that system. A partial run stays partial until somebody runs the missing steps again.
Nothing rounds it up to done.

## What it does not reach

Every connector states this for itself, and `switch systems` prints it. The general shape:

- A token the agent already holds can keep working until it expires. Withdrawing
  permission is not the same as destroying a credential, and no connector claims to do
  the second.
- A call already in flight is not stopped.
- Nothing the agent has already done is retracted.
- Anything that cached a result, or that the agent reaches by a direct address rather than
  through a connected system, is outside reach entirely.
- At the gateway, the agent is matched on the identity it declares. That identity is
  declared and not checked, by this product or by the protocol.

A plan's state says what was done. It never says what is now true of the world. That
distinction is the reason the read-back exists, and it is why no state here is called
contained, secured or safe.
