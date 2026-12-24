# What it costs to run

Two shapes are measured here, separately, because they cost different things. **The first
three tables are the tap**, taking MCP traffic through a pipe. **The last two are the
gateway**, taking A2A traffic over HTTP. Every table says which shape it measures, and a
figure from one must never be quoted as the other's.

Both were measured the same way: the same traffic twice, once straight to the server or
agent and once through the recorder, with the difference between the two distributions
taken as what the recorder added. A figure taken any other way is a figure about the
machine.

All of it on four cores of an Intel Xeon at 2.10 GHz.

## The tap

Measured on this repository's own load generator, with the recorder taking MCP traffic
through the tap shape and the shipper delivering to a local collector at the same time.

```
node examples/load.mjs target/release/provaneo-recorder recorder.toml 1000 300
```

### Tap: a thousand actions a minute, for five minutes

| | |
| --- | --- |
| Calls | 5,001 at 1,000 a minute |
| Added round trip | median 0.85 ms, p95 1.05 ms, p99 1.25 ms, slowest 6.70 ms |
| Recorder resident memory | 10.9 MB at the start, 11.0 MB at the end, 11.0 MB at its highest |
| Receipts written | 5,002, none dropped |
| Spool growth | 7.4 MB, about 1.5 KB a receipt |

Memory does not drift. The recorder holds the chain state, the key and one bounded queue,
and none of those grow with the number of actions recorded.

The shipper is a separate process and peaked at 13 MB while delivering all 5,002 receipts
in 51 batches.

### Tap: a flood, to find the edge

The same generator with no pause between calls reaches about 1,666 calls a second on this
machine, which is well past anything a single agent produces.

| | |
| --- | --- |
| Calls | 49,999 in 30 seconds |
| Added round trip | median 0.31 ms, p95 0.57 ms, p99 0.70 ms |
| Recorder resident memory | 19.4 MB at its highest |
| Observations that never reached the chain | 1 of 49,999 |

The writer signs, chains and appends each receipt in series, which is around 1,450 a
second here. Above that, the queue between the hot path and the writer fills.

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
| Handovers | 5,000 at 1,000 a minute, over 294 seconds |
| Straight to the agent | median 0.43 ms, p95 0.71 ms, p99 0.90 ms, slowest 8.68 ms |
| Through the recorder | median 1.22 ms, p95 1.56 ms, p99 2.04 ms, slowest 6.13 ms |
| Added round trip | median 0.79 ms, p95 0.85 ms, p99 1.15 ms |
| Recorder resident memory | 9 MB at its highest |
| Receipts written | 5,001, none dropped |
| Spool growth | 6.8 MB, about 1.4 KB a receipt |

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
| Tool calls | 4,000 at 1,000 a minute, over 235 seconds |
| Straight to the server | median 0.53 ms, p95 0.79 ms, p99 1.09 ms, slowest 2.97 ms |
| Through the recorder | median 1.11 ms, p95 1.58 ms, p99 1.80 ms, slowest 3.43 ms |
| Added round trip | median 0.58 ms, p95 0.79 ms, p99 0.71 ms |
| Recorder resident memory | 9 MB at its highest |
| Receipts written | 4,001, none dropped |
| Spool growth | 5.1 MB, about 1.3 KB a receipt |

So a tool call at a web address costs a little less than a handover at the same rate, and
its receipt is smaller, because it carries no task, no context and no referenced task.
One figure does not cover both.

Two differences from the tables above, stated because they bear on the comparison. The run
is 4,000 calls over four minutes rather than 5,000 over five, which is what fits in one go
on this machine; the rate is the same, and the rate is what the comparison rests on. And
the far end is a stand-in tool server, for the same reason the handover runs use a stand-in
agent: the figure is about the recorder, and a real server's own work would be most of what
was being timed. The added p99 again reads below the added p95, for the reason given under
the next table.

### Gateway: a thousand handovers a second

Twenty times the rate above. The added cost goes **down**, not up, for the same reason the
tap's flood figures look better than its steady ones: at a higher rate the work is more
tightly batched and the comparison's own baseline moves. It is the honest figure for that
rate and it is not a better figure about the product, so quote it with its rate attached
or not at all.

| | |
| --- | --- |
| Handovers | 20,000 at 1,000 a second, over 20 seconds |
| Straight to the agent | median 0.16 ms, p95 0.35 ms, p99 0.79 ms, slowest 14.69 ms |
| Through the recorder | median 0.55 ms, p95 0.91 ms, p99 1.25 ms, slowest 6.25 ms |
| Added round trip | median 0.39 ms, p95 0.56 ms, p99 0.46 ms |
| Recorder resident memory | 9 MB at its highest |
| Receipts written | 20,001, none dropped |

The added p99 reads lower than the added p95 because these are differences between two
distributions' percentiles, not percentiles of a difference. Both are reported rather than
the flattering one alone.

**Past that rate the writer is the limit, and it says so.** Fired without any pacing, the
generator queued all 50,000 calls at once: every one was forwarded and answered, memory
peaked at 25 MB, and 11,917 observations became receipts while 38,084 never reached the
chain. The recorder printed exactly that, naming anchoring as the thing that would close
the gap. The round-trip figures from that run are not quoted anywhere, because they
measure the generator's own backlog rather than the recorder.

## What to size

**Memory.** Tens of megabytes, not hundreds. Both processes together stayed under 35 MB at
every rate tested.

**Disk.** About 1.5 KB a receipt. A thousand actions a minute is roughly 2 MB an hour, so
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
