# Crash and soak tests

Two tests check that a station never loses queued work and never leaves a transfer stuck, whatever stops the engine (roadmap E4, and the Phase E exit criterion). Both are at Simulated level: real engine processes and a real ratflector, with no radios.

## Restart test (every build)

`crates/aetherdv/tests/recovery.rs` runs with `cargo test`. It leaves a database as a killed engine leaves it (a chat line queued but not handed to a radio, a chat line queued a day ago, a message in the middle of sending, a file transfer half done), starts the engine on it with a peer on the ratflector, and checks:

- the recent chat line is sent and arrives;
- the day-old chat line is marked failed, not sent;
- the message is sent again, handed off, and the peer has one copy;
- the transfer is marked failed at once, with its progress kept.

## What the engine does after a restart

| Left by the previous run | What happens |
|---|---|
| Chat line still queued, under an hour old | Sent, about 2 s after start (once the ports have opened) |
| Chat line still queued, older, on a port that no longer exists, or not a text line | Marked failed, with the reason |
| Message queued or being sent | Marked failed ("the engine stopped while the message was queued or being sent"), then sent again on the port it last used. The receiver keeps one copy per message id |
| Transfer not finished, either direction | Marked failed ("interrupted: the engine stopped during the transfer"). Its block state was in memory, so it cannot resume; send the file again |

A chat line or message can go out twice if the engine stopped after the radio sent it but before the database recorded that. This is the at-least-once rule of ADR-0007.

## Soak runner

`aetherdv-soak` runs two engines and an `aetherdv-rfd` ratflector as separate processes. Each engine reaches the ratflector through a proxy inside the runner, which drops connections and stalls them (forwarding nothing in either direction, without closing, as a NAT does when it forgets a mapping). Throughout the run the two engines send each other chat lines (60 %), ICS-213 messages (25 %) and files of 0.5 to 20 KB (15 %), one every 1.5 to 8 s. Every item is recorded in `ledger.jsonl` when the engine's API accepts it.

At random times (exponential, mean `--kill-mean-s`) the runner kills an engine (45 % each) or the ratflector (10 %) with SIGKILL and starts it again 1 to 10 s later. Link faults come at mean `--fault-mean-s`: 60 % drops, 40 % stalls of 20 to 150 s.

When the time is up, kills, faults and traffic stop, everything is started, and the stations settle for `--settle-s` (default 600 s, longer than the slowest transfer timeout). Then both databases are audited. The run **fails** if:

- an item the API accepted is missing from the sender's database;
- at either station, a chat line is still queued, a message still queued or sending, or a transfer unfinished;
- a message the sender shows as handed off is not in the receiver's inbox, or is there twice;
- a file the sender shows as done has no finished copy at the receiver;
- an engine or the ratflector exited without being killed;
- a database fails SQLite's `PRAGMA integrity_check`.

Failed chat lines, messages and files are counted but are not failures: a killed peer or a stalled link makes a send fail, and the sender says so.

### Running it

Build the binaries, then run the runner from the build folder, so it finds `aetherdv` and `aetherdv-rfd` beside itself (or pass `--bin`):

```bash
cargo build --release -p aetherdv -p aether-rfd --bins
```

```bash
target/release/aetherdv-soak --dir soak-6h --hours 6
```

Options: `--minutes M` instead of `--hours`; `--seed N` repeats a run's schedule of kills, faults and traffic; `--kill-mean-s` (default 180), `--fault-mean-s` (default 120), `--settle-s` (default 600).

The folder gets one subfolder per station (configuration, database, engine log), `rfd.log`, `ledger.jsonl` and `report.json`. The runner prints a progress line every 10 minutes and exits 0 on a pass, 1 on a failure.

### Power cuts

A SIGKILL stops the process; writes already handed to the operating system still reach the disk. A power cut can also lose writes the system had not yet written. The store uses SQLite in WAL mode with `synchronous=FULL`, so a commit returns only after it is on disk, and the engine acts on a row (sends it, answers the API) only after the commit. A power cut can therefore lose only work the engine had not yet acknowledged. The soak runner does not cut power or fail `fsync` calls; that would need a fault-injecting file system, which is not set up. Power-cut testing is out of scope (owner decision, 2026-12-08).
