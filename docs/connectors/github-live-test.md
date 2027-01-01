# Running the GitHub connector against a live account

The GitHub connector's declaration says `coming_soon`, and what changes that is one thing
and nothing less: a run against a live GitHub account, suspending and unsuspending a real
installation of a real app. Passing the shared test set does not change it, because the
shared test set proves our code and not GitHub's API.

These steps set that up from nothing. Follow them in order; nothing here needs anyone
else's help or anyone else's account.

## Before you start, three things to know

**The test suspends a real installation and then unsuspends it. Between those two steps
the app genuinely cannot act.** GitHub issues it no further installation access tokens,
and the app's own API calls and webhook deliveries for that account stop. That is the
whole point of the test, and it is why every object below must exist only for this test.

**A run that stops part way leaves the installation suspended.** Step 9 says how to lift
it by hand. If the suspend step passed and the unsuspend step did not, that is the state
you are in.

**Secrets are never pasted into a chat and never committed.** The private key stays as a
file on disk and the settings file stays out of git. Nothing in these steps asks you to
show either to anyone.

Two steps cannot be undone, and both are called out where they appear: generating a
private key (step 5, GitHub shows it once) and revoking an installation token (step 8,
optional, and the token is gone for good).

## 1. Make a throwaway private repository

In the `provaneo` organisation on github.com, create a private repository called
`switch-live-test` or similar. It needs no content. Never use a repository outside the
`provaneo` organisation, and never use a repository anything real depends on.

## 2. Create a test GitHub App

Go to the `provaneo` organisation, then Settings, then Developer settings, then GitHub
Apps, then New GitHub App.

- **Name**: something that reads as a test, such as `provaneo-switch-live-test`.
- **Homepage URL**: anything, such as `https://provaneo.com`. GitHub requires a value.
- **Webhook**: untick Active. The test needs no webhook, and an inactive webhook is one
  fewer thing to clean up.
- **Repository permissions**: set **Metadata** to **Read-only** and leave every other
  permission at No access. Metadata is mandatory on every app and is the least permission
  that makes the test meaningful: the installation then exists, can be suspended, and can
  read nothing of consequence while it does.
- **Account permissions** and **Organization permissions**: leave every one at No access.
- **Where can this app be installed**: Only on this account.

Create the app.

Nothing in this test needs the app to be able to write anything anywhere. If a permission
beyond Metadata looks necessary, the test is being asked to do more than it should.

## 3. Note the app id and the client id

You are now on the app's General page. Near the top, under About:

- **App ID** is the numeric one, for example `1234567`.
- **Client ID** is the one beginning `Iv1.` or `Iv23`, for example `Iv23liAbCdEfGhIjKlMn`.

Write both down. The client id is what GitHub recommends as the JWT issuer and is what the
client uses where you provide it; the numeric app id is the fallback, and an app created
before GitHub started showing client ids has only the number.

## 4. Install the app on the throwaway repository

On the same app's pages, go to Install App, install it on the `provaneo` organisation, and
choose **Only select repositories**, selecting only the repository from step 1.

## 5. Generate the private key and put it on disk

Back on the app's General page, scroll to Private keys and press **Generate a private
key**. Your browser downloads a `.pem` file.

**This cannot be undone and the key is shown once.** If you lose the file, generate
another and delete the old one from the same page; GitHub will not show you the first one
again.

Move it somewhere outside any git working tree and make it readable only by you:

```
mkdir -p ~/.provaneo
mv ~/Downloads/provaneo-switch-live-test.*.private-key.pem ~/.provaneo/github-app.pem
chmod 600 ~/.provaneo/github-app.pem
```

The file stays there. It is never pasted into a chat, never committed and never put in the
settings file.

Both PEM labels work. GitHub hands out `BEGIN RSA PRIVATE KEY`; if your key manager
round-trips the key and hands back `BEGIN PRIVATE KEY`, that is accepted too. A file that
is neither is reported as a configuration fault naming both labels, and the test stops
before it calls GitHub at all.

## 6. Find the installation id

Go to the organisation's Settings, then GitHub Apps, then Configure beside the test app.
The address bar now ends in the installation id:

```
https://github.com/organizations/provaneo/settings/installations/12345678
                                                                 ^^^^^^^^
```

That number is the installation id. It is not the app id and not the client id.

## 7. Fill in the settings file

```
cp crates/switch/switch-connectors.example.toml ~/.provaneo/switch-connectors.toml
chmod 600 ~/.provaneo/switch-connectors.toml
export PROVANEO_SWITCH_SETTINGS=~/.provaneo/switch-connectors.toml
```

Edit `~/.provaneo/switch-connectors.toml` and fill in the `[github]` section:

```toml
[github]
app_id = "1234567"
client_id = "Iv23liAbCdEfGhIjKlMn"
private_key_path = "/home/you/.provaneo/github-app.pem"
test_installation_id = "12345678"
```

Leave `api_base` commented out. Set it only for GitHub Enterprise Server, where it is
`https://HOST/api/v3` rather than a bare host, because Enterprise Server puts the API under
a path of its own.

That file now holds the path to a key and, if you fill in step 8, a token. It stays out of
git and out of every message. It is already outside the repository if you followed the
`cp` above.

## 8. Optional, and this one cannot be undone

`DELETE /installation/token` revokes the token it is authenticated with, because that
endpoint accepts nothing else. There is no call that puts a revoked token back: a new token
is a new token, minted by whatever brokers tokens for the agent.

Skip this unless you want that path exercised. If you do want it, mint an installation
access token for the test installation and put it in the settings file as
`installation_token`. Leave it out and the test reports that this part was not run.

## 9. Run the tests

With the feature on, by name, one at a time, reading the output:

```
cd crates/switch

# The one that makes the connector available. It suspends a real installation and
# unsuspends it, and between those two steps the app cannot act.
cargo test -p recorder-switch --features live -- --ignored --nocapture \
  github_suspends_and_unsuspends_a_real_installation

# A retry must read as a success twice, because a runner that retried would do this.
cargo test -p recorder-switch --features live -- --ignored --nocapture \
  github_suspending_twice_is_two_successes

# A 404 must read as a skip and never as a confirmation. Touches no installation of yours.
cargo test -p recorder-switch --features live -- --ignored --nocapture \
  github_reports_an_installation_it_cannot_see_as_absent_and_not_as_confirmed

# A credential the client does not hold must say so rather than read as an outage.
cargo test -p recorder-switch --features live -- --ignored --nocapture \
  github_names_a_credential_it_does_not_hold

# Only if you filled in step 8. This one cannot be undone.
cargo test -p recorder-switch --features live -- --ignored --nocapture \
  github_revokes_the_installation_token_this_runner_holds
```

Or all of them in one go:

```
cargo test -p recorder-switch --features live -- --ignored --nocapture
```

The live tests are `#[ignore]`, so an ordinary `cargo test` never touches your account.
With `PROVANEO_SWITCH_SETTINGS` unset they print that they were skipped rather than
failing, so the suite stays runnable for anyone without an account.

**If a run leaves the installation suspended.** The first test prints each step as it goes;
if `suspend` succeeded and `unsuspend` did not, lift it by hand on the organisation's
Settings, GitHub Apps page, where the installation will say it is suspended and offer to
unsuspend it. Running the first test again also lifts it, but only if the initial read
finds the installation live, so the manual lift is the reliable route.

## What the test leaves behind

After a clean run of the first four tests:

- The installation is live again, suspended and unsuspended once. GitHub's own audit log
  records both, and that record stays.
- The repository, the app and the installation all still exist.
- Nothing in the repository changed. The app only ever had Metadata read.
- No token was revoked unless you ran step 8's test, in which case that token is gone and
  cannot be put back.
- The key file and the settings file are where you put them, outside git.

To clear it all away afterwards: uninstall the app from the organisation, delete the app
from its own Advanced settings page, delete the repository, and delete
`~/.provaneo/github-app.pem`. Deleting the app and deleting the repository cannot be
undone. The audit-log entries for the suspension remain either way.

## After a green run

A green run of `github_suspends_and_unsuspends_a_real_installation` is what the
declaration's `status` is waiting on. Changing it from `coming_soon` to `available` is a
separate, deliberate edit to `src/connectors/github.rs`, made by whoever owns that file,
and `tests/github.rs` has a test that fails if the status moves without one.
