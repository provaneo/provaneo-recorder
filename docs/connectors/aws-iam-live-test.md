# AWS IAM live test passed, 27 December 2026

Run against a real AWS account in us-east-1, the same way GitHub, Okta and Slack were run.
Final run: 1 passed, 0 failed, 7.23s. The run before it is kept with it, because that one
printed "THE BUDGET PATH WAS NOT EXERCISED" and the comparison is the point.

The account was left as it was found: the role has no inline deny policy (read back 404),
the access key is Active, the session cutoff document was removed, and the budget case's
filler and its managed policy were both cleaned up.

## What a real account proved that 28 recorded cases could not

- The deny policy is stored and reads back byte for byte, then lifts.
- The access key is deactivated and AWS itself reports `Inactive`, then `Active` again.
- The session cutoff deny is written and its document compared, `DateLessThan` on
  `aws:TokenIssueTime` included, then removed.
- THE INLINE BUDGET FALLBACK IS TAKEN. The role's 10,240 character budget was filled to
  10,145, the deny document is 121 bytes, so the deny could not fit and the connector
  attached the managed `AWSDenyAll` instead, then detached it. This had never been reached:
  moto accepted a policy well past the cap, so the mock run never produced the refusal the
  fallback exists for.
- A STEP THE RUNNER MAY NOT TAKE IS REPORTED AS NOT PERMITTED, `StepState::Failed` with
  `Reason::NotPermitted`, never a success and never a skip. This matters more than it looks:
  a switch that reports "nothing to withdraw" when it was actually refused writes a receipt
  saying an access was removed while it is still live, and an under-permissioned runner is
  the likeliest way for that to reach a customer.

## What is still not proved, and must be said in the status note

- IAM ROLES ANYWHERE WAS NOT EXERCISED AT ALL, and a real account did not change that:
  nothing in reach implements it. It stays proved by its recorded cases. The run prints this
  itself rather than leaving a reader to assume otherwise.
- NO CASE SHOWS A DENY BEING ENFORCED, by design. The probe answers `NotSupported` and says
  why: AWS publishes no call that shows whether a deny is being applied yet, and states no
  bound on how long it takes. The budget case has no probe line either, so it shows the
  managed policy was attached, not that any region had begun applying it.
- The absent-role case was REPLACED, not fixed, and should not be reinstated. IAM authorises
  before it checks existence, so a least-privileged runner asking about a role that does not
  exist gets 403 AccessDenied and can never produce NoSuchEntity. Proving it would mean
  widening the runner's permissions past what the reach guide recommends, which would make
  the test prove something no customer's configuration does.

## The fault this found in our own code, which no mock could have

`src/estates.rs` sent `accept: application/json` to every estate. Real IAM honours it and
answers JSON; moto ignores it and answers XML. So every real read parsed to `Null` and every
real write looked like a 200 with an unreadable body. Three runs were lost to it, and one of
them left a deny policy on a real role because an assertion sat between the act and the
restore. The header is now `text/xml` for IAM and `application/json` elsewhere, `read_body`
returns `Result` so an unreadable 2xx becomes an `Unreachable` quoting the first 300
characters, and every live case acts, restores, then asserts.
