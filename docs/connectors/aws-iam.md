# The AWS connector: what it reaches and what it does not

Status: coming soon. The code is finished, passes the shared test set, and has been run
end to end against a local mock. It has never run against a real AWS account, and a mock
proves our code and not the API it stands in for, so it stays coming soon until it has.

Checked against the AWS IAM user guide and API reference on 25 December 2026.

## The thing almost everybody gets wrong

The pattern everyone quotes is the one behind the console's "Revoke active sessions"
button: an inline policy on the role that denies everything, conditioned on
`aws:TokenIssueTime` being earlier than the moment the button was pressed. It denies every
session issued before that moment, and nothing else.

An agent running on EC2, ECS, Lambda or IAM Roles Anywhere does not care. It asks the
instance metadata service, or the container credentials endpoint, or Roles Anywhere, for
fresh credentials. It gets a session issued after the cutoff. It carries on.

An unconditional deny is the difference between switching an agent off and slowing it down
until its next credential refresh.

So this connector puts two steps in stage 3, in this order:

1. An unconditional deny on the role. This is the switch.
2. A deny on sessions issued before a cutoff the signed plan names. This keeps those
   sessions dead after somebody lifts the first one.

Removing the unconditional deny is how access comes back. The session deny is removed
separately and last, because removing it revives any session from before the cutoff that
has not expired.

## The steps, in the order they run

| Stage | Step | What it does |
| --- | --- | --- |
| 1 | Deactivate an access key | That long-term key signs nothing. |
| 1 | Disable a Roles Anywhere profile | The profile hands out no new AWS credentials. |
| 3 | Deny everything on the role | Every permission the role has is overridden. |
| 3 | Deny sessions issued before the cutoff | Those sessions stay dead. |

## What each step does not reach

**Deactivating an access key.** A temporary session the key has already obtained keeps its
own permissions until it expires, so it is paired with the deny on the role. The key is
deactivated and not deleted, because AWS cannot undo a deletion.

**Disabling a Roles Anywhere profile.** It does not reach a session the profile has already
handed out, which keeps working until it expires. It affects every workload using that
profile, not only the one being switched off. A per-certificate block is a different
mechanism, through a revocation list, and checking a distribution point can take up to
half an hour to notice a new list.

**Denying everything on the role.** It does not destroy a credential. The AWS command line
keeps a cached credential until it expires, and that credential is refused rather than
removed. It applies to everything using the role and not only to the agent, so a role
shared between an agent and something real takes both down. It cannot be used on a role
AWS manages for one of its own services, or on a role IAM Identity Center issues, which is
revoked in Identity Center instead. Anything the agent holds that is not this role, another
role, another key, a session it got by assuming something else, needs its own step.

**Denying sessions issued before the cutoff.** On its own it stops nothing. A session
issued after the cutoff is unaffected, and a long-term access key carries no issue time for
the condition to test.

Outside IAM altogether, and the connector claims nothing about any of it: database
passwords, third-party API keys, tokens the agent was issued by something else, data it has
already read, connections it already has open, and work it has already started.

## Why the deny cannot be confirmed

IAM is eventually consistent. AWS's own words are that a change might not be visible until
previously cached data times out, and that you should verify changes have propagated before
production workflows depend on them. No upper bound is published. There is one IAM control
plane and a separate data plane in every region. The console's own cutoff adds about 30
seconds as a margin, which is a margin and not a guarantee.

Reading the policy back proves it is stored. It does not prove that any region is enforcing
it yet, and AWS publishes no call that would. So the read-back for both deny steps answers
"not supported" and says exactly that.

That is a deliberate choice and it costs us something: a receipt for an AWS switch-off
shows a stored policy and not a confirmed absence. The alternative is to read the policy
back and call that confirmation, which would be the one dishonest sentence in this estate.

The two steps whose effect is the access itself do read back and do confirm: a key that
reads back inactive, and a profile that reads back disabled.

## When the role has no room

Every inline policy on a role shares one budget of 10,240 characters. A role that is
already full refuses the deny, and retrying never helps because it is a quota and not a
rate.

An agent left running because its role had no room is the worst outcome available, so the
connector falls back to attaching `arn:aws:iam::aws:policy/AWSDenyAll`, the managed policy
AWS maintains for exactly this, and says in the step result that it did. Undoing it detaches
that policy.

## What is deliberately not here

**Deleting an access key.** AWS cannot undo it. Deactivating blocks the key completely and
is reversed by one call.

**Detaching managed policies and deleting inline policies.** They destroy the only record
of what the role could do, and a connector cannot put back a document it did not write
down. The unconditional deny overrides every allow anyway, including allows granted by a
resource's own policy, which detaching would miss.

**Deactivating an MFA device.** It takes away a protection rather than taking away access.

**Changing the role's trust policy.** It stops new sessions, which the deny already covers,
and restoring it depends on a saved document and on every principal that document named
still existing.

## Undoing it

Each step has one call that undoes it: activate the key, enable the profile, delete the
deny policy, delete the session deny policy. Access returns over an unstated period rather
than at once, for the same consistency reason it went away over one.

Undo the session deny last. Doing it first revives every session from before the cutoff
that has not yet expired.

## The least the runner needs

Scope every statement to a path that holds the agent roles, such as
`arn:aws:iam::111122223333:role/agents/*`, and never to `*`.

Read: `iam:GetRole`, `iam:GetRolePolicy`, `iam:ListRolePolicies`,
`iam:ListAttachedRolePolicies`, `iam:ListAccessKeys`, `iam:GetAccessKeyLastUsed`.

Write: `iam:PutRolePolicy`, `iam:DeleteRolePolicy`, `iam:UpdateAccessKey`, and
`iam:AttachRolePolicy` with `iam:DetachRolePolicy` restricted by condition to the
`AWSDenyAll` managed policy alone, so that the fallback works and nothing else can be
attached.

Roles Anywhere, only if used: `rolesanywhere:GetProfile`, `rolesanywhere:DisableProfile`,
`rolesanywhere:EnableProfile`, and `iam:PassRole` conditioned on
`iam:PassedToService` being `rolesanywhere.amazonaws.com`, which enabling a profile
requires.

Two warnings that belong in the customer's own review rather than only in ours.
`iam:PutRolePolicy` cannot be limited to a particular policy name or document, so a
principal that holds it over a role can give that role any permission at all. And the
runner's policy should end with an explicit deny on the runner's own role, so that an off
switch cannot switch itself off. The plan engine refuses a plan that would do that, and a
policy that also refuses it is the belt to that pair of braces.

## Throttling

IAM answers `Throttling: Rate exceeded` with an HTTP 400, which read by status alone would
be an invalid request that nothing ever retries, so the connector reads the error code AWS
puts in the body. The quotas cannot be raised. AWS publishes no requests-per-second figure
for IAM, so nothing in the code assumes one.

`LimitExceeded` arrives as a 409 and is a resource quota rather than a rate. Retrying it
never helps, which is why the deny falls back to the managed policy instead.

## A note on the wire

IAM does not speak JSON. It answers in XML, with lists written as repeated `member`
elements, and asking for JSON changes nothing. This was found by running the connector
against a local mock, where a read-back that expected JSON quietly found nothing at all.
The connector itself reads a normal JSON value, as it does for Okta and for Entra, and the
AWS client turns the XML into that shape.

IAM is also global: it is reached at one endpoint and signed in `us-east-1` whatever region
the runner sits in. Roles Anywhere is regional.

## Testing it

The live test passed on 27 December 2026, against a real account, which is what moved this
connector to available. Before that it was proved two ways, and those two still run on
every change.

The shared test set replays recorded request and response pairs, and fails if the connector
asks for anything other than what was recorded.

The local mock run, against moto, exercises the whole path: the request is built,
form-encoded, signed, sent, and the answer is read. It writes the deny, reads the stored
policy back, removes it, confirms it is gone, deactivates a key, reads it back as inactive,
activates it, and checks that a role the account does not hold is reported as a skip and
not as a success.

What neither proves is that a deny denies. No mock in reach evaluates an AWS condition key:
moto applies a date condition whose cutoff is in the year 2000, so a test asking "is the
agent refused now" would pass for the wrong reason. Moto also authenticates an inactive
access key and allows a role to be assumed against a trust policy that denies it. Those are
not criticisms of moto, which does not claim to be an authorisation engine. They are the
reason a green mock run never moved this connector, and the live run did not change them
either: it proved the calls work against the real API, never that a deny is being applied.

### What the live run will need, which is more than the connector uses

The test user's permissions are wider than the connector's calls, on purpose. The live run
reads the stored policy back with a plain `GetRolePolicy` of its own rather than through the
connector, so that what was written is checked rather than merely that something was, and it
cleans the `AWSDenyAll` fallback off with `DetachRolePolicy`. So the test user needs
`iam:GetRolePolicy` and `iam:DetachRolePolicy` on top of `iam:PutRolePolicy`,
`iam:DeleteRolePolicy` and `iam:AttachRolePolicy`.

`DetachRolePolicy` reads as a contradiction and is not one. The connector is asserted never
to send it except against `AWSDenyAll`, and the test sends it directly. A test that could
only clean up through the thing it is testing would hide a failure to clean up.

### The account is not a standing asset

An AWS account opened since July 2025 runs a free plan that ends at six months or when the
credit is gone, whichever comes first, and AWS then closes the account with 90 days to
recover it. The Okta org can be returned to next year; this account cannot be assumed to be
there. Anything written here that depends on rerunning the live test should say which
account it means and when that account expires, and a rerun after the plan ends needs a new
account and new values in the settings file.

### The signature

The signature is proved separately, against a pinned value worked out from AWS's published
steps by a second implementation. That matters more than it looks: a wrong signature is
refused with the same message as a wrong credential, and no mock verifies a signature at
all.
