# What it costs to run

Two shapes are measured here, separately, because they cost different things. **The first
two tables are the tap**, taking MCP traffic through a pipe. **The last three are the
gateway**, taking A2A traffic and tool calls over HTTP. Every table says which shape it
measures, and a figure from one must never be quoted as the other's.

Both were measured the same way: the same traffic twice, once straight to the server or
agent and once through the recorder, with the difference between the two distributions
taken as what the recorder added. A figure taken any other way is a figure about the
machine, so every table gives the straight run beside the recorded one.

All of it taken on 28 December 2026, against the published 0.1.15 binary, on four cores of
an Intel Xeon at 2.10 GHz. Every table below is from that day and that version. A figure
without a date and a version behind it is not a measurement, and the earlier edition of
this document carried neither.

## The tap

Measured on this repository's own load generator, with the recorder taking MCP traffic
through the tap shape and the shipper delivering to a local collector at the same time.
The generator runs the traffic twice, straight to the tool server and then through the
recorder, and reports both alongside the difference.

```
node examples/load.mjs target/release/provaneo-recorder recorder.toml 1000 300
```

### Tap: a thousand actions a minute, for five minutes

| | |
| --- | --- |
| Calls | 5,001 at 1,000 a minute, each leg over 300 seconds |
| Straight to the server | median 0.46 ms, p95 0.62 ms, p99 0.75 ms, slowest 17.02 ms |
| Through the recorder | median 0.74 ms, p95 0.97 ms, p99 1.17 ms, slowest 3.49 ms |
| Added round trip | median 0.28 ms, p95 0.34 ms, p99 0.42 ms |
| Recorder resident memory | 6.8 MB at the start, 6.8 MB at the end, 6.8 MB at its highest |
| Receipts written | 5,002, none dropped |
| Spool growth | 6.6 MB, about 1.4 KB a receipt |

Memory does not drift. The recorder holds the chain state, the key and one bounded queue,
and none of those grow with the number of actions recorded.

The shipper is a separate process and peaked at 2.5 MB while delivering the receipts to
the stand-in collector as they were written.

The slowest straight call is slower than the slowest recorded one, which says what a
single worst case is worth: it is one reading out of five thousand, and on a shared
machine it belongs to whatever else the machine was doing. The percentiles are the figures
to use.

### Tap: a flood, to find the edge

The same generator with no pause between calls reaches about 9,900 calls a second on this
machine, which is far past anything a single agent produces.

| | |
| --- | --- |
| Calls | 297,729 in 30 seconds, each leg |
| Straight to the server | median 0.04 ms, p95 0.06 ms, p99 0.10 ms, slowest 6.49 ms |
| Through the recorder | median 0.09 ms, p95 0.16 ms, p99 0.33 ms, slowest 5.31 ms |
| Added round trip | median 0.05 ms, p95 0.10 ms, p99 0.23 ms |
| Recorder resident memory | 15.0 MB at its highest |
| Receipts written | 48,532, and 14,372 dropped at the spool's cap |
| Observations that never reached the chain | 234,826 of 297,729 |

Those added figures are smaller than the steady ones and they are not better news: at this
rate each call is a fraction of what it is at a thousand a minute, so the comparison's own
baseline has moved. Quote a figure with its rate attached or not at all.

The writer signs, chains and appends each receipt in series, which is around 1,600 a
second here. Above that, the queue between the hot path and the writer fills, and in this
run the spool reached its 64 MiB cap as well, which is the second limit the overflow
policy governs.

**What happens then is the point.** The queue is bounded, so a flood cannot be absorbed as
memory. When it is full the recorder follows the overflow policy you chose: with
`drop_newest` or `drop_oldest` the observation is dropped and counted, and with `stop`
recording stops, after which a tap goes on forwarding and a gateway or sidecar refuses
calls rather than let them past unrecorded. Either way the hot path never blocks,
because recording an action must never slow it down.

An earlier version used an unbounded queue and reached 77 MB under the same flood. That is
the fault this measurement existed to find.

## The gateway

Measured with the three-agent example's own generator, with the recorder in the gateway
shape in front of a stand-in agent. A2A over HTTP, real requests with a 256-character part
and a data part, no capture file.

```
COUNT=5000 RATE=17 examples/a2a-agents/measure.sh
```

### Gateway: a thousand handovers a minute, for five minutes

This is the row to compare against the tap's first table, because it is the same rate.

| | |
| --- | --- |
| Handovers | 5,000 at 1,000 a minute, each leg over 294 seconds |
| Straight to the agent | median 0.48 ms, p95 0.79 ms, p99 1.05 ms, slowest 7.82 ms |
| Through the recorder | median 1.21 ms, p95 1.58 ms, p99 1.88 ms, slowest 3.71 ms |
| Added round trip | median 0.73 ms, p95 0.79 ms, p99 0.82 ms |
| Recorder resident memory | 9 MB at its highest |
| Receipts written | 5,001, none dropped |
| Spool growth | 6.9 MB, about 1.4 KB a receipt |

A receipt for a handover is a little larger than one for a tool call, because it carries
the task, the context and any task it refers to.

### Gateway: a thousand tool calls a minute

The two tables above are handovers between agents. The same shape also records tool calls
made to a web address, and that is a different receipt and a different cost, so it is
measured rather than assumed to be covered. Same rate as the first table, same method:
the same traffic twice, once straight to the tool server and once through the recorder,
with the difference taken as what the recorder added. Harness, in this repository:
`COUNT=4000 RATE=17 examples/mcp-web-tools/measure.sh`.

| | |
| --- | --- |
| Tool calls | 4,000 at 1,000 a minute, each leg over 235 seconds |
| Straight to the server | median 0.57 ms, p95 0.88 ms, p99 1.15 ms, slowest 2.33 ms |
| Through the recorder | median 1.16 ms, p95 1.60 ms, p99 1.92 ms, slowest 5.56 ms |
| Added round trip | median 0.59 ms, p95 0.72 ms, p99 0.77 ms |
| Recorder resident memory | 9 MB at its highest |
| Receipts written | 4,001, none dropped |
| Spool growth | 5.2 MB, about 1.3 KB a receipt |

So a tool call at a web address costs a little less than a handover at the same rate, and
its receipt is smaller, because it carries no task, no context and no referenced task.
One figure does not cover both.

Two differences from the tables above, stated because they bear on the comparison. The run
is 4,000 calls over four minutes rather than 5,000 over five, which is what fits in one go
on this machine; the rate is the same, and the rate is what the comparison rests on. And
the far end is a stand-in tool server, for the same reason the handover runs use a stand-in
agent: the figure is about the recorder, and a real server's own work would be most of what
was being timed.

### Gateway: a thousand handovers a second

Twenty times the rate above. The added cost goes **down**, not up, for the same reason the
tap's flood figures look better than its steady ones: at a higher rate the work is more
tightly batched and the comparison's own baseline moves. It is the honest figure for that
rate and it is not a better figure about the product, so quote it with its rate attached
or not at all.

| | |
| --- | --- |
| Handovers | 20,000 at 1,000 a second, each leg over 20 seconds |
| Straight to the agent | median 0.16 ms, p95 0.34 ms, p99 0.65 ms, slowest 9.63 ms |
| Through the recorder | median 0.54 ms, p95 0.81 ms, p99 0.99 ms, slowest 2.88 ms |
| Added round trip | median 0.38 ms, p95 0.47 ms, p99 0.34 ms |
| Recorder resident memory | 9 MB at its highest |
| Receipts written | 20,001, none dropped |
| Spool growth | 28 MB, about 1.4 KB a receipt |

The added p99 reads lower than the added p95 because these are differences between two
distributions' percentiles, not percentiles of a difference. Both are reported rather than
the flattering one alone.

**Past that rate the writer is the limit, and it says so.** Fired without any pacing, the
generator queues every call at once: all of them are forwarded and answered, and the
recorder names in its own output how many observations never reached the chain, because
they hold no sequence number and the chain cannot show them. The round-trip figures from a
run like that are not quoted anywhere, because they measure the generator's own backlog
rather than the recorder.

## What to size

**Memory.** Tens of megabytes, not hundreds. Both processes together stayed under 20 MB at
every rate tested.

**Disk.** About 1.4 KB a receipt. A thousand actions a minute is roughly 2 MB an hour, so
a day's unshipped traffic is around 50 MB. `spool.max_bytes` caps it and
`spool.overflow` says what happens at the cap.

**Nothing else.** No database, no network, and no control plane to be reachable.

## What a dropped observation means

A receipt dropped by the spool still spends its sequence number, so the chain has a
visible gap. An observation dropped at the queue never reached the chain at all, so it
holds no sequence number and the chain cannot show it. Both are counted and reported when
the session ends. The second case is one of the reasons the format anchors batches to a
witness: the anchor is what makes a missing tail visible from outside. A witness is not a
public transparency log, and [anchoring.md](anchoring.md) says exactly what it is and is
not.

## Anchoring

None of the figures above move when anchoring is switched on, and that is a matter of
where the command sits rather than of how fast it is. `provaneo-recorder anchor` is a
separate command. It reads the spool after the fact, sends a root and a range to the
witness, and writes its own files beside the spool. It is never between a call and its
answer, and the recording process does not know whether it has run. A tenant who turns
anchoring on and a tenant who leaves it off are running the same write path.

What the anchoring run itself costs is a different question, and it is not measured here.
It is a batch that hashes receipts already on disk and makes one request, so it is
bounded by the batch size rather than by the traffic, but a figure belongs in this
document with the same shape of table as the two above it, and there is no such figure.
