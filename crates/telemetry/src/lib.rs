//! What the recorder itself is doing, in the two shapes a customer's own tools already
//! read.
//!
//! This is deliberately not another console. A platform engineer running an agent has a
//! monitoring stack already, and a component that can only be watched through the
//! supplier's dashboard is a component they cannot put on their own alert rota. So the
//! recorder exposes counters on an endpoint they scrape, in the text format the
//! OpenTelemetry Prometheus exporter writes, on its default port, and sends one span per
//! recorded action to an OTLP collector they name.
//!
//! What it covers is the two shapes that run for as long as the agent does: the tap and
//! the gateway. `ship` and `anchor` are one-shot commands, so they serve nothing and
//! count nothing: an endpoint that appears and disappears with a command is worse than no
//! endpoint, and a second process trying to bind the same port while a tap holds it would
//! have made shipping fail for the sake of a counter. What those two did is printed when
//! they run and is in the receipts afterwards.
//!
//! Two things it will not do. It carries nothing about the traffic beyond what a receipt
//! already carries: a tool name, an outcome, a decision, never an argument or a value.
//! And it is off until an address is configured, because a recorder that opened a port
//! nobody asked for would be the first thing a security review stopped.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub mod spans;

/// Everything the recorder counts about itself.
///
/// Plain atomics for the totals and one small map for the counters that carry a label,
/// because the number of labels is the number of outcomes a protocol has, and the lock is
/// held for a few nanoseconds beside an action that costs a signature.
#[derive(Debug, Default)]
pub struct Metrics {
    /// Receipts written to the spool, which is the number a reader of the spool sees.
    pub written: AtomicU64,
    /// Observations that became a receipt and then could not be stored, because the
    /// spool was full and the operator chose to lose them.
    pub dropped: AtomicU64,
    /// Observations lost before they became a receipt, which carry no sequence number
    /// and so leave no gap in the chain. Counted separately for exactly that reason.
    pub lost_before_recording: AtomicU64,
    /// Actions by outcome, and rule decisions by verdict.
    outcomes: Mutex<BTreeMap<String, u64>>,
    decisions: Mutex<BTreeMap<String, u64>>,
}

impl Metrics {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn count(counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
    }

    /// One recorded action: its outcome, and what the rules said about it.
    pub fn recorded(&self, outcome: &str, decision: Option<&str>) {
        self.written.fetch_add(1, Ordering::Relaxed);
        bump(&self.outcomes, outcome);
        if let Some(decision) = decision {
            bump(&self.decisions, decision);
        }
    }

    /// The exposition, in the text format a Prometheus-compatible scraper reads.
    ///
    /// Written by hand rather than by a client library: it is forty lines of formatting,
    /// and the alternative is a dependency tree and an exporter in a binary whose whole
    /// argument is that it is one static file.
    pub fn render(&self, version: &str, shape: &str) -> String {
        let mut out = String::new();
        out.push_str(
            "# HELP provaneo_recorder_info The running recorder, as a label set.\n\
             # TYPE provaneo_recorder_info gauge\n",
        );
        out.push_str(&format!(
            "provaneo_recorder_info{{version=\"{}\",shape=\"{}\"}} 1\n",
            escape(version),
            escape(shape)
        ));

        for (name, help, value) in [
            (
                "provaneo_receipts_written_total",
                "Receipts written to the spool.",
                self.written.load(Ordering::Relaxed),
            ),
            (
                "provaneo_receipts_dropped_total",
                "Receipts written and then lost because the spool was full.",
                self.dropped.load(Ordering::Relaxed),
            ),
            (
                "provaneo_observations_lost_total",
                "Observations lost before becoming a receipt, which leave no gap in the chain.",
                self.lost_before_recording.load(Ordering::Relaxed),
            ),
        ] {
            out.push_str(&format!(
                "# HELP {name} {help}\n# TYPE {name} counter\n{name} {value}\n"
            ));
        }

        out.push_str(
            "# HELP provaneo_actions_total Recorded actions by outcome. The recorder's own \
             configuration receipt is not an action and is not counted here, so this is one \
             less than the receipts written, once per run.\n\
             # TYPE provaneo_actions_total counter\n",
        );
        for (outcome, count) in self.outcomes.lock().expect("outcomes").iter() {
            out.push_str(&format!(
                "provaneo_actions_total{{outcome=\"{}\"}} {count}\n",
                escape(outcome)
            ));
        }
        out.push_str(
            "# HELP provaneo_decisions_total Rule decisions by verdict. In observed mode a \
             deny here stopped nothing.\n\
             # TYPE provaneo_decisions_total counter\n",
        );
        for (decision, count) in self.decisions.lock().expect("decisions").iter() {
            out.push_str(&format!(
                "provaneo_decisions_total{{decision=\"{}\"}} {count}\n",
                escape(decision)
            ));
        }
        out
    }
}

fn bump(counter: &Mutex<BTreeMap<String, u64>>, key: &str) {
    let mut counter = counter.lock().expect("counter");
    *counter.entry(key.to_string()).or_insert(0) += 1;
}

/// A label value, with the three characters the exposition format reserves escaped. A
/// tool name arrives from the wire, so it is somebody else's string.
fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// Serves the counters, and nothing else, until the process ends.
///
/// One request, one answer, connection closed. A scraper reconnects every interval and
/// the saving from keeping a socket open is not worth a second state machine inside a
/// recorder. Any path but `/metrics` is a 404, and any method but GET is a 405, so a
/// misconfigured scraper is told what it did rather than left reading an empty body.
pub fn serve(
    addr: SocketAddr,
    metrics: Arc<Metrics>,
    version: String,
    shape: String,
) -> std::io::Result<(SocketAddr, std::thread::JoinHandle<()>)> {
    let listener = TcpListener::bind(addr)?;
    let bound = listener.local_addr()?;
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            // One slow client must not hold the endpoint shut for a scraper.
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(5)));
            answer(stream, &metrics, &version, &shape);
        }
    });
    Ok((bound, handle))
}

fn answer(mut stream: TcpStream, metrics: &Metrics, version: &str, shape: &str) {
    let mut line = String::new();
    if BufReader::new(&stream).read_line(&mut line).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();
    let path = path.split('?').next().unwrap_or(path);

    let (status, content_type, body) = match (method, path) {
        ("GET", "/metrics") => (
            "200 OK",
            "text/plain; version=0.0.4; charset=utf-8",
            metrics.render(version, shape),
        ),
        ("GET", "/") => (
            "200 OK",
            "text/plain; charset=utf-8",
            "The recorder's own counters are at /metrics.\n".to_string(),
        ),
        ("GET", _) => (
            "404 Not Found",
            "text/plain; charset=utf-8",
            "Only /metrics is served here.\n".to_string(),
        ),
        _ => (
            "405 Method Not Allowed",
            "text/plain; charset=utf-8",
            "This endpoint answers GET /metrics.\n".to_string(),
        ),
    };

    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn nothing_recorded_still_renders_a_readable_document() {
        let metrics = Metrics::new();
        let text = metrics.render("0.1.6", "tap");
        assert!(text.contains("provaneo_recorder_info{version=\"0.1.6\",shape=\"tap\"} 1"));
        assert!(text.contains("provaneo_receipts_written_total 0"));
        // Every metric carries its own HELP and TYPE, or a scraper shows a bare number
        // with no idea what it counts.
        for name in ["provaneo_receipts_written_total", "provaneo_actions_total"] {
            assert!(
                text.contains(&format!("# HELP {name} ")),
                "{name} has no help"
            );
            assert!(
                text.contains(&format!("# TYPE {name} ")),
                "{name} has no type"
            );
        }
    }

    #[test]
    fn actions_and_decisions_are_counted_by_label() {
        let metrics = Metrics::new();
        metrics.recorded("succeeded", Some("allow"));
        metrics.recorded("succeeded", Some("allow"));
        metrics.recorded("failed", Some("deny"));
        metrics.recorded("succeeded", None);
        let text = metrics.render("0.1.6", "gateway");
        assert!(text.contains("provaneo_actions_total{outcome=\"succeeded\"} 3"));
        assert!(text.contains("provaneo_actions_total{outcome=\"failed\"} 1"));
        assert!(text.contains("provaneo_decisions_total{decision=\"allow\"} 2"));
        assert!(text.contains("provaneo_decisions_total{decision=\"deny\"} 1"));
        assert!(text.contains("provaneo_receipts_written_total 4"));
    }

    #[test]
    fn a_label_from_the_wire_cannot_break_the_document() {
        let metrics = Metrics::new();
        metrics.recorded("a \"quoted\" outcome\nwith a newline", None);
        let text = metrics.render("0.1.6", "tap");
        assert!(text.contains(r#"outcome="a \"quoted\" outcome\nwith a newline""#));
        // One line per metric, still, which is the thing an unescaped newline breaks.
        let lines = text
            .lines()
            .filter(|l| l.starts_with("provaneo_actions_total"))
            .count();
        assert_eq!(lines, 1);
    }

    fn get(addr: SocketAddr, request: &str) -> String {
        let mut stream = TcpStream::connect(addr).expect("connects");
        write!(stream, "{request}\r\nHost: localhost\r\n\r\n").expect("writes");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("reads");
        answer
    }

    #[test]
    fn the_endpoint_serves_the_counters_and_refuses_everything_else() {
        let metrics = Metrics::new();
        metrics.recorded("succeeded", Some("not_evaluated"));
        let (addr, _handle) = serve(
            "127.0.0.1:0".parse().expect("address"),
            Arc::clone(&metrics),
            "0.1.6".into(),
            "tap".into(),
        )
        .expect("binds");

        let scraped = get(addr, "GET /metrics HTTP/1.1");
        assert!(scraped.starts_with("HTTP/1.1 200 OK"));
        assert!(scraped.contains("text/plain; version=0.0.4"));
        assert!(scraped.contains("provaneo_receipts_written_total 1"));

        // A scraper that asks for the wrong path is told so rather than shown nothing.
        assert!(get(addr, "GET /healthz HTTP/1.1").starts_with("HTTP/1.1 404"));
        assert!(get(addr, "POST /metrics HTTP/1.1").starts_with("HTTP/1.1 405"));
        // A query string is what a scraper appends, and it must not change the path.
        assert!(get(addr, "GET /metrics?collect=all HTTP/1.1").contains("provaneo_recorder_info"));
    }
}
