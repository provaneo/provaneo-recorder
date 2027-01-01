//! One module per estate: Okta, Microsoft Entra and AWS IAM.
//!
//! Three rules hold across all three, and the code is shaped around them.
//!
//! **Every step can be undone, or needs no undoing.** No connector here performs an
//! action that leaves somebody having to issue and hand out a new credential. Okta's user
//! deactivation is documented as unrecoverable, Entra cannot restore a removed client
//! secret, and AWS cannot bring back a deleted access key, so in each estate the
//! reversible neighbour is used instead: suspend, disable, deactivate. Where a step
//! destroys nothing at all, such as ending a session, the target gets its access back by
//! authenticating again once the freeze is lifted, and the action declares no
//! compensation because there is nothing to put back.
//!
//! **A step says what was done and a probe says what was read.** Only `confirmed_absent`
//! means an estate was read and the access is gone. Where an estate publishes no read
//! that would show that, the probe answers `not_supported` and says why, rather than
//! dressing a stored change up as a confirmed one. Okta publishes no way to list a user's
//! sessions, and AWS publishes no way to see whether a deny policy is being enforced in
//! every region yet, so both of those say so.
//!
//! **A connector holds no credential and no host.** It builds a path and a body; the
//! `EstateClient` the customer's runner supplies adds the address, the credential and,
//! for AWS, the signature. The whole test set therefore runs with no network and no
//! account, which is the proof rather than the claim.
//!
//! ## Where these connectors refine `connector::classify`
//!
//! Every status goes through `classify` first. Two estates then need one documented
//! correction each, because the HTTP status alone says the wrong thing:
//!
//! - Okta answers `403` with `E0000038` when an operation is not allowed from the
//!   object's current state, such as suspending an account that is already suspended.
//!   That is a conflict, not a permission problem, and sending an operator to check
//!   permissions that are fine wastes the one hour that matters.
//! - AWS answers `400` for `Throttling` and `409` for `LimitExceeded`. A throttle read as
//!   an invalid request would never be retried, and a quota read as a conflict would be
//!   retried for ever.
//!
//! Both corrections read the estate's own error code, both are listed in the connector's
//! own module, and both are covered by a fixture.

pub mod aws;
pub mod entra;
pub mod github;
pub mod mcp_gateway;
pub mod okta;
pub mod slack;

use crate::connector::{Connector, Status};
use crate::step::Detail;

/// The estate's own description of why it refused, cut to a log line. Never a payload.
pub fn short(message: &str) -> String {
    let trimmed = message.trim();
    if trimmed.chars().count() <= 200 {
        return trimmed.to_string();
    }
    let cut: String = trimmed.chars().take(197).collect();
    format!("{cut}...")
}

/// Keeps the status in `code` and puts the estate's own error code and summary in
/// `message`, so that `code` means the same thing in every estate.
pub fn detail(status: u16, estate_code: &str, summary: Option<&str>) -> Detail {
    let message = match (estate_code.is_empty(), summary) {
        (true, None) => return Detail::code(status),
        (true, Some(summary)) => short(summary),
        (false, None) => estate_code.to_string(),
        (false, Some(summary)) => short(&format!("{estate_code}: {summary}")),
    };
    Detail::code(status).with_message(message)
}

/// Reads an RFC 3339 timestamp into seconds since the epoch, for the one probe that has
/// to compare two of them. Returns `None` for anything it does not fully understand,
/// because a probe that guesses at a date is worse than one that says it could not read.
pub fn rfc3339_to_unix(value: &str) -> Option<i64> {
    let value = value.trim();
    let (date, rest) = value.split_once('T')?;
    let mut date_parts = date.split('-');
    let year: i64 = date_parts.next()?.parse().ok()?;
    let month: i64 = date_parts.next()?.parse().ok()?;
    let day: i64 = date_parts.next()?.parse().ok()?;
    if date_parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Only UTC. Graph and Okta both answer in UTC, and an offset nobody has seen in a
    // response is not worth guessing at.
    let clock = rest.strip_suffix('Z')?;
    let clock = clock
        .split_once('.')
        .map_or(clock, |(whole, _fraction)| whole);
    let mut clock_parts = clock.split(':');
    let hour: i64 = clock_parts.next()?.parse().ok()?;
    let minute: i64 = clock_parts.next()?.parse().ok()?;
    let second: i64 = clock_parts.next()?.parse().ok()?;
    if clock_parts.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// Howard Hinnant's days-from-civil. Exact for every date in the Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Every connector the executor can run. A connector reaches this list only once it has
/// passed the shared test set; it reaches `Status::Available` only once it has been run
/// against a live account of that estate. Anything else is `ComingSoon`: visible, not
/// connectable, and never a step in a plan, so a receipt can never suggest an estate was
/// reached that nobody has proved we can reach.
pub fn all() -> Vec<Box<dyn Connector>> {
    vec![
        Box::new(mcp_gateway::McpGateway),
        Box::new(okta::Okta),
        Box::new(entra::Entra),
        Box::new(aws::AwsIam),
        Box::new(github::Github),
        Box::new(slack::Slack),
    ]
}

pub fn find(connector: &str) -> Option<Box<dyn Connector>> {
    all()
        .into_iter()
        .find(|c| c.declaration().connector == connector)
}

pub fn available() -> Vec<Box<dyn Connector>> {
    all()
        .into_iter()
        .filter(|c| c.declaration().status == Status::Available)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_timestamps_graph_and_okta_answer_with() {
        assert_eq!(rfc3339_to_unix("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(rfc3339_to_unix("2026-12-25T06:11:04Z"), Some(1_798_179_064));
        // Fractional seconds are dropped, not refused: Graph answers with them and
        // without them for the same field.
        assert_eq!(
            rfc3339_to_unix("2026-12-25T06:11:04.118Z"),
            rfc3339_to_unix("2026-12-25T06:11:04Z")
        );
    }

    #[test]
    fn refuses_what_it_does_not_fully_understand() {
        for bad in [
            "2026-12-25T06:11:04+05:30",
            "2026-12-25 06:11:04Z",
            "2026-13-25T06:11:04Z",
            "2026-12-25T25:11:04Z",
            "not a date",
            "",
        ] {
            assert_eq!(
                rfc3339_to_unix(bad),
                None,
                "{bad} should not have been read"
            );
        }
    }

    #[test]
    fn a_short_message_is_left_alone_and_a_long_one_is_cut() {
        assert_eq!(short("  refused  "), "refused");
        assert_eq!(short(&"a".repeat(400)).chars().count(), 200);
    }
}
