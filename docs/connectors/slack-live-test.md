# Live test: the Slack connector against a new free workspace

What this proves: that the connector revokes a real bot token on a real workspace, that the
read-back sees the token as dead, and that a second run reports the same workspace as
`target_absent` rather than as a second revocation.

This run is also what flips the connector from `coming_soon` to `available`. Passing the recorded
test set does not and is not meant to: it proves our code and not Slack's API. Until the steps
below have been done against a live workspace, the compiler puts Slack in no plan, dry run
included, and step 18 is the last thing on this page for that reason.

Use a brand new free Slack workspace created for this and nothing else. Do not run this against a
workspace anyone works in.

## Before you start

The free plan covers steps 1 to 14. The admin actions, `restrict_app_install`,
`clear_app_resolution`, `admin_uninstall_app` and `reset_user_sessions`, need an Enterprise Grid
org and are covered separately in step 16. Skipping them is a normal outcome of this test, not a
failure.

Allow about 25 minutes. Steps 9 and 11 cannot be undone. Step 15 says what you will be putting
back by hand.

## Steps

1. Create a new free Slack workspace at https://slack.com/get-started. Name it something that
   makes it obvious it is disposable, for example `provaneo-switch-test`. You will be its owner.

2. In that workspace, create two channels, `#switch-test-one` and `#switch-test-two`. Write down
   both names. You will need them in step 15 if you want the bot back.

3. Go to https://api.slack.com/apps and choose Create New App, then From scratch. Name it
   `switch-live-test` and pick the workspace from step 1.

4. Open OAuth & Permissions. Under Scopes > Bot Token Scopes add `chat:write`. That is the only
   scope the test needs: it lets the bot post, so you can see for yourself that it could act
   before and cannot act after.

5. At the top of the same page choose Install to Workspace and approve. Copy the Bot User OAuth
   Token, which starts `xoxb-`.

6. Open Basic Information > App Credentials. Copy the App ID, the Client ID and the Client
   Secret. Keep all four values from steps 5 and 6 somewhere you will delete afterwards.

7. In Slack, invite the bot to both channels: in each channel type
   `/invite @switch-live-test` and send it.

8. Put the settings where the tests read them, OUTSIDE this repository:

   ```
   cp examples/switch-connectors.example.toml ~/.provaneo/switch-connectors.toml
   chmod 600 ~/.provaneo/switch-connectors.toml
   export PROVANEO_SWITCH_SETTINGS=~/.provaneo/switch-connectors.toml
   ```

   `PROVANEO_SWITCH_SETTINGS` is the only way in: with it unset, every step below prints that
   it was skipped rather than failing, so a missing export reads as a test that did not run.

   Edit `~/.provaneo/switch-connectors.toml` and fill in the `[slack]` section:

   ```toml
   [slack]
   bot_token = "xoxb-..."
   test_team_id = "T0123ABCDE"
   ```

   Leave `api_base` commented out; it overrides the host and nothing else. Leave `admin_token`
   commented out unless you are doing step 16. If you also want to exercise step 11a, fill in
   `client_id` and `client_secret` from the app's Basic Information page as well. Keep the file
   outside the tree so that git cannot stage it: it holds a live bot token and a client secret.

   The connector reads none of this. The Slack `EstateClient` does, and it is the only half that
   ever holds a token. If a call fails with `not_authed` or `invalid_auth`, the credential name
   in the recorded call tells you which key in this file to look at.

9. Run the read-back for `revoke_bot_token` first, before withdrawing anything. This is stage 5
   and it calls `auth.test` with the `bot` credential. Expect a probe state of `still_present`,
   and the observed block to hold the workspace id and the bot id. A `still_present` here is the
   correct answer and is what makes step 12 mean something: you have shown the read-back can tell
   the two states apart. If this reports `confirmed_absent`, stop. Something is wrong with the
   configuration, not with the workspace.

10. Post a message as the bot into `#switch-test-one`, by any means you like, so that there is
    something in the channel that the agent said. Leave it there.

11. Run `revoke_bot_token`. Expect the step to succeed with `detail.code` of `ok`.
    **This cannot be undone.** The token is dead, the bot user is deactivated, and it is no
    longer a member of either channel.

    11a. Optional, and only if you filled in `client_id` and `client_secret` in step 8. Create a
    second app by repeating steps 3 to 7, and run `uninstall_app` against that one instead of
    revoking its token. Expect success. If it fails with `bad_client_secret`, the client did not
    send the client id and the client secret: that method needs all three values together and the
    connector sends no body at all, so this failure is the client's and not the connector's.

12. Run the read-back for `revoke_bot_token` again. Expect the probe state to be
    `confirmed_absent` and the observed block to say the token was rejected. This is the
    assertion the whole test exists for.

13. Look at `#switch-test-one`. The message from step 10 is still there, unchanged, and the bot
    is no longer in the member list. That is the gap `SLACK-REACH.md` describes, seen directly:
    access is gone and what was said is not.

14. Run `revoke_bot_token` a second time, unchanged. Expect the step to be reported as **skipped**
    with reason `target_absent`, not as succeeded. **This is the step that lets the test be
    run twice without harm.** A second run finds nothing left to withdraw and says so. If a
    second run reports succeeded, that is a defect and the test has failed.

    Everything from step 1 to here can now be re-run end to end by repeating steps 3 to 8 with a
    fresh app in the same workspace. You do not need a new workspace.

15. What you will have to redo by hand, if you want the bot working again:

    - Reinstall the app: open the app at https://api.slack.com/apps, go to OAuth & Permissions and
      choose Install to Workspace again. This issues a new token. The old one stays dead for ever.
    - Re-add the bot to `#switch-test-one` and `#switch-test-two` with `/invite`, one channel at a
      time. Slack does not restore the memberships and keeps no list of what they were. This is
      why step 2 asks you to write the channel names down.
    - Update `bot_token` in `~/.provaneo/switch-connectors.toml` with the new one.

    Nothing here is automatic and nothing in this product can do it for you. If that is a surprise,
    read `SLACK-REACH.md` again before you put this in front of a customer.

16. Enterprise Grid only, and only on an org you are allowed to change. Skip this entirely on a
    free workspace.

    a. As an Org Owner, create an app, add the user token scopes `admin.apps:write`,
       `admin.apps:read`, `admin.users:write` and `admin.users:read`, and install it **to the org**,
       not to a single workspace. Copy the User OAuth Token, which starts `xoxp-`, into
       `admin_token` in the `[slack]` section.
    b. Run `restrict_app_install` against the test app's App ID and the test workspace id. Expect
       success.
    c. Run the read-back for `restrict_app_install`, which pages `admin.apps.restricted.list`.
       Expect `confirmed_absent`, which here means the app is barred from being installed.
    d. Run `clear_app_resolution` with the same identifiers. Expect success. **This is the only
       step in this document that undoes a previous one.** It calls
       `admin.apps.clearResolution` and not `admin.apps.approve`: clearing the resolution leaves
       the org's own install policy to decide, where approving would grant the app a standing it
       may never have had.
    e. Run the read-back again. Expect `still_present`, meaning the app may be installed once
       more. Note what has not happened: the app's earlier approval, if it had one by name, has
       not come back. An admin approves it by name again.
    f. Do not run `admin_uninstall_app` or `reset_user_sessions` against a real org as part of a
       test. Neither can be undone, and `reset_user_sessions` signs a real person out of Slack on
       every device they own. Exercise both against a throwaway workspace inside the org, with an
       account created for the purpose, or leave them to the recorded cases.

17. Clean up. Delete the app at Basic Information > Delete App, and delete the workspace at
    Settings & administration > Workspace settings > Delete workspace. Delete the token, client id
    and client secret you saved in step 6, and delete `~/.provaneo/switch-connectors.toml`.

18. If and only if steps 9, 11, 12, 13 and 14 all came out as described, change `status` in
    `crates/switch/src/connectors/slack.rs` from `Status::ComingSoon` to `Status::Available` and
    record in the commit message which workspace this was run against and on what date. Nothing
    else flips that field. If step 16 was skipped, say so in the same message: the admin actions
    are then still only proved against recorded cases, which is worth a reader knowing.

## What a pass looks like

Step 9 `still_present`, step 11 succeeded, step 12 `confirmed_absent`, step 13 the message still
in the channel, step 14 skipped with `target_absent`. Any other combination is a finding, and the
most important one to catch is step 14 reporting success: that would mean the connector claims a
withdrawal when there was nothing there to withdraw.
