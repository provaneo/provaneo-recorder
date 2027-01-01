# The Okta connector: what it reaches and what it does not

Status: available since 27 December 2026. The connector was run against a real Okta org
that day: the test application was deactivated, read back as INACTIVE and activated
again, the test person was suspended, read back as SUSPENDED and unsuspended, and their
sessions were cleared. Everything was put back. The token behind the run held six
permissions and no super-admin role, which is the narrow set this page recommends.

Checked against the Okta management API specification 2026.44.0 and Okta's developer and
help documentation on 25 December 2026.

## What an agent is, in Okta

One of three things, and the connector covers all three.

An OAuth service application, which is how a machine identity usually authenticates. It
holds a client id and a key, asks Okta for an access token with the client credentials
flow, and uses that token.

An AI agent registered as a workload principal, which is Okta's own product for this and
is newer. An org either has it or does not.

An ordinary user account that somebody runs an agent as. This is common and nobody plans
it: a person creates a service account, a script uses it, and two years later it is an
agent.

## The steps, in the order they run

| Stage | Step | What it does |
| --- | --- | --- |
| 1 | Deactivate the application | Okta issues no further token for it. |
| 1 | Deactivate the AI agent | The agent cannot authenticate. |
| 1 | Suspend the user | The user cannot sign in. |
| 2 | Clear the user's sessions | Okta's sessions end and Okta's refresh tokens for them are revoked. |
| 2 | Revoke the user's grants | Okta issues no new token on their behalf. |
| 2 | Revoke the application's tokens | The application's refresh tokens are revoked. |

## What each step does not reach

**Deactivating an application.** A token Okta has already issued keeps working until it
expires, which on the org authorisation server is one hour, in anything that checks the
token's signature and expiry rather than asking Okta about it. Deactivation also drops
application assignments that came from a group, and activating the application again does
not put those back: somebody has to reconcile them.

**Deactivating an AI agent.** In an org that also routes the agent's calls through Okta's
Agent Gateway, a request carrying an unexpired token is refused as well. Without the
gateway the step does not reach an unexpired token at all. An application the agent is
bound to is deactivated with it.

**Suspending a user.** It does not end a session that is already open or a token that is
already issued. Clear the sessions in the same plan for that. Every group and application
assignment is kept, which is the reason suspension is used instead of deactivation.

**Clearing a user's sessions.** Okta's own words are that it does not clear the sessions
a web or native application created for itself. An application the user is signed in to
stays signed in until that application ends its own session. Okta publishes no call that
lists a user's sessions, so this step cannot be read back and Okta's answer to the
revocation is the only record of it.

**Revoking a user's grants.** It does not reach a token already issued. The user consents
again at the next sign-in, which is why nothing has to be put back.

**Revoking an application's tokens.** Okta's own words are that it does not reach an
access token issued without a refresh token. The client credentials flow issues exactly
those, so for a machine identity this step usually finds nothing to revoke and reports
that it found nothing.

## The gap that matters most

The client credentials flow issues an access token and no refresh token, and Okta's
management API has no call that lists or revokes an access token issued that way. The
token revocation endpoint needs the token itself together with the client's own
authentication, which nobody else has.

So for the identity an agent most often uses, the honest sentence is this. Deactivating
the application stops the next token. A token already issued is accepted for up to an
hour by anything that validates it locally. Okta's introspection endpoint is the only
thing that sees the revocation at once, and whether a resource server asks it is the
resource server's choice and not ours.

## What is deliberately not here

**Deactivating a user.** Okta's documentation calls it destructive and says it cannot be
recovered: the user is deprovisioned from every assigned application. The connector
suspends instead, which blocks sign-in and keeps everything.

**Removing a user's assignment to an application.** It destroys the application-specific
profile held on that assignment with no way to put it back, and deactivating the
application already stops issuance, so the destructive step buys nothing.

## Undoing it

Activating the application, activating the AI agent and unsuspending the user each undo
their step. None of them creates a session or issues a token: the agent or the person
authenticates again.

Clearing sessions, revoking grants and revoking tokens have nothing to undo. Nothing was
destroyed, and access returns when the freeze on issuance is lifted.

## Reading it back

| Step | What is read | What confirms it |
| --- | --- | --- |
| Deactivate the application | The application | Its status reads `INACTIVE` |
| Deactivate the AI agent | The agent | Its status reads `INACTIVE` |
| Suspend the user | The user | Their status reads `SUSPENDED` |
| Revoke the user's grants | The grant list | It is empty |
| Revoke the application's tokens | The token list | It is empty |
| Clear the user's sessions | Nothing | Okta publishes no read for this |

A read that fails is recorded as unavailable. That never counts as confirmation, however
many times it is retried.

## The least the runner needs

Okta recommends an OAuth service application authenticating with `private_key_jwt`, and
the connector is written for that. An API token also works and is the simpler thing for a
test org, but it is not scoped: it carries whatever privileges the administrator who
created it has.

Scopes: `okta.users.read`, `okta.users.manage`, `okta.apps.read`, `okta.apps.manage`. Add
`okta.aiAgents.manage` only if the AI agent step is used.

A scope grant is not enough on its own. A service application also needs an admin role,
and the narrowest useful one is a custom role holding `okta.apps.manage`, `okta.apps.read`,
`okta.users.read`, `okta.users.lifecycle.suspend`, `okta.users.lifecycle.unsuspend` and
`okta.users.lifecycle.clearSessions`, bound to a resource set that covers the agent
applications and nothing else. Those six are what the 27 December run held.

**`okta.users.manage` does not carry user lifecycle.** Okta's reference describes it as
creating and updating a user's own information, and suspending, unsuspending and clearing
sessions each need their own permission in the list above. A blanket manage permission
looks like it covers them and does not.

**A refusal does not tell you which of three things is wrong.** Okta answers 403 with
`E0000006` whether the permission is missing, the target sits outside the resource set, or
the target is an administrator this admin may not touch at any permission level. The third
is the one that wastes an afternoon: a custom admin cannot suspend a super admin, and it
reads exactly like a missing permission. Check what the target is before adding
permissions.

Do not grant the runner a role that can act on super administrators. An off switch that
can disable the people who would investigate it is a worse problem than the one it solves.

## Rate limits

Okta returns 429 with `X-Rate-Limit-Limit`, `X-Rate-Limit-Remaining` and
`X-Rate-Limit-Reset`, the last as an epoch in seconds. It also caps simultaneous
requests, at 75 by default and 35 on the free Integrator plan, and a 429 from that cap
reports a limit and a remaining count of zero with a reset that is only an estimate.

The connector never waits and never retries. It reports the wait Okta asked for and the
executor decides, because a retry loop hidden inside a connector is a revocation that has
not happened and nobody can see why.

## The test account

A free Integrator org from `developer.okta.com/signup` is enough. It allows ten active
users and reduced rate limits, needs a business email address that is not already used by
another org, and is deactivated after 90 days with no sign-ins.

The live test needs an application and a user in that org that exist for nothing else. It
switches each off, reads it back and puts it back, and says in as many words if it leaves
one switched off.
