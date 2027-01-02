# What the Slack connector reaches, and what it does not

For the person who has to sign off on this. Plain words, no hedging. Where this connector cannot
do something, it says so here rather than leaving you to find out during an incident.

## Before anything else: this connector is coming soon

Slack's capability document declares `status: coming_soon`. Every recorded case passes and the
error mapping is tested on its own, and neither of those flips it. `available` requires a run
against a live Slack workspace, following `SLACK-LIVE-TEST.md` from step 1 to step 14: a real
token revoked, the read-back seeing it dead, and a second run reporting that there was nothing
left to withdraw. Until that run has happened, the plan compiler puts Slack in no plan, dry run
included, and names it under `excluded` with the reason `connector_coming_soon`. Showing it as a
step in a dry run would teach an operator to expect it in a real one.

## The short version

Slack is the estate where taking access away and undoing harm are furthest apart. This connector
takes access away. Almost nothing it does can be put back by any Slack API, and nothing it does
reaches what the agent already said or what anyone already copied out.

## What it does reach

**The agent's token.** `revoke_bot_token` kills the one token the runner holds. The agent stops
being able to call Slack. Slack also deactivates the bot user and drops it out of every channel
it was a member of.

**The whole installation.** `uninstall_app` removes the app from the workspace and kills every
token issued for that installation, not only the one the runner holds. This is the stronger of
the two, and it is the one to use when you do not know how many tokens exist.

**The installation, from the admin side.** On an Enterprise Grid plan, `admin_uninstall_app`
removes the app from named workspaces, or from the whole org, using an org admin's token. It
does not need the app's own token, so it still works when the agent's credentials have been
lost or when the app was installed by someone who has left.

**Installing it again.** On Enterprise Grid, `restrict_app_install` bars the app from being
installed on a workspace or across the org. This is the one action in this connector that can be
undone: `clear_app_resolution` lifts the restriction. Because it is the only reversible step, it
is declared at stage 1, `freeze_issuance`, and runs before anything is taken away. Slack's own
reference is explicit that restricting an app prevents future installation and leaves the
existing installation untouched, which is what stage 1 means. Stopping a reinstall is worth
something only if it happens before someone reinstalls, so putting it last would waste it.

The undo is `admin.apps.clearResolution` and not `admin.apps.approve`. The difference matters
and is easy to get wrong. Approving an app grants it a standing it may never have had, which
would leave the org in a state nobody asked for. Clearing the resolution removes the decision
this connector made and leaves the org's own install policy to decide, which is the only honest
reading of "put it back".

**A member account's sign-ins.** When the agent signs in as a person rather than as an app,
`reset_user_sessions` signs that account out of Slack on every device. This is the only action
here that reaches a token-free route into the workspace, which is why it is included. It applies
to member accounts only.

**A read-back, three of them.** Stage 5 reads the estate back, and which read it makes depends on
what was withdrawn. After a token revocation or either uninstall it is `read_token`, which asks
Slack whether the token still works. After a restriction or a cleared resolution it is
`read_app_restriction`, which pages the org's restricted-apps list. After a session reset it is
`read_user_sessions`. All three are declared, and all three are named by the actions they answer
for.

`read_token` reports the access as gone only when Slack says the token is invalid, revoked,
inactive or expired. Any other unhappy answer, including a permission error, is recorded as
"could not read", which never counts as confirmation.

## What it does not reach

**Messages, files and reactions the agent already sent.** Revoking the token retracts none of
them. Everything the agent posted stays exactly where it is, readable by everyone who could read
it before, and this connector has no action that removes any of it. If a message has to go, a
person deletes it or your compliance export tooling does, and that is a separate piece of work
with its own record.

**Anything a third party already took out of Slack.** A webhook, an export, another app that was
listening, an integration that mirrored a channel elsewhere, a person who copied a message into a
ticket. Once content has left Slack it is outside this connector entirely, and no Slack API
reaches it.

**Direct messages, channel history and search.** Nothing here deletes or hides content.

**Other workspaces in an org.** `uninstall_app` is scoped to the installation the runner's token
belongs to. Reaching more than that needs the admin token and `admin_uninstall_app` with the
workspaces named, or the org id.

**A bot user's sessions.** Slack refuses a session reset on a bot user outright. For an agent
that is an app, the token is the whole of its access and `revoke_bot_token` is the action that
matters. The session read-back answers `not_supported` for a bot identity, which is what the
receipt carries rather than a gap.

**Anything at all, on a plan below Enterprise Grid, beyond the token and the installation.**
Restricting, admin uninstalling and session resetting are Enterprise Grid features. On any other
plan Slack answers `feature_not_enabled`, the step is reported as not permitted, and nothing is
changed. We do not pretend otherwise and we do not retry.

## There is no way back

Four of the six actions here declare no compensating action, which in this system means exactly
what it says: Slack offers no API that puts the access back, so none is claimed. The executor
records `not_declared` for them, and a plan that ran one of them stays `partial`.

| Action | Compensation | What a person has to do instead |
| --- | --- | --- |
| `restrict_app_install` | `clear_app_resolution` | Nothing. This one has an undo. |
| `clear_app_resolution` | `restrict_app_install` | Nothing. The pair works both ways. |
| `revoke_bot_token` | none | Reinstall the app through OAuth in the workspace, then add the bot back to every channel it was in, by hand, one at a time. |
| `uninstall_app` | none | Reinstall the app through OAuth. Every token the old installation issued stays dead. |
| `admin_uninstall_app` | none | Reinstall on each workspace separately. Slack's reference states plainly that this cannot be undone. |
| `reset_user_sessions` | none | The person signs in again themselves. Nobody can sign them in. |

Two of those deserve spelling out.

Revoking a bot token deactivates the bot user, and deactivating the bot user removes its channel
memberships. Slack keeps no list you can replay. Whoever put that bot in forty channels puts it
back in forty channels, and if nobody wrote down which forty, that information is gone.

Lifting a restriction returns the app to whatever your org's normal install policy is. It does
not restore an explicit approval the app held before it was restricted. If the app had been
approved by name, an admin approves it by name again.

Because these steps cannot be undone, the plan compiler refuses to put them in a plan until the
tenant has accepted that in writing. That is not a formality and it is not a gap we intend to
close later. It is the accurate description of what Slack offers, and the acceptance exists so
that the person who presses the button has already read this page.

## Which credential each action uses

This connector holds no credential at all. It names the one each call needs, and the half of the
system that holds credentials supplies it. The names matter to whoever fills in the `[slack]`
section of the settings file, `examples/switch-connectors.example.toml`, and they are the reason
this connector does not ask for an org administrator's token in order to revoke a bot token.

| Credential | Used by | What it is |
| --- | --- | --- |
| `bot` (`bot_token`) | `revoke_bot_token`, and the `read_token` read-back | The agent app's own bot token. No scope is needed on it for either call. |
| `admin` (`admin_token`) | `restrict_app_install`, `clear_app_resolution`, `admin_uninstall_app`, `reset_user_sessions`, and the restriction and session read-backs | An Enterprise Grid org administrator's user token. Leave it out on any other plan. |
| `app_client` (`client_id`, `client_secret`) | `uninstall_app` | The app's client identity: Slack requires the token, the client id and the client secret together for this one method. |

Anyone who wants only the token revocation and its read-back fills in `bot_token` and nothing else.

## What a result here means

A step reported as succeeded means Slack said it applied the change. It does not mean the agent
can no longer affect anything, and nothing in this system will tell you that it does.

A step reported as skipped with `target_absent` means there was nothing left to withdraw: the
token was already dead, or the app was already gone. Nothing was withdrawn, so it is not counted
as a revocation.

`revoke_bot_token` has one answer worth knowing about. Slack can reply `ok` with `revoked` set
to false, which means the call was accepted and the token was not withdrawn. The step is reported
as failed. Treating that reply as a success would be the single most misleading thing this
connector could do, so it does not.

Only the read-back says anything about the state of the world, and only one of its four answers
is a confirmation. "Could not read" is not a quiet yes.
