# What the GitHub connector reaches, and what it does not

Connector `github/1`, estate `github`, stage 4 of the revocation plan. Status `coming_soon`.

This page is for somebody deciding whether to rely on this, so it is written the way the
answer actually is rather than the way it would sell best. If a sentence here is weaker than
you expected, that is the sentence doing its job.

## Why the status says coming soon

Every endpoint below has been exercised against recorded exchanges and nothing else. The
connector passes the shared test set, and the shared test set proves our code rather than
GitHub's API. What flips the status to `available` is one thing and nothing less: a run
against a live GitHub account, suspending and unsuspending a real installation of a real app.
Until then the compiler puts this connector in no plan, dry run included, so nobody can read a
step and believe an estate was reached that was never built against a live account.

## The one thing it does

An agent that acts on GitHub does it through a GitHub App installation. It holds an
installation access token, that token lasts one hour, and something mints it a new one when
it runs out. The lever that matters is therefore the installation, not any single token.

This connector suspends the installation. After that:

- GitHub issues no further installation access tokens for that installation.
- The app's own API calls and webhook deliveries for that account stop.
- The suspension is visible on the installation as a `suspended_at` timestamp, which is the
  only thing this connector will accept as confirmation that the suspension took.

It also puts the suspension back, with `unsuspend_installation`, which is both the
compensating action if something later in the plan fails and the restore path if you decide
the agent should work again.

## The hour you should plan for

GitHub does not document what happens to an installation access token that was already issued
when the installation is suspended. Not in either direction. We have not found a statement
that such a token stops being accepted, and we have not found a statement that it keeps
working.

So we do not claim either, and neither does any result this connector produces.

Plan for the worse reading: a token that was already in the agent's hands may keep working
until it expires, which is within the hour from when it was minted. If you need the shorter
answer than that, the question to ask is not of this connector but of your own token broker,
and the next section is about that.

## Revoking tokens, and why that action is narrower than it sounds

GitHub's endpoint for revoking an installation access token revokes the token the caller is
authenticating with. Its own documented description says so: it revokes "the installation
token you're using to authenticate as an installation and access this endpoint."

That means it reaches a token the runner holds. It does not reach a token the agent holds.
There is no endpoint that lets one party revoke another party's installation token by naming
it or by naming the installation, so nothing this connector could do would reach a token
somebody else is holding.

Because of that, `revoke_installation_tokens` is planned only where the runner is the token
broker for the agent, meaning the agent asks the runner for a token rather than minting one
itself. Where that is the arrangement, the action revokes the tokens the runner minted and
still holds. Where it is not, the runner holds no such token, and the step must not report a
revocation that reached nothing.

Which of those is the case is now a decision made outside the connector. The connector names
the credential each call needs, and the client holds the credentials and the settings; see
the last section.

GitHub also has an endpoint that revokes a list of credentials, which accepts classic and
fine-grained personal access tokens, OAuth app tokens, user-to-server tokens and refresh
tokens. It does not accept installation access tokens. This connector does not use it. The
reason is further down.

## What it does not reach at all

- **A personal access token** belonging to the person or service account behind the agent,
  classic or fine-grained. A different credential on a different principal.
- **An SSH key or a deploy key**, which authenticate to git and not to the app.
- **An OAuth app authorisation**, which is a separate grant with a separate revocation.
- **A different installation of the same app**, on another organisation or another account.
  Each installation is suspended on its own.
- **Anything in another GitHub organisation**, or a personal account, that the app is not
  installed on.
- **A copy of anything already taken out of GitHub.** A repository cloned to a laptop, a
  secret read into a log, a build artefact pushed somewhere else. Withdrawing access stops
  the next read; it has no effect at all on what was read before.
- **A result cached by a third party.** If the agent's work went through a cache, a proxy,
  a search index or another service that kept the answer, suspending the installation does
  nothing to that copy. It is outside the estate and outside anything this connector can see
  or act on.
- **A running process** that is mid-request. The request it is making now was authorised
  before the suspension.

## What the read-back actually tells you

Stage 5 reads the installation and reports:

- `confirmed_absent` only when GitHub returns a non-null `suspended_at` on it. That is the
  estate itself saying the installation is suspended.
- `still_present` when `suspended_at` is null. The installation is still issuing tokens.
- `unavailable` when the read could not be made, including when GitHub answers that it has no
  such installation, because that answer cannot be told apart from the app having lost sight
  of the installation. `unavailable` never counts as confirmation of anything.

A `confirmed_absent` on this estate means the installation is suspended. It does not mean
every token derived from it has stopped being accepted, for the reason in the hour section
above.

A 404 therefore means two different things in this connector, on purpose. On a suspend it is
`skipped` with `target_absent`: there was nothing to suspend, so nothing was. On a read it is
`unavailable`: the read did not happen, and no confirmation may be built on it.

## Why there is no personal access token action here

It would need the token itself. GitHub's revoke-a-list-of-credentials endpoint takes the
credential string, not an identifier for it, and the contract for a plan forbids a credential
in a step's parameters. A plan is inert data by design: the worst a stolen plan does is name
an agent somebody wanted switched off.

Working around that would mean the runner holding a store of the agent's personal access
tokens so it could look one up. That makes the runner a credential store for long-lived
credentials it never minted, which is a larger thing to defend than the one thing it is for.

On top of that, the endpoint answers 202, meaning accepted rather than applied, offers no
read-back and offers nothing that puts a revoked token back. A step built on it could
honestly report only that a request was accepted, and this plan does not record an effect
that was not observed.

If a personal access token is in scope for an incident, revoke it where it lives, on the
person's own settings page, and record that as its own act. We would rather say that than
offer a step that looks like it covers it.

## The reasons, as this estate produces them

Every status goes through the executor's own `classify`, so a 429 means the same thing on
this estate as on the other five. One case is decided here first, and only one.

| What GitHub did | What the step says |
| --- | --- |
| 204 or 200 | succeeded |
| 404 on a suspend, an unsuspend or a token revoke | skipped, target_absent. There was nothing there, so nothing was withdrawn. |
| 404 on a read-back | the read did not happen: the probe is unavailable, never a confirmation |
| 429 | failed, rate_limited, with how long to wait |
| 403 whose answer names a rate limit, or that carries a wait | failed, rate_limited, with how long to wait |
| 403 otherwise | failed, not_permitted |
| 401 | failed, not_permitted. Read the client's own logs: the app's key or its issuer is the usual cause. |
| 422 or 400 | failed, invalid_request |
| 409 | failed, conflict |
| 500 to 599, or no answer at all | failed, estate_unreachable |
| An installation id that is not a decimal number | failed, invalid_request, and no request is made |

Two of those rows are worth a sentence each.

**The 403 that is really a rate limit.** GitHub answers a primary or secondary rate limit with
either 403 or 429. `classify` is deliberately blunt and reads any 403 as a permission fault,
so this connector tests for a rate limit before it asks `classify` and falls through for
everything else. A rate limit reported as a permission fault would send an operator to look at
app permissions that are not wrong, which is an operational lie whatever the code says.

**The 401 that is really a configuration gap.** An earlier draft of this connector read a 401
as `no_credential`, because on this estate a JWT GitHub will not accept is almost always the
runner's own key or issuer. `classify` reads it as `not_permitted`, and the connector routes
through `classify` as the contract requires. The distinction has not been lost, it has moved:
the client is the half that mints the credential, so the client is the half that can say which
of the two it was.

## Where the credential went

A connector in this repository holds no credential, no host and no HTTP. It emits a method, a
path and the name of the credential the call needs, and the client that whoever runs the
executor supplies adds the host and the credential. This estate needs two, and they are not
interchangeable:

- `app`, for `PUT` and `DELETE /app/installations/{id}/suspended` and for
  `GET /app/installations/{id}`. A JWT signed with the app's own RSA private key.
- `installation_token`, for `DELETE /installation/token`, which is authenticated with the very
  token it revokes.

The name travels in the recorded request, so the test set proves which credential each call
asked for. A connector that reached for the app's key where the installation token belongs
would fail its own cases rather than quietly ask a customer for more than the act needs.
