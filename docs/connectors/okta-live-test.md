# Running the Okta connector against a live org

This test has been run and passed, on 27 December 2026, and the declaration now says
`available`. What follows is the procedure, kept so it can be run again, and the record of
what went wrong the first four times, because every one of those was the setup and not the
connector.

The rule it satisfied: a connector says `available` only after a run against a real account
of that kind. `tests/conformance.rs` fails if a declaration says `available` without joining
the live-tested list, and the AWS connector stays `coming_soon` under the same rule despite
a far larger recorded test set.

## What the passing run did

Against a free Integrator org, in one run, with everything put back:

- deactivated the test application, read it back as `INACTIVE`, activated it again
- read the test person and printed who it was about to act on
- suspended that person, read them back as `SUSPENDED`, unsuspended them
- cleared that person's sessions, which Okta answers `204` and publishes no read-back for

The output is in `proof/okta-live-run-2026-12-27.txt`.

## The account it needs

A free Integrator org from developer.okta.com. No card. The full click-by-click setup is in
`/mnt/project-files/switch/accounts/okta-test-account-steps.md` and is not repeated here.

The token must belong to a **second admin**, not to a super admin. A token carries the
privileges of whoever created it, super admin cannot be removed from the only super admin,
and a least-privilege run is the point: it proves the narrow permission set the reach guide
asks a customer for actually suffices.

That second admin needs a custom role holding these and nothing else:

| Permission | Why |
| --- | --- |
| `okta.apps.manage` | Deactivate and reactivate the application |
| `okta.apps.read` | Read the application back |
| `okta.users.read` | Read the person back |
| `okta.users.lifecycle.suspend` | Suspend the person |
| `okta.users.lifecycle.unsuspend` | Put them back |
| `okta.users.lifecycle.clearSessions` | Clear their sessions |

and a resource set holding **two** entries: users constrained to all users, and applications
constrained to all applications.

## Four things that went wrong, and what each one taught

These are kept because each was a real cost in somebody's attention, and three of them are
traps the written steps now close.

**1. Applications were not in the resource set.** An Okta resource set holds each kind of
thing separately, so adding users does not cover applications. Every application call came
back `403 E0000006` while user calls were fine. The written steps now say to make two
separate additions.

**2. `okta.users.manage` does not carry user lifecycle.** Okta's own reference says it
"allows the admin to create and manage users and read all profile and credential
information", and it lists only `okta.users.create` and `okta.users.read` as included.
Suspending needs `okta.users.lifecycle.suspend` in its own right. The steps had claimed four
permissions were enough; they now list the real set, and say not to take a blanket
"manage user lifecycle" because it also grants deactivate and delete, the two Okta levers
this product deliberately never uses.

**3. The person id was the operator's own super admin account.** Read from the wrong page in
the admin console, where one profile URL looks like another. Okta refuses to let a custom
admin suspend a super admin, so it answered `403 E0000006`, which reads exactly like a
missing permission and sent three rounds of console edits chasing a permission that was
already correct. The test now reads the target first and prints
`about to suspend <login> status <status>` before touching anyone, and refuses outright if
the target is the account the token belongs to.

**4. A probe script that could not report.** The first diagnostic used `Write-Output` inside
a PowerShell function, so the status lines became part of the return value and the whole run
died parsing the word `who`. Diagnostics get the same care as the thing they diagnose.

## What `403 E0000006` actually means here

It means one of three different things and the message does not distinguish them: the
permission is missing, the target is outside the resource set, or the target is an identity
this admin may not touch at any permission level. Separating the first two takes a handful
of read-only calls with the same token: reading the application and the person, and listing
the resource set. Which of those come back `403` tells you which it is. The third is why the
test now prints the login before it touches anybody.

## The limit of the guard

The test refuses to act on the account its own token belongs to. It does **not** detect that
a target is some other super admin, because reading who holds which role needs a permission
this token does not have and should not be given. The protection there is that the login is
printed before anything happens. For a customer this is the plan compiler's job, not the
connector's: protected identities are held per estate in tenant settings, and a connector
deliberately does not know what the runner authenticates as.

## After a green run

Two edits, both deliberate and both separate from the run: `status` in
`src/connectors/okta.rs`, and the connector's name added to `LIVE_TESTED` in
`tests/conformance.rs`. Changing one without the other fails the suite, which was checked by
doing it.
