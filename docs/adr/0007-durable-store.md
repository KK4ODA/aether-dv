# ADR-0007: SQLite (WAL) durable store with append-only delivery journal

Status: Proposed (amended with Phase B evidence) · Date: 2026-10-29

## Decision
A single SQLite database per station profile. WAL mode; `synchronous=FULL` on queue and journal writes. Attachments are content-addressed files. Every delivery-state change is appended to `message_events`, which is the exportable traffic record. Schema migrations are versioned and forward-only, with an automatic backup before migrating.

## Rationale
Replaces the XML-folder + lock-file outbox (stale locks: DR#122; corrupt 0-byte forms: DR#76). Gives crash and power-loss recovery and queryable history.

## Validation
Power-cut simulation (kill -9 and fsync fault injection) shows no lost queued message and no duplicate transmission beyond the documented at-least-once semantics.

## Phase B amendment (2026-10-29)
The schema is drafted as `spec/storage/0001_initial.sql` (STRICT tables) and validated by `spec/storage/check_schema.py` (20 checks pass). Notable additions:
- **The storage layer refuses `delivered` without end-to-end evidence**, via a trigger, so the "honest delivery" rule doesn't depend on application code alone.
- Messages with a traffic journal cannot be hard-deleted; retention works by export and archive.

Remaining before acceptance: the power-cut/kill -9 fault-injection test (Phase C, once the engine writes to it).

## Phase E amendment (2026-12-08)
The kill -9 half of the validation is done. The `fsync` half is out of scope (owner decision, 2026-12-08).
- **Restart recovery.** At start the engine marks unfinished transfers failed, resends queued chat lines under one hour old (older ones fail) and moves messages left `queued` or `sending` through `failed` back to `sending`. The receiver drops the second copy by message id, so a resend stays within at-least-once delivery. `crates/aetherdv/tests/recovery.rs` checks each case and the journal order `draft, queued, sending, failed, queued, sending, handed_off`.
- **Kill -9 soak.** `aetherdv-soak` runs two engines and the ratflector as real processes, kills them with SIGKILL at random and breaks or stalls the link between them. A 10-minute run (seed 7) made 14 kills and 12 link faults over 120 accepted items. No item was lost or stuck, no message arrived twice, and `PRAGMA integrity_check` returned `ok` for both stores.
- **Out of scope.** Power cuts and failed `fsync` calls are not injected. Protection against them rests on `synchronous=FULL` and on the engine acting on a row only after its commit returns; it is argued, not tested.

A 6-hour soak (2026-12-08) ran without a failure for 30 minutes, then its cloud container was stopped before the final audit. The owner closed the soak for now (2026-12-09). Status stays Proposed until a 6-hour soak (Phase E exit) passes.
