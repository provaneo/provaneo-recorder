//! The live tests. One per estate, each ignored by default.
//!
//! These are the tests that decide whether a connector is still `coming_soon`. Running
//! them needs a real account, which is why they are ignored and why they read their
//! settings from a file outside the repository:
//!
//! ```text
//! export PROVANEO_SWITCH_SETTINGS=~/.provaneo/switch-connectors.toml
//! cargo test -p recorder-switch --features live -- --ignored --nocapture
//! ```
//!
//! Each one switches a test object off, reads it back, and puts it back as it was, in
//! that order, and says what it did at every step so that a person watching can see the
//! estate agree. A test that fails half way leaves the object switched off, which it
//! prints in as many words.
//!
//! Passing one of these does not change a connector's status on its own. Somebody reads
//! the output and then edits the declaration, because "we ran it and it worked" is a
//! judgement and not a build artefact.

#![cfg(feature = "live")]

use recorder_switch::connector::{Connector, EstateClient};
use recorder_switch::connectors::{aws::AwsIam, entra::Entra, okta::Okta};
use recorder_switch::estates::{AwsClient, EntraClient, OktaClient, Settings};
use recorder_switch::step::{ProbeState, StepRequest, StepState};
use serde_json::{json, Map, Value};

fn settings() -> Option<Settings> {
    match Settings::from_environment() {
        None => {
            println!(
                "skipped: no settings file. Point PROVANEO_SWITCH_SETTINGS at a filled-in \
                 copy of switch-connectors.example.toml to run this."
            );
            None
        }
        Some(Err(problem)) => panic!("the settings file could not be read: {problem}"),
        Some(Ok(settings)) => Some(settings),
    }
}

fn step(action: &str, stage: u8, estate: &str, connector: &str, params: Value) -> StepRequest {
    let params: Map<String, Value> = params.as_object().cloned().unwrap_or_default();
    StepRequest {
        plan_id: "rvp_live_test".into(),
        step_id: format!("rvs_live_{action}"),
        stage,
        estate: estate.into(),
        estate_instance: None,
        connector: connector.into(),
        action: action.into(),
        params,
        idempotency_key: format!("sha256:{}", "0".repeat(64)),
    }
}

/// Switch off, read back, put back. Prints each answer, and says plainly when it leaves
/// the object switched off.
fn off_then_on(
    connector: &dyn Connector,
    client: &dyn EstateClient,
    request: &StepRequest,
    expected_probe: ProbeState,
) {
    let outcome = connector.execute(client, request);
    println!("  execute  {:?} {:?}", outcome.state, outcome.detail);
    assert_eq!(
        outcome.state,
        StepState::Succeeded,
        "the estate did not accept the step, so nothing was changed: {:?}",
        outcome.detail
    );

    let probe = connector.probe(client, request);
    // Both halves, always. `observed` is empty whenever a probe could not read the estate,
    // and the reason it could not is in `detail`, so printing only the first hides exactly
    // the line somebody needs when a read-back comes back Unavailable.
    println!(
        "  probe    {:?} observed {:?} detail {:?}",
        probe.state, probe.observed, probe.detail
    );

    let restored = connector
        .compensate(client, request)
        .expect("this action declares a compensation");
    println!("  restore  {:?} {:?}", restored.state, restored.detail);
    assert_eq!(
        restored.state,
        StepState::Succeeded,
        "THE TEST OBJECT IS STILL SWITCHED OFF. Putting it back failed: {:?}",
        restored.detail
    );

    assert_eq!(
        probe.state, expected_probe,
        "the read-back said {:?} and the test expected {:?}. The object has been put back.",
        probe.state, expected_probe
    );
}

#[test]
#[ignore = "needs a real Okta org"]
fn okta_against_a_real_org() {
    let Some(settings) = settings() else { return };
    let okta = settings
        .okta
        .expect("the settings file has no [okta] section");
    let client = OktaClient::new(&okta);

    println!("okta: deactivate and activate the test application");
    off_then_on(
        &Okta,
        &client,
        &step(
            "deactivate_app",
            1,
            "okta",
            "okta/1",
            json!({ "app_id": okta.test_app_id }),
        ),
        ProbeState::ConfirmedAbsent,
    );

    // Read the person before touching them, and say who they are. A test that suspends
    // somebody prints whose account it is about to switch off, because an id pasted from
    // the wrong page in the admin console looks exactly like the right one. This is also
    // the smallest honest version of what the plan compiler does for a customer, which is
    // to refuse a plan whose target is an identity the switch itself runs as.
    println!("okta: read the test user before touching them");
    let me = client
        .call(&recorder_switch::connector::EstateRequest::new(
            "GET",
            "/api/v1/users/me",
        ))
        .expect("reading the account the token belongs to");
    let target = client
        .call(&recorder_switch::connector::EstateRequest::new(
            "GET",
            format!("/api/v1/users/{}", okta.test_user_id),
        ))
        .expect("reading the test user");
    let login = target
        .body
        .get("profile")
        .and_then(|p| p.get("login"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let status = target
        .body
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    println!("  about to suspend  {login}  status {status}");
    let my_id = me.body.get("id").and_then(Value::as_str).unwrap_or("");
    assert_ne!(
        my_id, okta.test_user_id,
        "test_user_id is the account this token belongs to. Suspending it would lock the \
         switch out of the org, so nothing was done. Point test_user_id at the throwaway \
         test person instead."
    );

    println!("okta: suspend and unsuspend the test user");
    off_then_on(
        &Okta,
        &client,
        &step(
            "suspend_user",
            1,
            "okta",
            "okta/1",
            json!({ "user_id": okta.test_user_id }),
        ),
        ProbeState::ConfirmedAbsent,
    );

    println!("okta: clear the test user's sessions, which cannot be read back");
    let request = step(
        "clear_user_sessions",
        2,
        "okta",
        "okta/1",
        json!({ "user_id": okta.test_user_id }),
    );
    let outcome = Okta.execute(&client, &request);
    println!("  execute  {:?} {:?}", outcome.state, outcome.detail);
    assert_eq!(outcome.state, StepState::Succeeded, "{:?}", outcome.detail);
    assert_eq!(
        Okta.probe(&client, &request).state,
        ProbeState::NotSupported
    );
    assert!(
        Okta.compensate(&client, &request).is_none(),
        "clearing a session destroys nothing, so it declares no compensation"
    );
}

#[test]
#[ignore = "needs a real Entra tenant"]
fn entra_against_a_real_tenant() {
    let Some(settings) = settings() else { return };
    let entra = settings
        .entra
        .expect("the settings file has no [entra] section");
    let client = EntraClient::new(&entra).expect("signing in to Entra");

    println!("entra: disable and enable the test service principal");
    off_then_on(
        &Entra,
        &client,
        &step(
            "disable_service_principal",
            1,
            "entra",
            "entra/1",
            json!({ "service_principal_id": entra.test_service_principal_id }),
        ),
        ProbeState::ConfirmedAbsent,
    );
}

/// AWS, against the real thing or against a local mock, depending on `endpoint_url`.
///
/// A mock run proves that the connector builds the call AWS documents, that the signature
/// is accepted, that the answer is read and that the deny can be removed again. It cannot
/// prove that the deny denies: no mock in reach evaluates an AWS condition key, and moto
/// in particular applies a date condition whose cutoff is in the year 2000, so a test
/// that asked "is the agent now refused" would pass for the wrong reason. That is why the
/// connector stays `coming_soon` after a mock run.
#[test]
#[ignore = "needs an AWS account or a local mock"]
fn aws_against_a_real_account_or_a_mock() {
    let Some(settings) = settings() else { return };
    let aws = settings
        .aws
        .expect("the settings file has no [aws] section");
    let against_a_mock = aws.endpoint_url.is_some();
    if against_a_mock {
        println!("aws: running against a local mock, which proves our calls and not AWS");
    }

    // Say what is about to be touched before touching it. IAM answers `AccessDenied`
    // whether the permission is missing, the resource name is wrong or the policy was
    // pasted with its placeholder still in it, and it never says which. Okta cost three
    // rounds to exactly that ambiguity, and the fix there was the same as here: print the
    // target, so a person watching can see a wrong value rather than infer it from a
    // refusal.
    println!(
        "aws: about to deny role {} and deactivate key {} of user {}, in account {} region {}",
        aws.test_role_name,
        aws.test_access_key_id.as_deref().unwrap_or("none named"),
        aws.test_user_name.as_deref().unwrap_or("none named"),
        aws.account_id,
        aws.region
    );

    let client = AwsClient::new(&aws);

    println!("aws: deny the test role and allow it again");
    let request = step(
        "deny_all",
        3,
        "aws-iam",
        "aws-iam/1",
        json!({ "role_name": aws.test_role_name }),
    );
    // ACT, PUT BACK, THEN ASSERT, in that order and never another. An assertion ends the
    // test where it stands, so an assertion before the restore leaves the estate switched
    // off. That happened on 27 December 2026: a fault in reading AWS's answer made the
    // first step report failure, the test stopped on it, and the deny policy was left on a
    // real role because the line that removes it was three assertions further down. The
    // estate belongs to somebody else. Put it back first and be disappointed afterwards.
    let outcome = AwsIam.execute(&client, &request);
    println!("  execute  {:?} {:?}", outcome.state, outcome.detail);

    let probe = AwsIam.probe(&client, &request);
    println!("  probe    {:?} {:?}", probe.state, probe.detail);

    // The policy document AWS now holds, read with a plain call rather than through the
    // connector, so that what was written is checked and not merely that something was.
    // AWS returns a policy document URL-encoded on the wire.
    let stored = client.call(
        &recorder_switch::connector::EstateRequest::new("POST", "/iam/").with_body(json!({
            "Action": "GetRolePolicy",
            "RoleName": aws.test_role_name,
            "PolicyName": "ProvaneoOffSwitchDenyAll",
        })),
    );
    match &stored {
        Ok(stored) => println!("  stored   {} {}", stored.status, stored.body),
        Err(unreadable) => println!("  stored   could not be read: {}", unreadable.message),
    }

    // Attempted whatever happened above, because AWS may well have applied a step whose
    // answer we failed to read, and that is exactly the case where putting it back matters.
    let restored = AwsIam
        .compensate(&client, &request)
        .expect("deny_all declares a compensation");
    println!("  restore  {:?} {:?}", restored.state, restored.detail);

    let gone = client.call(
        &recorder_switch::connector::EstateRequest::new("POST", "/iam/").with_body(json!({
            "Action": "GetRolePolicy",
            "RoleName": aws.test_role_name,
            "PolicyName": "ProvaneoOffSwitchDenyAll",
        })),
    );
    match &gone {
        Ok(gone) => println!("  after    {}", gone.status),
        Err(unreadable) => println!("  after    could not be read: {}", unreadable.message),
    }

    assert_eq!(outcome.state, StepState::Succeeded, "{:?}", outcome.detail);
    assert_eq!(
        probe.state,
        ProbeState::NotSupported,
        "AWS publishes no read that confirms a deny is being enforced, so this probe must \
         keep saying so"
    );
    let stored = stored.expect("reading the policy back");
    assert_eq!(
        stored.status, 200,
        "the deny policy is not there: {}",
        stored.body
    );
    assert_eq!(
        restored.state,
        StepState::Succeeded,
        "THE TEST ROLE IS STILL DENIED EVERYTHING. Removing the deny failed: {:?}",
        restored.detail
    );
    assert_eq!(
        gone.expect("reading the policy back after the restore")
            .status,
        404,
        "the deny policy is still on the role"
    );

    // The access key read-back, which is the one absence AWS really does publish. It is
    // only exercised when the settings name a key, because an account need not have one.
    if let (Some(user_name), Some(key_id)) = (&aws.test_user_name, &aws.test_access_key_id) {
        println!("aws: deactivate the test access key, read it back and activate it again");
        // Written out rather than handed to `off_then_on`, because the order matters here.
        // Everything that explains a failure is printed before anything is asserted: an
        // assertion ends the test, and a diagnostic that only runs when the test passes is
        // a diagnostic that is never there when it is wanted. Found the hard way on 27
        // December 2026, when the read-back below failed and the line added to explain it
        // sat after the assertion and never ran.
        let key_step = step(
            "deactivate_access_key",
            1,
            "aws-iam",
            "aws-iam/1",
            json!({ "user_name": user_name, "access_key_id": key_id }),
        );

        let outcome = AwsIam.execute(&client, &key_step);
        println!("  execute  {:?} {:?}", outcome.state, outcome.detail);

        // The keys read back with a plain call of our own, so the answer's shape is seen
        // rather than inferred from what the connector made of it.
        match client.call(
            &recorder_switch::connector::EstateRequest::new("POST", "/iam/")
                .with_body(json!({ "Action": "ListAccessKeys", "UserName": user_name })),
        ) {
            Ok(listed) => println!("  listed   {} {}", listed.status, listed.body),
            Err(unreadable) => println!("  listed   could not be read: {}", unreadable.message),
        }

        let probe = AwsIam.probe(&client, &key_step);
        println!(
            "  probe    {:?} observed {:?} detail {:?}",
            probe.state, probe.observed, probe.detail
        );

        let restored = AwsIam
            .compensate(&client, &key_step)
            .expect("deactivate_access_key declares a compensation");
        println!("  restore  {:?} {:?}", restored.state, restored.detail);

        // The key is read back once more after the restore, because the earlier runs put
        // it back and then ended without anything confirming that it had.
        match client.call(
            &recorder_switch::connector::EstateRequest::new("POST", "/iam/")
                .with_body(json!({ "Action": "ListAccessKeys", "UserName": user_name })),
        ) {
            Ok(listed) => println!("  after    {} {}", listed.status, listed.body),
            Err(unreadable) => println!("  after    could not be read: {}", unreadable.message),
        }

        assert_eq!(
            outcome.state,
            StepState::Succeeded,
            "the estate did not accept the step, so nothing was changed: {:?}",
            outcome.detail
        );
        assert_eq!(
            restored.state,
            StepState::Succeeded,
            "THE TEST ACCESS KEY IS STILL INACTIVE. Putting it back failed: {:?}",
            restored.detail
        );
        assert_eq!(
            probe.state,
            ProbeState::ConfirmedAbsent,
            "the read-back said {:?} and the test expected ConfirmedAbsent. The key has been \
             put back. Detail: {:?}",
            probe.state,
            probe.detail
        );
    } else {
        println!("aws: no test access key in the settings, so that read-back is not exercised");
    }

    // The session deny, which is the one call here whose body carries a value the signed
    // plan chose. Form-encoding and signing both sit between the connector and the
    // estate, so the document is read back and compared byte for byte rather than
    // trusting that a 200 means the right bytes arrived.
    println!("aws: deny sessions issued before a cutoff, read the document back, remove it");
    let cutoff = "2026-12-25T06:11:04Z";
    let session_deny = step(
        "deny_sessions_before",
        3,
        "aws-iam",
        "aws-iam/1",
        json!({ "role_name": aws.test_role_name, "issued_before": cutoff }),
    );
    let outcome = AwsIam.execute(&client, &session_deny);
    println!("  execute  {:?} {:?}", outcome.state, outcome.detail);
    assert_eq!(outcome.state, StepState::Succeeded, "{:?}", outcome.detail);

    let stored = client
        .call(
            &recorder_switch::connector::EstateRequest::new("POST", "/iam/").with_body(json!({
                "Action": "GetRolePolicy",
                "RoleName": aws.test_role_name,
                "PolicyName": "ProvaneoOffSwitchDenySessionsBefore",
            })),
        )
        .expect("reading the session deny back");
    assert_eq!(
        stored.status, 200,
        "the session deny is not there: {}",
        stored.body
    );
    let document = percent_decoded(
        stored
            .body
            .get("PolicyDocument")
            .and_then(Value::as_str)
            .expect("the answer carries the policy document"),
    );
    println!("  stored   {document}");
    assert_eq!(
        document,
        format!(
            "{{\"Version\":\"2012-10-17\",\"Statement\":[{{\"Sid\":\"ProvaneoOffSwitchDenySessionsBefore\",\
             \"Effect\":\"Deny\",\"Action\":[\"*\"],\"Resource\":[\"*\"],\"Condition\":{{\"DateLessThan\":\
             {{\"aws:TokenIssueTime\":\"{cutoff}\"}}}}}}]}}"
        ),
        "the document the estate holds is not the document the connector built"
    );

    // Removed by running the restore action forward, which is how a restore plan does it,
    // rather than through `compensate`.
    let lifted = AwsIam.execute(
        &client,
        &step(
            "allow_sessions_before",
            3,
            "aws-iam",
            "aws-iam/1",
            json!({ "role_name": aws.test_role_name }),
        ),
    );
    println!("  restore  {:?} {:?}", lifted.state, lifted.detail);
    assert_eq!(
        lifted.state,
        StepState::Succeeded,
        "THE TEST ROLE STILL DENIES ITS EARLIER SESSIONS: {:?}",
        lifted.detail
    );

    // The unconditional deny, removed the same way: by the restore action and not by the
    // compensation, so that both routes out are exercised against the estate.
    println!("aws: deny the role again and lift it with the restore action");
    let denied_again = AwsIam.execute(&client, &request);
    assert_eq!(
        denied_again.state,
        StepState::Succeeded,
        "{:?}",
        denied_again.detail
    );
    let allowed = AwsIam.execute(
        &client,
        &step(
            "allow_role",
            3,
            "aws-iam",
            "aws-iam/1",
            json!({ "role_name": aws.test_role_name }),
        ),
    );
    println!("  restore  {:?} {:?}", allowed.state, allowed.detail);
    assert_eq!(
        allowed.state,
        StepState::Succeeded,
        "THE TEST ROLE IS STILL DENIED EVERYTHING: {:?}",
        allowed.detail
    );

    // The inline policy budget. A role that is already full refuses the deny, and the
    // connector attaches the managed policy instead rather than leave the agent running.
    // Not every mock enforces the budget, so the test fills the role, asks, and then
    // asserts on what the estate actually answered.
    println!("aws: fill the role's inline policy budget and ask for the deny again");
    // The filler has to be ACCEPTED and leave too little room for the deny. That is a
    // narrow target and both ways of missing it look like a pass if nobody reads the
    // output, which is how this case proved nothing three runs in a row on 27 December
    // 2026. First it was one ARN padded to 9,800 characters, which AWS refused as a
    // malformed document. Then it was 240 real-looking ARNs, 10,910 characters, which AWS
    // refused for being over the 10,240 byte budget on its own.
    //
    // 223 of them is 10,145 characters, which fits, and leaves 95 bytes of a role's budget
    // against a deny document of 121. So the filler is stored and the deny is the call that
    // cannot fit, which is the only arrangement that exercises the fallback.
    let resources = (0..223)
        .map(|n| format!("\"arn:aws:s3:::provaneo-filler-bucket-{n:04}/*\""))
        .collect::<Vec<_>>()
        .join(",");
    let filler = format!(
        "{{\"Version\":\"2012-10-17\",\"Statement\":[{{\"Sid\":\"Filler\",\"Effect\":\"Deny\",\
         \"Action\":[\"s3:GetObject\"],\"Resource\":[{resources}]}}]}}"
    );
    // Asserted rather than trusted, because the arithmetic above is the whole case. A
    // filler that does not fit tests nothing and says it passed.
    assert!(
        filler.len() < 10_240,
        "the filler is {} bytes and a role's whole inline budget is 10,240, so AWS will \
         refuse the filler itself and the fallback will never be reached",
        filler.len()
    );
    let filled = client
        .call(
            &recorder_switch::connector::EstateRequest::new("POST", "/iam/").with_body(json!({
                "Action": "PutRolePolicy",
                "RoleName": aws.test_role_name,
                "PolicyName": "ProvaneoLiveTestFiller",
                "PolicyDocument": filler,
            })),
        )
        .expect("writing the filler policy");
    println!(
        "  filler   {} {} characters {}",
        filled.status,
        filler.len(),
        if filled.status == 200 {
            String::new()
        } else {
            // Say why it was refused. A status on its own sent two runs by with this case
            // quietly proving nothing.
            filled.body.to_string()
        }
    );
    if filled.status == 200 {
        let squeezed = AwsIam.execute(&client, &request);
        println!("  execute  {:?} {:?}", squeezed.state, squeezed.detail);
        let said = squeezed.detail.message.clone().unwrap_or_default();
        if said.contains("AWSDenyAll") {
            println!("  the estate refused the inline policy and the managed policy was attached");
            assert_eq!(squeezed.state, StepState::Succeeded);
            let detached = client
                .call(
                    &recorder_switch::connector::EstateRequest::new("POST", "/iam/").with_body(
                        json!({
                            "Action": "DetachRolePolicy",
                            "RoleName": aws.test_role_name,
                            "PolicyArn": "arn:aws:iam::aws:policy/AWSDenyAll",
                        }),
                    ),
                )
                .expect("detaching the managed policy the test attached");
            println!("  detach   {}", detached.status);
            assert_eq!(
                detached.status, 200,
                "THE TEST ROLE IS STILL DENIED EVERYTHING by the managed policy AWSDenyAll"
            );
        } else {
            println!(
                "  this estate did not enforce the ten thousand two hundred and forty \
                 character budget, so the fallback was not reached here and stays proved \
                 only by the recorded case"
            );
            assert_eq!(
                squeezed.state,
                StepState::Succeeded,
                "{:?}",
                squeezed.detail
            );
            let allowed = AwsIam
                .compensate(&client, &request)
                .expect("deny_all declares a compensation");
            assert_eq!(
                allowed.state,
                StepState::Succeeded,
                "THE TEST ROLE IS STILL DENIED EVERYTHING: {:?}",
                allowed.detail
            );
        }
    } else {
        println!(
            "  THE BUDGET PATH WAS NOT EXERCISED. AWS refused the filler policy itself, so \
             nothing here says anything about what the connector does when the inline \
             budget is full. That fallback is still proved by its recorded cases alone, and \
             whoever writes the status note owes a reader that sentence."
        );
    }
    let removed = client
        .call(
            &recorder_switch::connector::EstateRequest::new("POST", "/iam/").with_body(json!({
                "Action": "DeleteRolePolicy",
                "RoleName": aws.test_role_name,
                "PolicyName": "ProvaneoLiveTestFiller",
            })),
        )
        .expect("removing the filler policy");
    println!("  cleanup  {}", removed.status);

    println!(
        "aws: IAM Roles Anywhere is not exercised here. No mock in reach implements it, so \
         that lever is proved only by its recorded cases until a real account is used."
    );

    // A ROLE THIS RUNNER MAY NOT TOUCH, which is not the same case as a role the account
    // does not hold, and against a real account it cannot be made into that case.
    //
    // This assertion used to expect a skip with `target_absent`, and it failed against a
    // real account on 27 December 2026 for a reason worth keeping: IAM AUTHORISES BEFORE IT
    // CHECKS EXISTENCE. A runner holding `PutRolePolicy` on one role's ARN gets
    // `AccessDenied` for every other role name, missing or not, and never reaches
    // `NoSuchEntity`. So a least-privileged runner, which is the configuration the reach
    // guide recommends and the only one worth proving, cannot produce an absent role at
    // all. The old assertion could only have passed by granting the runner `PutRolePolicy`
    // on `*`, which would have proved the connector against a configuration no customer
    // should run.
    //
    // The absence path stays proved by its recorded cases, which is the right place for a
    // response only AWS can decide to send. What a real account can show, and what matters
    // more, is asserted here instead: a step the runner is not allowed to take is reported
    // as NOT PERMITTED. Never as a success, and never as a skip. A switch that answers
    // "there was nothing to withdraw" when the truth is "I was refused" writes a receipt
    // saying an access was removed that is still live, and an under-permissioned runner is
    // the likeliest way for that to happen in a real estate.
    println!("aws: a role this runner may not touch is refused, and says so");
    let refused = AwsIam.execute(
        &client,
        &step(
            "deny_all",
            3,
            "aws-iam",
            "aws-iam/1",
            json!({ "role_name": "provaneo-no-such-role-anywhere" }),
        ),
    );
    println!("  execute  {:?} {:?}", refused.state, refused.detail);
    assert_eq!(
        refused.state,
        StepState::Failed,
        "a refusal is a failure to act and must never be reported as anything softer: {:?}",
        refused.detail
    );
    assert_eq!(
        refused.reason,
        Some(recorder_switch::step::Reason::NotPermitted),
        "{:?}",
        refused.detail
    );
    assert_ne!(
        refused.reason,
        Some(recorder_switch::step::Reason::TargetAbsent),
        "AccessDenied must never be read as an absence. IAM authorises before it checks \
         existence, so the two look alike on the wire and only one of them means the \
         access is gone"
    );
}

/// AWS returns a policy document percent-encoded on the wire, so the test decodes it
/// before comparing. Only the escapes a policy document can carry.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).expect("a policy document is UTF-8")
}
