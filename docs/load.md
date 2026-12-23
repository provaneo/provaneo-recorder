# What it costs to run

Measured on this repository's own load generator, on four cores of an Intel Xeon at
2.10 GHz, with the recorder taking MCP traffic through the tap shape and the shipper
delivering to a local collector at the same time.

```
node examples/load.mjs target/release/provaneo-recorder recorder.toml 1000 300
```

## A thousand actions a minute, for five minutes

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

## A flood, to find the edge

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
recording stops and traffic keeps flowing untouched. Either way the hot path never blocks,
because recording an action must never slow it down.

An earlier version used an unbounded queue and reached 77 MB under the same flood. That is
the fault this measurement existed to find.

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
transparency log: the anchor is what makes a missing tail visible from outside.
