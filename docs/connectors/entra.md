# The Microsoft Entra connector: what it reaches and what it does not

Status: coming soon. The code is finished and passes the shared test set. It has never
run against a real Entra tenant, and it cannot be connected or used in a switch-off until
it has.

Checked against the Microsoft Graph and Microsoft Entra documentation on 25 December
2026. Every call the connector makes is on Graph v1.0. Nothing in it depends on a beta
endpoint.

## The two things worth knowing before anything else

**Entra has no session revocation for a workload identity.** `revokeSignInSessions`
exists for a user and for nothing else. For a service principal the documented lever is
`accountEnabled`, and that is what this connector uses. It is one call, it stops new
tokens, and it is the only change Entra treats as a critical event for a workload.

**A managed identity cannot be switched off through Graph at all.** Microsoft's own words
are that a managed identity's service principal can be granted access and permissions but
cannot be updated or modified directly, and Entra's continuous access evaluation for
workloads excludes managed identities outright. A managed identity is switched off at the
Azure resource it is attached to, which is a different API and outside this connector.
The connector does not pretend otherwise: a step aimed at one is refused by Entra and
reported as refused.

## The steps, in the order they run

| Stage | Step | What it does |
| --- | --- | --- |
| 1 | Disable the service principal | Entra issues it no further token. |
| 1 | Disable the user account | The user cannot sign in and gets no new token. |
| 2 | Revoke the user's sign-in sessions | Refresh tokens and browser cookies are invalidated. |

## How fast it actually takes effect

This is the part a security team will ask about, so it is written out rather than
summarised.

Disabling stops Entra issuing the next token. A token already issued keeps working until
it expires. Entra's default access token lifetime is randomised between 60 and 90 minutes,
averaging about 75, and a tenant policy can set it differently, so nobody should be told
"an hour". A managed identity's token is cached by the Azure infrastructure for about 24
hours, and there is no way to force a refresh.

Continuous access evaluation can cut that delay to within about 15 minutes, and it comes
with conditions. For a user it covers services that have adopted it, such as Exchange,
SharePoint and Teams, with clients that can handle a claims challenge. For a workload
identity it is narrower still: Microsoft Graph only, single-tenant line-of-business
service principals only, no multitenant applications and no managed identities. The
events it acts on for a workload are the service principal being disabled or deleted, or
flagged as high risk. Removing a secret, removing an app role assignment and deleting a
consent grant are not among them.

So the sentence that is true in every case is this. The step stops new tokens. Whether
anything stops using the token it already has depends on the service, and for a managed
identity it can be most of a day.

## What each step does not reach

**Disabling a service principal.** It does not reach a token already issued, within the
lifetimes above. It does not reach a token minted by a downstream system from that token.
It cannot be used on a managed identity.

**Disabling a user account.** It does not reach a token already issued, which keeps
working until it expires. The account, its groups and its assignments are untouched, so
enabling it again restores it as it was.

**Revoking a user's sign-in sessions.** Microsoft notes a delay of a few minutes. It does
not invalidate an access token already issued, except at a service that acts on continuous
access evaluation. Microsoft's own words are that Entra cannot revoke a session token an
application issued for itself, so an application the user is signed in to stays signed in
until that application ends its own session. It does not reach an external user's
sessions. Nothing is destroyed: the user signs in again once the freeze is lifted.

## What is deliberately not here

**Removing a client secret.** Entra cannot restore a removed secret, only issue a
different one that somebody then has to redistribute. Disabling the service principal
already stops every token, so the irreversible step buys nothing. Key credentials are
worse: adding a key back needs a proof signed with one of the application's own private
keys, which nobody else has, so a connector that removed a key could never put it back.

**Removing app role assignments and deleting delegated permission grants.** Both destroy
the only record of what was granted, and a connector cannot put back what it did not write
down. There is a second reason to leave them out. The permission needed to remove app
role assignments is `AppRoleAssignment.ReadWrite.All`, which would also let this connector
grant itself any application permission in the tenant. An off switch should not hold a
permission that can make it anything it likes.

What that leaves outside reach, and it is worth saying to a customer rather than letting
them find out: directory roles, group memberships, resource ownerships and Azure RBAC
role assignments are separate grants, and none of them is touched. Disabling the identity
stops it authenticating, which is what makes the grants moot, but the grants are still
there and a read of them will show them.

## Undoing it

Enabling the service principal and enabling the user account each undo their step. Neither
grants anything back: anything removed by some other means stays removed, and neither
creates a session.

Revoking sessions has nothing to undo. The user signs in again.

## Reading it back

| Step | What is read | What confirms it |
| --- | --- | --- |
| Disable the service principal | The service principal | `accountEnabled` reads false |
| Disable the user account | The user | `accountEnabled` reads false |
| Revoke the user's sessions | `signInSessionsValidFromDateTime` | It has moved to at or after the cutoff in the signed plan |

That last one deserves a note. The timestamp is compared against a cutoff carried in the
signed plan rather than against the runner's own clock, so that what the read proves is a
fact an auditor can check. A timestamp older than the cutoff means somebody revoked that
user's sessions before this plan ran, and the probe reports the access as still present
rather than counting an earlier revocation as this one's work.

What cannot be read back anywhere: a list of tokens that are still outstanding, whether a
particular token is still accepted, or anything about a session a downstream application
holds. Sign-in logs would show some of it and need Entra ID P1 or P2, which a free tenant
does not have, and service principal sign-ins are a beta endpoint.

## The least the runner needs

An app registration with an application permission, admin consent granted, and no
directory role.

`Application.ReadWrite.OwnedBy` is the least that works, and it only covers applications
the runner's own app registration owns. That is a real constraint and a good one: make the
runner an owner of the agent applications it is meant to be able to switch off, and it
cannot touch anything else. `Application.ReadWrite.All` covers everything in the tenant
and should only be used where ownership cannot be arranged.

Add `User.RevokeSessions.All` and `User.EnableDisableAccount.All` with `User.Read.All`
only if the user steps are used. Acting on an account that holds an administrative role
generally needs a high role of its own and should be expected to be refused.

## Rate limits

Graph answers 429 with `Retry-After` in seconds. Directory writes are limited to 3,000 per
150 seconds per application and tenant, with wider per-application and per-tenant caps
over five minutes. Reading `keyCredentials` has its own limit of 150 a minute.

The connector never waits and never retries. It reports the wait Graph asked for and the
executor decides.

## The test tenant

This is harder than Okta and worth knowing before anybody tries.

The Microsoft 365 Developer Program still exists but its sandbox is now limited to
eligible Visual Studio subscribers, ISV Success members, eligible AI Cloud Partner
Program companies and Premier or Unified Support customers, and it requires a billing
account to be linked. It is not open to the general public.

Microsoft's own documentation says only paid customers can create a new workforce tenant
and points everyone else at an Azure free account. That route works: sign up at Azure with
a Microsoft account that has no tenant yet, verify a phone number, and provide a credit or
debit card, which is required and may carry a temporary authorisation of about a dollar.
Nothing is charged unless the account is moved to pay as you go. The default directory
that comes with the account is a tenant with Entra ID Free.

Entra ID Free is enough for this connector. What it will not give is the sign-in log API,
which needs P1, and conditional access policies for service principals, which need Workload
Identities Premium. Neither is needed for the live test.

The live test needs a service principal in that tenant that exists for nothing else and
that the runner's app registration owns. It disables it, reads it back and enables it
again, and says in as many words if it leaves it disabled.
