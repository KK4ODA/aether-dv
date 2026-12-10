# 08 — Risk Register and Milestone Roadmap

## 1. Risk register

Likelihood and impact use H/M/L.

| ID | Risk | L | I | Mitigation | Early signal / test |
|---|---|---|---|---|---|
| R1 | Icom radio behaviour around DV data (flow control, buffering, banned bytes, key-up) differs per model and firmware and is undocumented | H | H | Data-driven hardware profiles; HW-2/3/4 per radio; never hard-code | HW tests disagree with profile defaults |
| R2 | Programmatic Fast Data control (documented CI-V `22 03` / `1A 05 xxxx`) proves unusable in practice: no concurrent CI-V channel on some models/cables, flash wear, glitches when toggled, Kenwood has none | M | M | ADR-0005: CI-V control only on verified profiles, between transfers; manual guided steps otherwise | HW tests of toggle timing and behaviour |
| R19 | Switching the local radio to FD makes it unreadable to slow-only stations on a shared net | H | M | Default Slow on mixed nets; Auto only point-to-point toward proven peers; visible indicator | Field trials |
| R20 | Path elements (MMDVM hotspots/repeaters on 2025-02…2026-01 builds, transcoding reflectors) corrupt Fast Data | H | M | Path-evidence model (proven/disproven, aging); fall back to slow | HW-8 via hotspot/repeater |
| R21 | Kenwood TH-D74/D75 reportedly cannot transmit slow data, so mixed Icom/Kenwood groups need FD | M | M | Profile flag; mode policy treats Kenwood peers as FD-only | Test with a TH-D75 owner (macrats author) |
| R3 | Fast Data real-world goodput is far below 3480 bps (overhead, radio pacing, loss without FEC) | M | M | Measure first (Phase D); tune ModeProfile; don't promise ratios | HW-5, HW-7 results |
| R4 | Remote fast-capability cannot be known, so data is sent that the peer can't decode | H | H | Evidence states (unknown/declared/proven); warnings; slow default toward unknown peers | HW-8 matrix |
| R5 | Legacy receivers mis-handle Layer-1 optimisations (large windows, uncompressed control frames, no warm-up) | M | H | ADR-0003 gate: interop test per optimisation; per-peer clamp | Interop suite failures |
| R6 | Mixed 0.3.x / 0.4.x nets behave differently (flow control; DR#262) | L | L | **Owner decision D4: 0.4.x only**; 0.3.x best-effort, no test gate | Field reports |
| R7 | Ratflector loops or amplification caused by Aether bridges or by mixed server meshes (simulated: legacy triangle = 1000× amplification in 60 s; mitigated by per-link windows, RF links ≥30 s) | M | H | Cross-link duplicate suppression, hop limits, rate limits, loop simulation suite | Loop-suite frame counts |
| R8 | Dedup heuristics drop legitimate legacy repeats | M | M | Cross-link-only rule (`04` §5.2); per-link TTL tuning; metrics | Simulated "ok ok" test |
| R9 | No access to enough real radios for validation | H | H | Recruit beta testers with specific models early; publish a hardware-test kit (procedures + capture tool) | Phase C staffing |
| R10 | Regulatory: auto-TX data, unattended bridges, identification, third-party traffic differ by country | M | H | Per-jurisdiction notes; control-operator settings; beacon defaults off; ID via radio MYCALL | Pre-release review |
| R11 | Rust/Tauri contributor pool too small for a hobby project | M | M | Small crate set; language-neutral spec; generous docs; UI in mainstream TS | Contributor count after the first public release |
| R12 | WebKitGTK / Linux packaging variance breaks UI on some distros | M | M | AppImage with tested baseline; deb/rpm for current LTS only; the headless engine still works | CI matrix |
| R13 | Serial-port reliability on Windows (port wedging after write timeout, DR#148) | M | H | No write timeouts on the hot path; reopen strategy; USB stable-id tracking | HW-9 on Windows |
| R14 | Scope creep (Winlink, APRS, email, maps) dilutes core reliability | H | M | Phase gates; deferred list in `01`; "stability over features" principle | Roadmap reviews |
| R15 | Public ratflector ecosystem is small or partly dead (ref.d-rats.com gone, DR#295) | M | M | Ship `aetherdv-rfd` early as an easy-to-deploy server; keep legacy compatibility | Connection telemetry (local) |
| R16 | The D-RATS community perceives a competing fork | L | M | Engage upstream: share the spec, test vectors and hardware findings; credit sources | Upstream response |
| R17 | Assumed JARL/Icom facts (e.g. Fast Data framing) prove wrong | M | M | Phase A marks every claim with its evidence level; hardware tests before reliance | — |
| R18 | Licensing contamination (GPL-2.0-only code, API keys) | L | H | ADR-0008; CI licence scan | CI |
| R22 | Legacy ARQ wrap and stale-ACK defects (P19/P20) make large transfers to D-RATS stations fail on one side only | M | M | Block sizing ≤256 blocks; RTO discipline; `wrapWarning` in UI; receiver diagnostics; reproduce against real D-RATS in Phase C | Interop test (arq-model-findings reproduction plan) |

## 2. Milestone roadmap with acceptance criteria

Each phase ends with a review. **A phase is not complete until every criterion holds at the stated validation level.**

### Phase A — Technical investigation (this deliverable)
- A1 Feature inventory with source references ✔ (`01`)
- A2 DDT2 wire analysis with defects, golden vectors matched to upstream ✔ (`02`)
- A3 Ratflector analysis ✔ (`04`)
- A4 Radio capability matrix and Fast Data assessment, every claim tagged by evidence level (`03`)
- A5 Risks, licensing ✔ (`08`, `09`)
- **Exit:** owner review of the open questions in `README.md` §5.

### Phase B — Architecture (2–4 weeks of design work)

**Status 2026-12-08:** done. B1–B3 and B5 were done on 2026-10-29 (details: `phase-b/README.md`). B4 is closed: the mockups were never formally accepted, and the working UI built from them has replaced them, shipped in 0.2.x and 0.3.x and used on air by the owner.
- B1 ADRs 0001–0008 accepted or amended.
- B2 Formal state machines (TLA+ or model-based test specs) for legacy ARQ, the scheduler, the ratflector client and message delivery, with legacy defects P1–P18 encoded as negative cases.
- B3 API schema v0 (engine ↔ UI) and storage schema v0.
- B4 Hi-fi mockups of Chat, Message, Connections and Transfers using the tokens; accessibility review.
- B5 Tooling spikes (ADR-0001 validation): serial loopback + replug on 3 OSes; Tauri packaging of an empty shell for all targets in CI.
- **Exit:** spikes pass; the owner accepts the mockups.

### Phase C — Minimal interoperable prototype
Scope is deliberately small: engine, codec, serial adapter, ratflector client, CLI/TUI or minimal UI, durable chat/message store, diagnostics.
- C1 **Interop (I)**: Aether ⇄ D-RATS 0.4.2 chat, ping, status, ICS-213 form, and a 10 KB file in both directions, via PTY and via a legacy ratflector. 100 % of 50 scripted exchanges.
- C2 **Ratflector (I)**: reconnect with back-off after server restart and after a NAT-style half-open, detected within 2× the keepalive interval. No message loss for queued items.
- C3 **Hardware (H)**: HW-0…HW-7 on the **IC-9700 and ID-52 PLUS** in **DV slow** mode, with results published as a hardware profile.
- C4 **Over the air (A)**: one chat + form + 10 KB file between Aether and D-RATS over a real simplex path.
- C5 **Diagnostics**: `.aecap` capture of every test, replayable in the simulator; support-bundle export.
- C6 **Baseline measurements**: D-RATS defaults vs Aether Layer-0 (identical parameters) on the same rig. This is the reference for all later claims.
- **Exit:** C1–C6 at the stated levels.

**Status 2026-10-29 (branch `phase-c`):** everything that can be built and tested without D-RATS or radios is done at Simulated/Interoperability level:
- the engine
- legacy chat, ping, version, file and form transfer, ICS-213 and positions
- ratflector client and server
- capture and support bundle (C5)
- `aetherdv-bench` for C1/C6
- a minimal UI

C1 and C3–C4 need a D-RATS station and the owner's radios, and C6 needs the hardware. Procedures: `phase-c/README.md`. Phase D groundwork (CI-V Fast Data check, read and guarded set) is in place, at Simulated level.

**Status 2026-12-08:**
- C3 is done for the IC-9700 and ID-52 PLUS in slow mode, on simplex (bench Tests 1 to 5, 3 to 6 November; `bench-results.md`).
- C4 is done between two Aether DV stations over the air, on simplex and through the WX4GPB C and W4DOC C repeaters (0.3.7 to 0.3.17). It has **not** been run with a D-RATS station.
- C1 over a ratflector is done: on 2026-12-09, 250 of 250 scripted exchanges (ping, version, 1 KB and 10 KB files, ICS-213) passed against D-RATS (commit d0e7a39) through `d-rats_repeater.py`, plus chat and status by hand. The PTY path is still open. C6 is still open.
- C2 has not been tried against a public ratflector or real NAT timeouts. The soak runner (Phase E) now exercises dropped and stalled ratflector connections in simulation.

### Phase D — DV Fast Data
- D1 Hardware profiles for the **IC-9700 and ID-52 PLUS** in Fast mode, plus the **TM-D750** (capability determined by test), with HW-2…HW-5 in fast mode.
- D2 HW-8 compatibility matrix published.
- D3 End-to-end fast messaging and file transfer Aether ⇄ Aether (A level) and Aether ⇄ D-RATS on fast-configured radios (A level).
- D4 Performance report: goodput and latency for all workloads in `07` §4, slow vs fast, D-RATS vs Aether Layer-1, with N ≥ 10.
- D5 Mode policy (ADR-0005) implemented; fallback behaviour demonstrated when a peer is slow-only.
- **Exit:** a report with hypotheses H1–H3 confirmed or refuted; mode UX validated with ≥3 operators.

**Status 2026-12-08:**
- D1, partly: Fast Data works both ways between the IC-9700 and the TM-D750, on simplex and through WX4GPB C and W4DOC C (test F1, 6 December; 0.3.11 to 0.3.17). The TM-D750 sends and receives data only as Fast Data. The ID-52 PLUS has not been tested in Fast mode.
- Open fault: through W4DOC C, the TM-D750 sometimes holds or loses its later overs of a multi-over send (0.3.15, 0.3.17). A test with `piece_gap_ms = 6000` on the D750 only (2026-12-10) lost the IC-9700's receipts to the D750's second overs and showed nothing about the fault. Next test: `piece_gap_ms = 6000` on both stations (0.3.27 or later), then `piece_bytes = 400`.
- D2 (HW-8 matrix), D3 with D-RATS, D4 (performance report, N ≥ 10) and the exit criteria are not started. D5 is not implemented: the data mode is set per port, not chosen per peer as ADR-0005 describes.

### Phase E — Enhanced transport and full UI
- E1 Layer-1 optimisations individually gated (ADR-0003), each with a measured gain ≥10 % or dropped.
- E2 ALP v1 (receipts, resumable content-addressed transfers, SACK) **only for features whose need is shown by Phase C/D data**.
- E3 Full UI: messaging, forms (**ICS-213** for the first release; others after), transfers, map with offline tiles, connections, diagnostics; screen-reader pass.
- E4 Crash tests pass (ADR-0007). Power-loss injection is out of scope (owner decision, 2026-12-08).
- **Exit:** a 6-hour soak test with fault injection (cut from 72 hours by owner decision, 2026-12-08), with no lost queued messages and no stuck transfers.

**Status 2026-12-08:**
- E3, partly: messaging, ICS-213, transfers, connections, diagnostics, a position view, the map with offline maps (0.3.20) and ratflector setup (0.3.21) are built. The screen-reader pass is not done.
- E4, partly: after a crash the engine now fails unfinished transfers, resends queued chat lines under an hour old and resends messages left queued or sending (`docs/soak-tests.md`). The restart test in `crates/aetherdv/tests/recovery.rs` covers each case. A 10-minute soak with 14 SIGKILLs (engines and server) and 12 link faults passed: 120 accepted items, none lost or stuck, no message received twice, and `PRAGMA integrity_check` clean on both stores. Power cuts and `fsync` failures are out of scope and are not injected.
- Exit soak, not finished: a 6-hour run (seed 20261208) ran without a failure for 30 minutes (369 items accepted, 7 kills, 18 link faults) until its cloud container was stopped, before the final audit. The owner closed the soak for now (2026-12-09); the 6-hour run is left for a machine that stays up.
- E1 and E2 are not started; they wait on D4 data.

**Status 2026-12-09 (emcomm features, ahead of the Phase E order at the owner's request):**
- Message and file receipts (ADR-0012), the part of E2 the owner asked for: an Aether DV station that stores an ICS-213 message or a file says so in one short frame (chat session types 0x42 and 0x43). Simulated; not yet on the bench or on air.
- Store-and-forward relays, step R5 and part of R7 of design note 13 (§2.4): sender-written source routes, relay limits on radio ports, receipts through the relays. Simulated.
- An ICS-309 Communications Log, part of E3. Simulated.
- The hardware checks for all three are in `docs/bench-tests-emcomm.md`.

**Status 2026-12-09 (profiles and ports, design note 14, at the owner's request):**
- Profiles in the app (**Station**), with ratflectors kept in the profile. Part of E3. Simulated.
- Packet ports (KISS and AGWPE), the analog FM mode of design note 11 without Bluetooth LE. Simulated.
- RPMI ports for HF and FM data modems (VARA HF and FM, Mercury, Data2G, Aether HF), and MT63 text ports with flmsg's ICS-213, through fldigi or RPMI. Simulated.
- The hardware checks are in `docs/bench-tests-ports.md`.

### Phase F — Ratflector server and release
- F1 `aetherdv-rfd`: legacy-compatible (I against D-RATS 0.4.2 clients); loop suite passes; 200 simulated clients on a Raspberry Pi 4 at <30 % CPU; graceful restart.
- F2 Packaging: MSI, DMG (signed and notarised), AppImage + deb + rpm, arm64/armv7 server builds; reproducible builds; signed update notifications; config and DB migrations tested across versions.
- F3 Docs: operator guide, radio setup guides per profile, server admin guide, protocol spec (CC-BY).
- F4 Validation matrix published in the README from `validation.yaml`.

## 3. Deferred (explicitly out of scope until after the first release)
Winlink/Pat integration, APRS-IS gateway, email gateway, KISS/AGWPE TNCs, socket forwarding, QST RSS/CAP/weather, form designer, mobile clients, MMDVM/Icom terminal-mode frame-level adapters (research track; see `03`).
