//! The shipper: it moves spooled receipts to wherever the tenant's ledger lives, and it
//! is allowed to be slow, interrupted or offline for a week without anything being lost.
//!
//! Four properties, and each one is a promise in the specification rather than a
//! preference:
//!
//! 1. Delivery is at-least-once. A batch that might have arrived is sent again, and the
//!    receiving side deduplicates by `receipt_id`. The alternative, at-most-once, loses
//!    evidence exactly when the network is worst, which is exactly when something
//!    interesting is happening.
//! 2. The cursor advances only after the far side has said yes. A crash between the two
//!    costs a repeated batch, never a skipped one.
//! 3. Retries back off exponentially with full jitter, so a thousand recorders coming
//!    back after an outage do not arrive together.
//! 4. Nothing here can lose a receipt on its own. The only thing that discards a receipt
//!    is the operator's spool overflow policy, and that is recorded.

pub mod cursor;
pub mod transport;

use cursor::Cursor;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::time::Instant;
use transport::{Outcome, Transport};

/// Renewed this long before it runs out, so that a token never expires mid-batch and a
/// collector that is briefly unreachable has several tries before anything waits.
const RENEW_WITH_LEFT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub endpoint: String,
    /// A file holding the current bearer token. It is read before every attempt, so a
    /// rotated token is picked up without a restart and a short-lived token is the
    /// normal case rather than an upgrade.
    pub token_file: Option<PathBuf>,
    /// Where to exchange the long-lived token for one scoped to this tenant and this
    /// hour. Unset, the token in the file is the token that is sent.
    pub token_endpoint: Option<String>,
    /// Whose receipts these are, which is what a short-lived token is scoped to.
    pub tenant: String,
    pub batch_max_receipts: usize,
    pub batch_max_bytes: usize,
    pub backoff_initial_ms: u64,
    pub backoff_max_ms: u64,
}

impl Settings {
    pub fn backoff(&self, attempt: u32) -> Duration {
        // Full jitter: a uniform draw from zero to the current ceiling. Equal-interval
        // retries from many recorders rebuild the outage they are waiting out.
        let ceiling = self
            .backoff_initial_ms
            .saturating_mul(1u64 << attempt.min(16))
            .min(self.backoff_max_ms);
        Duration::from_millis(jitter(ceiling))
    }
}

fn jitter(ceiling: u64) -> u64 {
    if ceiling == 0 {
        return 0;
    }
    let mut bytes = [0u8; 8];
    getrandom(&mut bytes);
    u64::from_le_bytes(bytes) % (ceiling + 1)
}

fn getrandom(bytes: &mut [u8; 8]) {
    // One syscall, no crate: the shipper needs jitter, not a random number generator.
    use std::io::Read;
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(bytes);
    }
}

/// What one pass over the spool did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pass {
    pub batches: u64,
    pub receipts: u64,
    pub duplicates: u64,
    pub attempts: u64,
    /// True when the far side refused in a way that retrying will not fix.
    pub refused: bool,
}

pub struct Shipper<T: Transport> {
    settings: Settings,
    spool: PathBuf,
    cursor: Cursor,
    transport: T,
    /// The short-lived token in hand, if one has been asked for. In memory only: a token
    /// good for an hour has no business being written to disk, and a restart costs one
    /// request.
    held: Option<Held>,
}

struct Held {
    token: String,
    until: Instant,
}

impl<T: Transport> Shipper<T> {
    pub fn new(settings: Settings, spool: &Path, transport: T) -> Result<Self, String> {
        let mut cursor = Cursor::load(&cursor_path(spool))?;
        if let Ok(text) = std::fs::read_to_string(spool) {
            cursor.migrate(&text);
        }
        Ok(Self {
            settings,
            spool: spool.to_path_buf(),
            cursor,
            transport,
            held: None,
        })
    }

    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }

    /// Ships everything currently spooled, retrying a batch until it is accepted or
    /// refused for a reason retrying cannot fix.
    ///
    /// `sleep` is passed in rather than called, so a test can run a week of backoff in a
    /// millisecond and still exercise the same code.
    pub fn ship(&mut self, sleep: &mut dyn FnMut(Duration)) -> Result<Pass, String> {
        let mut pass = Pass::default();
        loop {
            let batch = self.next_batch()?;
            if batch.lines.is_empty() {
                return Ok(pass);
            }

            let mut attempt = 0u32;
            loop {
                pass.attempts += 1;
                let token = match self.token() {
                    Ok(token) => token,
                    Err(e) => {
                        // The same shape as an ingest that is down, because that is what
                        // it is: nothing can be sent yet and nothing is lost by waiting.
                        let wait = self.settings.backoff(attempt);
                        eprintln!(
                            "provaneo-recorder: {e}. {} receipt{} still spooled, trying \
                             again in {} ms.",
                            batch.lines.len(),
                            if batch.lines.len() == 1 { "" } else { "s" },
                            wait.as_millis()
                        );
                        sleep(wait);
                        attempt = attempt.saturating_add(1);
                        continue;
                    }
                };
                match self
                    .transport
                    .send(&self.settings.endpoint, token.as_deref(), &batch.lines)
                {
                    Outcome::Accepted {
                        accepted,
                        duplicates,
                    } => {
                        // Only now. A crash before this line costs a repeated batch; a
                        // cursor advanced before the answer would cost the evidence.
                        self.cursor
                            .advance(batch.end_sequence, batch.lines.len() as u64);
                        self.cursor.save(&cursor_path(&self.spool))?;
                        pass.batches += 1;
                        pass.receipts += accepted as u64;
                        pass.duplicates += duplicates as u64;
                        break;
                    }
                    Outcome::Retry(reason) => {
                        let wait = self.settings.backoff(attempt);
                        eprintln!(
                            "provaneo-recorder: ingest unavailable ({reason}). {} receipt{} \
                             still spooled, retrying in {} ms.",
                            batch.lines.len(),
                            if batch.lines.len() == 1 { "" } else { "s" },
                            wait.as_millis()
                        );
                        sleep(wait);
                        attempt = attempt.saturating_add(1);
                    }
                    Outcome::Refused(reason) => {
                        // The receipts stay where they are. A shipper that discarded
                        // what the far side would not take would be destroying evidence
                        // to tidy a queue.
                        eprintln!(
                            "provaneo-recorder: ingest refused this batch ({reason}). \
                             Nothing has been discarded and nothing more will be sent \
                             until this is resolved."
                        );
                        pass.refused = true;
                        return Ok(pass);
                    }
                }
            }
        }
    }

    /// The token to send with the next batch.
    ///
    /// With no endpoint configured this is what the file holds, read before every attempt
    /// so that anything rewriting the file renews without a restart. With an endpoint, the
    /// file's token is the long-lived one and is exchanged for a token scoped to this
    /// tenant and this hour, which is what goes over the wire. A failed exchange is never
    /// answered by falling back to the long-lived token: sending that is the thing this
    /// setting exists to stop, and a batch that waits loses nothing.
    fn token(&mut self) -> Result<Option<String>, String> {
        let Some(path) = self.settings.token_file.clone() else {
            return Ok(None);
        };
        let on_disk = std::fs::read_to_string(&path)
            .map(|t| t.trim().to_string())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let Some(endpoint) = self.settings.token_endpoint.clone() else {
            return Ok(Some(on_disk));
        };

        if let Some(held) = &self.held {
            if held.until.saturating_duration_since(Instant::now()) > RENEW_WITH_LEFT {
                return Ok(Some(held.token.clone()));
            }
        }
        match self
            .transport
            .exchange(&endpoint, &on_disk, &self.settings.tenant)
        {
            Ok(issued) => {
                self.held = Some(Held {
                    token: issued.token.clone(),
                    until: Instant::now() + Duration::from_secs(issued.expires_in_secs),
                });
                Ok(Some(issued.token))
            }
            Err(e) => {
                // A token in hand that has not run out yet is better than nothing: it is
                // still inside its hour, and the collector will tell us if it disagrees.
                match &self.held {
                    Some(held) if held.until > Instant::now() => {
                        eprintln!(
                            "provaneo-recorder: could not renew the sending token ({e}). \
                             Carrying on with the one in hand."
                        );
                        Ok(Some(held.token.clone()))
                    }
                    _ => Err(format!("could not get a token to send with: {e}")),
                }
            }
        }
    }

    fn next_batch(&self) -> Result<Batch, String> {
        let text = std::fs::read_to_string(&self.spool)
            .map_err(|e| format!("{}: {e}", self.spool.display()))?;
        let mut lines = Vec::new();
        let mut bytes = 0usize;
        let mut end = None;
        let mut unreadable = 0usize;

        for line in text.lines() {
            let Some(sequence) = cursor::sequence_of(line) else {
                // A line that is not a receipt cannot be placed in the chain, so it is
                // left where it is and counted rather than sent unordered.
                unreadable += 1;
                continue;
            };
            if !self.cursor.is_ahead(sequence) {
                continue;
            }
            let width = line.len() + 1;
            if !lines.is_empty()
                && (lines.len() >= self.settings.batch_max_receipts
                    || bytes + width > self.settings.batch_max_bytes)
            {
                break;
            }
            lines.push(line.to_string());
            bytes += width;
            end = Some(sequence);
        }
        if unreadable > 0 {
            eprintln!(
                "provaneo-recorder: {unreadable} line{} in the spool {} not a receipt and {} \
                 been left where {} are. Everything else is being shipped.",
                if unreadable == 1 { "" } else { "s" },
                if unreadable == 1 { "is" } else { "are" },
                if unreadable == 1 { "has" } else { "have" },
                if unreadable == 1 { "it is" } else { "they" }
            );
        }
        Ok(Batch {
            lines,
            end_sequence: end,
        })
    }
}

struct Batch {
    lines: Vec<String>,
    /// The sequence of the last receipt in the batch, which the cursor takes once the
    /// far side has accepted it.
    end_sequence: Option<u64>,
}

pub fn cursor_path(spool: &Path) -> PathBuf {
    spool.with_file_name("cursor.json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use transport::Recording;

    fn settings(endpoint: &str) -> Settings {
        Settings {
            endpoint: endpoint.into(),
            token_file: None,
            token_endpoint: None,
            tenant: "ten_test".into(),
            batch_max_receipts: 2,
            batch_max_bytes: 1024 * 1024,
            backoff_initial_ms: 1,
            backoff_max_ms: 4,
        }
    }

    fn spool_with(lines: usize) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "provaneo-ship-{}-{lines}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("receipts.jsonl");
        let body: String = (0..lines)
            .map(|i| format!("{{\"receipt_id\":\"r{i}\",\"sequence\":{i}}}\n"))
            .collect();
        std::fs::write(&path, body).expect("spool");
        path
    }

    #[test]
    fn ships_in_batches_and_stops_when_the_spool_is_drained() {
        let spool = spool_with(5);
        let mut shipper = Shipper::new(settings("x"), &spool, Recording::accepting()).unwrap();
        let pass = shipper.ship(&mut |_| {}).unwrap();
        assert_eq!(pass.batches, 3, "two, two and one");
        assert_eq!(pass.receipts, 5);
        assert_eq!(shipper.cursor().shipped, 5);
    }

    #[test]
    fn a_second_pass_ships_nothing_until_there_is_something_new() {
        let spool = spool_with(2);
        let mut shipper = Shipper::new(settings("x"), &spool, Recording::accepting()).unwrap();
        shipper.ship(&mut |_| {}).unwrap();
        let again = shipper.ship(&mut |_| {}).unwrap();
        assert_eq!(again, Pass::default());
    }

    #[test]
    fn the_cursor_survives_a_restart() {
        let spool = spool_with(4);
        {
            let mut shipper = Shipper::new(settings("x"), &spool, Recording::accepting()).unwrap();
            shipper.ship(&mut |_| {}).unwrap();
        }
        std::fs::write(&spool, {
            let mut text = std::fs::read_to_string(&spool).unwrap();
            text.push_str("{\"receipt_id\":\"r4\",\"sequence\":4}\n");
            text
        })
        .unwrap();

        let mut resumed = Shipper::new(settings("x"), &spool, Recording::accepting()).unwrap();
        let pass = resumed.ship(&mut |_| {}).unwrap();
        assert_eq!(pass.receipts, 1, "only the receipt written since");
        assert_eq!(resumed.cursor().shipped, 5);
    }

    #[test]
    fn an_unavailable_ingest_is_retried_and_nothing_is_lost() {
        let spool = spool_with(2);
        let mut waits = Vec::new();
        let mut shipper =
            Shipper::new(settings("x"), &spool, Recording::failing_then_accepting(3)).unwrap();
        let pass = shipper
            .ship(&mut |d| waits.push(d.as_millis() as u64))
            .unwrap();
        assert_eq!(pass.receipts, 2);
        assert_eq!(pass.attempts, 4, "three refusals and the one that worked");
        assert_eq!(waits.len(), 3);
        assert!(
            waits.iter().all(|w| *w <= 4),
            "backoff is capped: {waits:?}"
        );
    }

    #[test]
    fn a_batch_that_was_already_delivered_is_reported_as_duplicate_not_lost() {
        let spool = spool_with(2);
        let mut shipper = Shipper::new(settings("x"), &spool, Recording::duplicating()).unwrap();
        let pass = shipper.ship(&mut |_| {}).unwrap();
        assert_eq!(pass.duplicates, 2);
        assert_eq!(shipper.cursor().shipped, 2);
    }

    #[test]
    fn a_batch_capped_by_bytes_still_delivers_every_receipt() {
        // The batch is cut short by the byte cap. If the cursor ever ran past a line
        // that was not in the batch, that receipt would be marked delivered and then
        // skipped for ever. This asserts
        // against the transport's own record of what it was handed, not against the
        // count the shipper reports about itself.
        let spool = spool_with(10);
        let mut settings = settings("http://example.invalid/v1/receipts");
        settings.batch_max_receipts = 1000;
        settings.batch_max_bytes = 40; // a line is about 24 bytes, so one or two a batch
        let mut shipper = Shipper::new(settings, &spool, Recording::accepting()).unwrap();
        let pass = shipper.ship(&mut |_| {}).expect("a pass");

        assert_eq!(pass.receipts, 10, "every receipt counted");
        let sent = shipper.transport.seen();
        assert_eq!(sent.len(), 10, "every receipt actually handed over");
        for (i, line) in sent.iter().enumerate() {
            assert!(
                line.contains(&format!("\"r{i}\"")),
                "receipt {i} out of order or missing: {line}"
            );
        }
        assert_eq!(
            shipper.cursor().last_sequence,
            Some(9),
            "the cursor names the last receipt sent, not one beyond it"
        );
    }

    #[test]
    fn a_refusal_stops_the_pass_and_keeps_the_receipts() {
        let spool = spool_with(4);
        let mut shipper = Shipper::new(settings("x"), &spool, Recording::refusing()).unwrap();
        let pass = shipper.ship(&mut |_| {}).unwrap();
        assert!(pass.refused);
        assert_eq!(pass.receipts, 0);
        assert_eq!(
            shipper.cursor().last_sequence,
            None,
            "the cursor did not move"
        );
    }

    #[test]
    fn a_trimmed_spool_does_not_swallow_the_receipts_that_moved() {
        // The overflow policy rewrites the spool from the front, so every remaining
        // receipt changes its position in the file while keeping its place in the chain.
        // A shipper that counted bytes read the new file at the old offset and reported
        // an empty pass, and those receipts were never delivered.
        let spool = spool_with(4);
        let mut shipper = Shipper::new(settings("x"), &spool, Recording::accepting()).unwrap();
        shipper.ship(&mut |_| {}).unwrap();

        // Sequences 0 and 1 are dropped from the front and 4 and 5 are appended, which
        // is what a trim looks like from the outside.
        std::fs::write(
            &spool,
            "{\"receipt_id\":\"r2\",\"sequence\":2}\n\
             {\"receipt_id\":\"r3\",\"sequence\":3}\n\
             {\"receipt_id\":\"r4\",\"sequence\":4}\n\
             {\"receipt_id\":\"r5\",\"sequence\":5}\n",
        )
        .unwrap();

        let mut resumed = Shipper::new(settings("x"), &spool, Recording::accepting()).unwrap();
        let pass = resumed.ship(&mut |_| {}).expect("a pass");
        assert_eq!(pass.receipts, 2, "the two written since, and no more");
        let sent = resumed.transport.seen();
        assert_eq!(sent.len(), 2);
        assert!(sent[0].contains("\"r4\""), "{sent:?}");
        assert!(sent[1].contains("\"r5\""), "{sent:?}");
    }

    #[test]
    fn a_line_that_is_not_a_receipt_is_left_where_it_is() {
        let spool = spool_with(2);
        std::fs::write(&spool, {
            let mut text = std::fs::read_to_string(&spool).unwrap();
            text.push_str("half a line, as a crash leaves one\n");
            text
        })
        .unwrap();
        let mut shipper = Shipper::new(settings("x"), &spool, Recording::accepting()).unwrap();
        let pass = shipper.ship(&mut |_| {}).expect("a pass");
        assert_eq!(pass.receipts, 2, "the two receipts, not the broken line");
        assert_eq!(shipper.cursor().last_sequence, Some(1));
    }

    /// Everything about the short-lived token, including the case that matters most: a
    /// renewal that fails while receipts are waiting must cost nothing but time.
    mod renewing {
        use super::*;

        fn with_endpoint(dir: &std::path::Path) -> Settings {
            std::fs::write(dir.join("ingest.token"), "the-long-lived-token\n").expect("token");
            Settings {
                token_file: Some(dir.join("ingest.token")),
                token_endpoint: Some("https://collector.invalid/v1/token".into()),
                tenant: "acme".into(),
                ..settings("x")
            }
        }

        #[test]
        fn the_batch_carries_the_short_lived_token_and_never_the_long_lived_one() {
            let spool = spool_with(2);
            let dir = spool.parent().expect("a directory");
            let mut shipper =
                Shipper::new(with_endpoint(dir), &spool, Recording::accepting()).unwrap();
            let pass = shipper.ship(&mut |_| {}).expect("a pass");

            assert_eq!(pass.receipts, 2);
            assert_eq!(
                shipper.transport.renewals(),
                1,
                "one token for the whole pass"
            );
            for token in shipper.transport.tokens() {
                assert_eq!(token.as_deref(), Some("short-lived-acme-0"));
            }
        }

        #[test]
        fn a_renewal_that_fails_costs_time_and_no_receipts() {
            let spool = spool_with(2);
            let dir = spool.parent().expect("a directory");
            let mut waits = Vec::new();
            let mut shipper = Shipper::new(
                with_endpoint(dir),
                &spool,
                Recording::renewal_failing_times(3),
            )
            .unwrap();
            let pass = shipper
                .ship(&mut |d| waits.push(d.as_millis() as u64))
                .expect("a pass");

            assert_eq!(pass.receipts, 2, "every receipt still delivered");
            assert_eq!(
                waits.len(),
                3,
                "it waited between tries rather than giving up"
            );
            assert_eq!(shipper.transport.renewals(), 4);
            assert_eq!(
                shipper.transport.tokens(),
                vec![Some("short-lived-acme-3".to_string())],
                "nothing was sent until there was a token to send it with"
            );
            assert_eq!(shipper.cursor().last_sequence, Some(1));
        }

        #[test]
        fn with_no_endpoint_the_token_in_the_file_is_the_token_that_is_sent() {
            let spool = spool_with(1);
            let dir = spool.parent().expect("a directory");
            let settings = Settings {
                token_endpoint: None,
                ..with_endpoint(dir)
            };
            let mut shipper = Shipper::new(settings, &spool, Recording::accepting()).unwrap();
            shipper.ship(&mut |_| {}).expect("a pass");

            assert_eq!(shipper.transport.renewals(), 0, "nothing was asked for");
            assert_eq!(
                shipper.transport.tokens(),
                vec![Some("the-long-lived-token".to_string())]
            );
        }
    }

    #[test]
    fn backoff_is_bounded_and_jittered() {
        let s = Settings {
            backoff_initial_ms: 100,
            backoff_max_ms: 1000,
            ..settings("x")
        };
        for attempt in 0..20 {
            let wait = s.backoff(attempt).as_millis() as u64;
            assert!(wait <= 1000, "attempt {attempt} waited {wait} ms");
        }
    }
}
