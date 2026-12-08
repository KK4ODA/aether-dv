# 10 — D-STAR repeater operation: findings and proposed design

Date: 2026-10-30 · Status: **accepted design, implemented (simulation-validated, not yet on air); see §10** · Decision record: [ADR-0009](adr/0009-repeater-path-scope-and-channel-sense.md) (Accepted)

Evidence tags are the ones used in `03`:
- **[SRC]** read in source (repo@commit:file:line)
- **[DOC]** manufacturer or JARL documentation
- **[COMM]** community report
- **[MODEL]** estimate
- **[UNK]** unknown, needs hardware or on-air validation

Sources read for this document:
- ircDDBGateway `f5ab9f7`
- MMDVMHost `9384d68` (2026-10-18)
- D-Rats `d0e7a39`
- drats2 and macrats (local clones)
- Icom *IC-9700 CI-V Reference Guide* (rigpix `ic9700_civ_v2.pdf`)
- JARL *Digitalization Technology Standard for Amateur Radio* STD6.0, English edition (jarl.org `STD6_0_E.pdf`)
- Icom RP2 repeater-system instruction manual, English (Icom France)

Nothing here has been tested through a real repeater.

## 0. Summary

Repeater use will be the common case, and Aether DV already works through a repeater in the same way D-RATS does: it writes bytes to the radio, and the radio's own UR/R1/R2 settings decide where they go. Neither program knows or checks those settings. Three gaps follow from that:

1. **Scope is invisible.** Whether data stays on the repeater or goes out to every repeater on a linked reflector is decided by one radio field: R2 (RPT2) set to the gateway. Nothing in Aether DV or D-RATS shows it, checks it or limits it.
2. **Voice is invisible.** We treat the channel as busy only when *data* bytes come out of the radio. A voice QSO produces no data bytes, so Aether DV can key up in the middle of one. D-RATS has the same flaw.
3. **Timing is simplex timing.** The scheduler has no idea of repeater acknowledgements, voice break-in gaps, time-out timers or how much of the repeater's time we are using.

The proposal adds one model with three parts, all inside the existing crates and state machines:
- **Path and scope.** Each radio port declares how it reaches others: direct, through a repeater, or through a repeater onto its linked reflector. Scope is a property of the port, not of each message.
- **Route guard.** Before transmitting, the engine checks that the radio's actual UR/R1/R2 match the declared scope. It reads them over CI-V where that is documented, and otherwise asks the operator to confirm once per session. A mismatch holds the queue; it does not transmit and warn.
- **Channel sense and courtesy.** The scheduler takes busy and clear events from several sources:
  - data bytes (all radios)
  - CI-V DV RX status, which includes "receiving a voice call" (documented for the IC-9700)
  - squelch status

  It yields to voice with a break-in gap, caps the length of each over, and keeps a rolling air-time budget. ARQ timers pause while the channel is held by someone else.

No change to the DDT2 wire format is needed. Every timing change is sender-local, as ADR-0003 already allows, so D-RATS stations on the same repeater interoperate unchanged.

## 1. How data reaches a D-STAR repeater

### 1.1 The radio decides the route

- The data port carries only payload. The radio wraps it in an RF header built from its current MY/UR/R1/R2 settings and keys up ("DV Data TX: Auto") [DOC: Icom manuals, `03` §2]. The header the radio builds in DR mode is **[UNK]** until HW-R1.
- D-RATS never sets or reads those fields. A grep of D-Rats `d0e7a39` and drats2 finds no RPT1/RPT2/URCALL handling. Their "repeater" is the TCP ratflector [SRC].
- macrats talks to an MMDVM modem directly. It builds its own header with UR `CQCQCQ` and RPT1/RPT2 blank (`MMDVMProtocol.swift:211-227`), so it works direct only [SRC].

### 1.2 What a repeater does with the header

**MMDVMHost** (`DStarControl.cpp`) [SRC]:

| Header field | Effect |
|---|---|
| Repeater flag not set (radio in simplex) | Rejected: "non repeater RF header" (`:243`) |
| R1 ≠ this repeater's call + module | Rejected: "wrong repeater" (`:251`) |
| `SelfOnly`, black/white lists | Can reject the caller (`:258-269`) |
| R2 = gateway call (`xxxxxx G`) | Repeated on RF **and** sent to the gateway (`m_net`, `:272`, `:308-315`) |
| R2 anything else (blank, or the repeater's own call) | Repeated on RF only; never sent to the network |

After each RF over, if `AckReply=1` (default), the repeater waits `AckTime` (default 750 ms), then transmits an acknowledgement:
- a header addressed to the caller
- 19 slow-data frames of text, then EOT, about 0.5 s in all (`sendAck`, `:1218-1300`; ini `[D-Star] AckTime=750`)

The ack text includes BER, and the **name of the linked reflector** when linked. A new RF header cancels a pending ack (`m_ackTimer.stop()`, `:278`). `Timeout=180` cuts an RF over at 180 s. Multi-mode repeaters stay in D-STAR mode for `RFModeHang=10` s after activity, and ignore D-STAR while busy in another mode.

**ircDDBGateway** (`RepeaterHandler.cpp`) [SRC]. Applies only to traffic the repeater hands it, which for MMDVMHost means R2 = gateway:

| Condition | Effect |
|---|---|
| Any header | Copied to **incoming links**, CCS, the APRS writer and the D-RATS bridge before any routing decision (`:592` "Incoming links get everything"). Incoming links are dongles and repeaters that linked *to* this one. |
| R2 blank or the repeater's own call | Local; stops (`:644` "Reject silly RPT2 values") |
| R2 another local module | Cross-band to that module (`:648`) |
| UR `CQCQ…` | Sent to the **outgoing link**, the reflector this repeater is linked to (`:672`) |
| UR ends in `L` / `U` | **Link / unlink command** (`reflectorCommandHandler`, `:2060-2078`) |
| UR starts with `/` | Route to a repeater (`:1942`) |
| UR is another call sign | Call-sign routing via ircDDB to wherever that station was last heard |
| UR `       E` / `I` / `V` | Echo, info and version services |

**Icom controllers** (ID-RP2C with ID-RP2000V/ID-RP4000V/ID-RP2V modules; RS-RP3C or ircDDBGateway as gateway). Researched 2026-10-30 in §1.5; summary:
- Routing follows the JARL standard: the controller compares RPT1 and RPT2. RPT2 = the repeater itself (or blank, which is what an Icom radio's DR "Local CQ" sends) stays local. RPT2 = another module at the site is routed to that module. RPT2 = `…G` goes to the gateway [DOC: JARL STD6.0 §2.2-2.4, §4.2.1; DOC: ID-51PLUS2 manual].
- Local traffic reaches ircDDBGateway only as a short "heard" notice (user and repeater call), so not the gateway's incoming links or its D-RATS bridge [SRC: `IcomRepeaterProtocolHandler.cpp:247-258`, `RepeaterHandler.cpp:1035-1048`; inferred from the handler].
- No acknowledgement after each over: replies are sent only when the controller cannot relay [DOC: JARL STD6.0 §4.2.2].

### 1.3 What this means for containment

| Scope | Radio setting | Who receives it | Enforceable by us? |
|---|---|---|---|
| **Direct** | Simplex, R1/R2 blank | Stations in RF range of us | Yes. A repeater rejects non-repeater headers [SRC: MMDVMHost]. |
| **This repeater** | R1 = repeater + module, R2 blank or = R1 (not `G`), UR `CQCQCQ` | Everyone in range of the repeater | **Yes for MMDVMHost repeaters** [SRC]. **Yes for Icom controllers** per the JARL routing rules [DOC], with local traffic reaching the gateway only as a "heard" notice [SRC, inferred]. On MMDVMHost/ircDDBGateway stacks a sysop's D-RATS bridge or incoming links could still add listeners only for gateway traffic. |
| **Linked reflector** | R2 = `xxxxxx G`, UR `CQCQCQ` | Everyone on every repeater, hotspot and dongle connected to whatever the repeater is linked to *at that moment* | We can only enforce that we *chose* this scope. The reach is set by the repeater's current link, which the sysop or any user can change at any time by voice command. It may be unlinked (local only) or linked to a module with dozens of repeaters. |
| **Routed** (future) | R2 = `G`, UR = station call | That station's last-heard repeater, plus our gateway's incoming links | Not proposed for v1 |

Two hazards follow directly from the source:
- **Leftover UR commands.** If the operator last used the radio to link a reflector (UR `REF030CL`), every Aether DV transmission with R2 = `G` re-sends that link command. A leftover unlink (`       U`), echo (`       E`) or call sign does the same. The route guard must block any UR other than `CQCQCQ` when R2 = `G`.
- **Inbound traffic cannot be filtered.** In every scope we receive whatever the repeater transmits, including reflector traffic. Containment of *replies* is therefore ours to do. Aether DV currently answers broadcast pings and echo requests (rate-limited, 0–5 s and 0–10 s random delay; `station.rs:174-240`), so a broadcast ping from one station on a large reflector draws a reply from every Aether DV station on every linked repeater.

### 1.4 What the radio can tell us (Icom CI-V)

Read in the IC-9700 CI-V Reference Guide [DOC], pp. 19–20:

| Command | Meaning | Use |
|---|---|---|
| `1F 00` | MY call sign (8) + note (4), read/set | Check the radio's call sign matches the station call sign |
| `1F 01` | **DV TX call signs: UR, R1, R2** (8 chars each), read/set | Route guard: verify, and with permission set, the scope |
| `20 00 00/01/02` | Auto DV RX call sign output on/off; transceive output; read. Payload has header flag bytes (bit 3 "through repeater", bit 4 voice/data, plus the ack/control code in byte 2), caller, called, RXRPT1, RXRPT2. RXRPT1 is the **gateway call when the call came through the internet**. | Who is talking; detecting traffic that came from the network; seeing the repeater's ack to us |
| `20 01 …` | DV RX message (20 chars) + caller | Reading the MMDVMHost ack text: BER, linked reflector |
| `20 02 00/01/02` | **DV RX status**: bit 6 *receiving a digital voice call*, bit 4 *receiving a signal*, bit 1 *signal other than DV*, bit 0 *packet loss*. Can be pushed (transceive) or read. | Channel sense, including voice and other modes |
| `15 01` | Noise / S-meter squelch status | Simpler busy fallback |
| `00`, `01` (transceive) | Frequency / mode changed | Re-verify the route after a repeater change |

For the other models:
- The ID-52 family numbers its `22 xx` commands differently from the IC-9700 (`22 03` is Fast Data there), so none of the IC-9700 table carries over without the model's own guide. `1F`/`20` support on ID-52, ID-52 PLUS, ID-50, ID-5200, IC-705 and IC-905 is **[UNK]** until checked against each guide.
- On ID-52-family radios, USB is CI-V *or* DV Data, never both (`03` §2). Route checks and channel sense there need Bluetooth for one of the two.
- Kenwood TH-D74, TH-D75 and TM-D750 have no documented control path **[UNK]**.

### 1.5 Icom-controller repeaters (research 2026-10-30)

Many US D-STAR repeaters, probably including W4DOC and WX4GPB (to be confirmed with the trustees), use Icom's ID-RP2C controller. Sources:
- the JARL *Digitalization Technology Standard for Amateur Radio* (STD6.0, English edition), which Icom repeaters implement;
- Icom's RP2 repeater-system instruction manual;
- ircDDBGateway's Icom protocol handler, the gateway many Icom stacks run.

| Question | Finding | Evidence |
|---|---|---|
| What keeps traffic local? | The controller routes by comparing RPT1 and RPT2. The standard's local example sets RPT2 = RPT1. Icom's own DR mode "Local CQ" sets RPT2 to "NOT USE" (blank), and operator guides report blank works locally. | [DOC: JARL §2.2, §4.2.1; DOC: ID-51PLUS2 manual; COMM: W8RNL guide] |
| Another module at the same site | RPT2 = another module (e.g. W4DOC C while on W4DOC B) is routed to that module's transmitter ("intra-zone"). The route guard's `cross_module` hold covers this. W4DOC is listed with modules on 1.2 GHz, 440 and 2 m. | [DOC: JARL §2.3; COMM: RepeaterBook] |
| Does local traffic reach the gateway? | Only as a "heard" notice (user and repeater call, protocol type `0x73 0x21`), used for last-heard reports. Headers and voice/data frames are exchanged only for gateway traffic, so local data doesn't reach incoming links or a D-RATS bridge. | [SRC: ircDDBGateway `IcomRepeaterProtocolHandler.cpp:247-258`, `RepeaterHandler.cpp:1035-1048`; the "only" is inferred] |
| Simplex header (repeater flag off) | The controller replies with the "cannot relay" flag. | [DOC: JARL §4.2.2 (2) a] |
| Relay permission | The controller checks a relay permission table and replies "cannot relay" if the station isn't allowed; the radio shows "RPT?". How US stacks configure it is unknown; local use is normally open. | [DOC: JARL §4.2.2 (2) b; COMM: RadioReference] |
| Acknowledgement after each over | None in the standard. Replies carry a flag only when relaying fails ("cannot relay", "no response"). The radio's own auto reply (`110`) is a separate, station-level feature. So the access check (§4.8) will report "no acknowledgement" on Icom repeaters even when all is well, and BER and link detection from the ack text aren't available there. | [DOC: JARL §4.1.1 flag table, §4.2.2] |
| Ack for gateway traffic | ircDDBGateway sends the controller a reply header for every gateway-routed over: MY = gateway, UR = caller, flag "relay unavailable". Whether the controller transmits it to the caller is unknown. | [SRC: `IcomRepeaterProtocolHandler.cpp:281-296`, `551-625`; UNK] |
| Gateway disabled | With gateway use switched off, the controller "automatically replies" with an un-connectable reply to gateway-bound traffic. | [DOC: RP2 system manual, "Use Gateway" setting] |
| Time-out timer | Not documented in the RP2 system manual or the standard. Aether DV's overs (8-12 s on repeaters) should be far below any plausible setting. | [UNK] |
| Fast Data | The ID-RP2000V/4000V modules handle the 4.8 kbps stream without an audio codec, so they probably pass Fast Data unchanged (unlike older MMDVMHost builds). Not confirmed. | [DOC: module descriptions; inferred; UNK] |
| Repeater latency | Not documented. | [UNK] |

**Effect on Aether DV.**
- The design holds. "This repeater only" is, if anything, tighter on an Icom stack than on MMDVMHost/ircDDBGateway stacks.
- The repeater tail assumption (1.5 s) is harmless there: there is simply no ack.
- The access check's "no acknowledgement" text names Icom controllers. A better test on these repeaters is a second station reporting what it received.
- Default R2 stays blank, matching Icom's Local CQ; R2 = R1 is accepted too.

**Questions for the trustees:**
1. Controller and gateway software.
2. Whether local relay is open to all call signs.
3. Modules per site and their usual reflector links.
4. Permission for an off-peak test.

## 2. D-RATS and its forks on repeaters

| Behaviour | D-RATS 0.3.x/0.4.x (`d_rats/transport.py`, `config_defaults.py`) | Assessment |
|---|---|---|
| Route / scope | None; whatever the radio is set to | Gap: accidental reflector-wide sends are easy, and invisible |
| Busy detection | None. `sniff_packets` off. | Gap: steps on voice and on other data |
| Access delay | `force_delay = -2`: one random 0.5–2 s wait before draining the queue (`send_frames`, `:335`) | Keep the idea: randomised access. Too short for repeater acks and voice turnarounds. |
| Warm-up frame | Optional type-254 frame of `\x01` × `warmup_length` when idle longer than `warmup_timeout`; off by default (`warmup_timeout = 0`) | Not needed on Icom (radio keys up and sends a header). Keep decoding it (we already drop src `!`). |
| Over length | `ddt_block_size 512` × `ddt_block_outlimit 4` with `pipelinexfers`, so about 2 KB, about 17–20 s per over on slow data [MODEL] | Too long for a shared repeater; no voice break-in for 20 s |
| Duty / courtesy | None. QSTs (scheduled beacons) **enabled by default** (`qsts_enabled True`). | Gap |
| Auto replies | Answers pings and RPC requests such as version | Gap on linked repeaters |
| Repeater-side bridge | ircDDBGateway `DRATSServer`. A sysop-enabled TCP port that receives the repeater's **local RF** `0x3X` slow data framed at `[EOB]`, and transmits TCP input as the repeater's call sign (MY `xxxxx`/`DATA`, UR `CQCQCQ`) [SRC]. Slow data only, no Fast Data. | Optional later port type ("repeater bridge") for a station at the repeater site |

Community experience is that D-RATS data "runs through the repeater with no further work on the repeater" [COMM: YRARC]. That matches the routing above: R2 local works anywhere, and R2 = `G` reaches the reflector.

**Conclusion.** There is nothing in D-RATS or its forks to match beyond the randomised access delay and the decision to leave framing to the radio. Everything in §0 is an improvement, and none of it changes what goes on the wire.

## 3. Audit of Aether DV today

| Area | Current state (file) | Gap |
|---|---|---|
| Port model | `[[port]] kind = "serial"` with `mode = slow/fast`, optional `[port.civ]` used only for Fast Data (`config.rs`) | No notion of path, repeater or scope |
| Scheduler | SM-2, sans-I/O (`aether-link/src/scheduler.rs`). Busy = data bytes from the radio (`on_rx`). Hold-off 1 s + 0–1 s jitter. Max over 25 s / 2400 B. All values placeholders. | Voice invisible. No break-in gap between our overs. No repeater ack tail. No duty budget. No operator hold. |
| Profiles | `ModeProfile::dv_slow_placeholder` / `dv_fast_placeholder` | One profile per mode; path not modelled |
| ARQ | `arq_config(path_kind)`: RTO 12 s on RF (`engine.rs:160`) | RTO keeps running while someone else holds the channel. A long voice QSO causes spurious retransmissions, then failure. |
| CI-V | `aether-civ`: frame codec + Fast Data commands; `aetherdv/src/civ.rs` one-shot read/set | No call-sign, RX status or squelch commands; no long-lived CI-V session |
| Auto replies | Broadcast ping/echo answered with rate limit and random delay (`station.rs`) | No scope awareness |
| UI | Port strip, Diagnostics, Radio Setup guides | No scope, route or channel state; no air-time estimate; no hold |

What already fits: the scheduler is sans-I/O with priority queues; ports never claim delivery; CI-V is opt-in with read-only default (`allow_set`); ADR-0005 already treats radio settings as operator-owned. The design below extends these rather than adding parallel paths.

## 4. Proposed design

### 4.1 Path and scope (configuration model)

Each radio port gets a `route` table (`[port.route]`; `[port.path]` in the first draft, renamed because `path` is already the serial device). Without one, the port behaves as **direct**, which is today's behaviour.

```toml
[[port]]
kind = "serial"
name = "IC-9700"
path = "/dev/serial/by-id/…-if01"   # existing
mode = "slow"

[port.route]
via = "repeater"            # direct | repeater
repeater = "W4DOC  B"       # R1: call sign padded to 7 + module
scope = "repeater"          # repeater | reflector   (only when via = repeater)
# Advanced, all optional; defaults come from the preset for via + scope
# holdoff_ms, jitter_ms, voice_gap_ms, min_gap_ms, max_over_ms,
# duty_percent, duty_window_s, piece_gap_ms, verify = "civ" | "operator"

[port.civ]                  # existing; now also used for route + channel sense
path = "/dev/serial/by-id/…-if00"
allow_set = false
```

- `scope` is a property of the port, chosen once and shown everywhere. A per-message scope would make the radio's route change under queued traffic, and the radio cannot change R2 between overs without CI-V writes.
- An operator who wants both scopes defines two ports on the same radio; only one may be active at a time. This is a later convenience, not v1.
- The gateway call sign is derived as `repeater[0..7] + "G"`.

### 4.2 Route guard (engine, pure decision function)

A pure function in `aetherdv/src/route.rs` maps (declared scope, observed UR/R1/R2 or none, how they were observed) to a verdict:

| Observed | Declared `repeater` | Declared `reflector` |
|---|---|---|
| R1 = repeater, R2 blank or ≠ `G`, UR `CQCQCQ` | **Allow** | **Hold**: "radio is set to this repeater only" |
| R1 = repeater, R2 = `G`, UR `CQCQCQ` | **Hold**: "radio would send to the linked reflector" | **Allow** |
| R2 = `G` and UR ≠ `CQCQCQ` | **Block**: link command, unlink, echo or call-sign route | **Block** (same) |
| R1 ≠ declared repeater | **Hold**: "radio is set for W4DOC C, port is for W4DOC B" | same |
| R1/R2 blank (simplex) | **Hold**: "radio is in simplex" | same |
| Not readable (no CI-V or unsupported) | **Allow after operator confirmation** for this session; shown as *not verified* | Same, plus the reflector confirmation in §4.6 |

Rules:
- *Hold* means the port queue stops and nothing is written to the radio. Queued items are not failed while held; they wait.
- The UI offers to fix the setting:
  - **Set radio for this scope** writes UR/R1/R2 via `1F 01`. Only offered with `allow_set = true` on a model where `1F 01` is documented and hardware-tested.
  - **Show me how** opens the Radio Setup guide for that model.
- **When to check:**
  - at port open
  - before the first over after any CI-V frequency/mode transceive event (a repeater change in DR mode changes frequency)
  - before any over if the last check is older than 60 s
- A CI-V read is about 30 bytes at 19200 baud, so it is cheap.
- Also checked: MY call sign (`1F 00`) against the station call sign. A mismatch is a warning, not a block; the operator may run a club call.

### 4.3 Channel sense (aether-link, sans-I/O)

A small aggregator in `aether-link/src/channel.rs` combines sources into one channel state, `Clear` or `Busy { kind: Data | Voice | Signal | OtherMode }`, with the time it started:

| Source | Radios | Gives |
|---|---|---|
| Data bytes from the DV Data port (existing `on_rx`) | All | Busy(Data) while bytes arrive, clear after `rx_quiet_ms` |
| CI-V `20 02` transceive (preferred) or polled every 250 ms | IC-9700 [DOC]; others [UNK] | Voice (bit 6), Signal (bit 4), OtherMode (bit 1) |
| CI-V `15 01` polled | IC-9700 [DOC]; others [UNK] | Signal |
| CI-V `20 00` RX call signs | IC-9700 [DOC] | Attribution: caller, UR, R1/R2. Flags network-originated traffic and our repeater ack. |

- The scheduler's `on_rx` becomes `on_channel(now, ChannelEvent)`; data bytes are one event source among several. This keeps the single-writer rule: the scheduler is still the only thing that decides when bytes go to the radio.
- The port reports which sources are live. The UI says "Busy detection: data only" when CI-V is absent, so the operator knows voice is not being sensed.
- Collisions: on a repeater every station hears the same output, so carrier sense works better than on simplex, where hidden terminals are common. Two stations can still key in the same instant. Randomised hold-off spreads them out and ARQ recovers.

### 4.4 Scheduler changes (SM-2 v2)

The state machine keeps its states and gains these rules. The preset values are starting points to be replaced by HW-R measurements, as the existing placeholders are.

| Rule | Direct (today) | Repeater preset | Reflector preset | Why |
|---|---|---|---|---|
| Hold-off after data ends | 1.0 s | 1.5 s | 2.0 s | Repeater latency and ack tail |
| Random jitter added | 0–1 s | 0–1.5 s | 0–2 s | Spread simultaneous replies |
| Assumed repeater tail without CI-V | 0 | 1.5 s | 1.5 s | MMDVMHost ack: 750 ms + about 0.5 s burst [SRC] |
| Gap after **voice** ends before non-control traffic | n/a | 10 s | 15 s | Voice turnarounds are 1–5 s; don't jump into a QSO |
| Minimum gap between our own overs | 0.3 s | 2.5 s | 4 s | Lets a voice user break in |
| Max over | 25 s | 12 s | 8 s | Courtesy; well under repeater and radio time-out timers (180 s MMDVMHost default) |
| Air-time budget (rolling window) | none | 25 % per 10 min | 10 % per 10 min | Not monopolising the repeater |
| File transfers | allowed | allowed | blocked unless confirmed (§4.6) | Reflector reach |
| Fast Data | per ADR-0005 | only toward peers proven Fast on this path | off; advanced override only | FD disrupts voice users (beeps, no audio) and is unproven through repeater and reflector paths [`03` §1, R20] |

- **Priorities:** Control and Chat bypass the air-time budget up to a small reserve (e.g. 2 % of the window), so ACKs and short chat never starve. Forms and Files are throttled first.
- **Voice yield:** while the channel is Busy(Voice), only ACKs for an in-progress transfer may go, and only after the voice gap. Everything else waits.
- **Operator hold:** a per-port *Pause sending* flag. Nothing is written while it is set, and the queue is preserved. This is the main tool when voice can't be sensed.
- **Budget exhausted:** state *Courtesy pause*, with the time it ends, shown in the strip and the Transfers view.

### 4.5 ARQ while the channel is held

`LegacySender` gets `pause(now)` / `resume(now)`. While the scheduler reports the channel held by others (busy, voice gap, courtesy pause, operator hold), RTO and window timers stop. This is local, so no protocol change is needed. Both ends hear the same repeater output, so both pause at the same times without coordinating.

Legacy D-RATS peers do not pause. A long voice QSO can still time out a transfer to a D-RATS station. The engine reports this honestly ("peer timed out while the channel was busy"), and the transfer can be resumed.

### 4.6 Containment safeguards (beyond the route guard)

- **Reflector scope is opt-in twice.** It is chosen in port setup with an explanation. It is then confirmed once per session on the first send, with the linked reflector named when known: "Data on this port goes to every repeater linked to REF001 C."
- **Link change detection.** Traffic arriving with RXRPT1 = gateway (`20 00`), or an MMDVMHost ack naming a reflector (`20 01`), records the current link. If the link changes while scope = reflector, the queue holds and asks again.
- **Files in reflector scope** need a confirmation showing size and estimated air time, for example: "about 3 min of air time on every linked repeater". A limit (default 8 KiB) applies above which it is refused.
- **Auto replies:**
  - Broadcast ping/echo replies are off in reflector scope.
  - In repeater scope they are off for requests that arrived via the gateway, when CI-V attribution shows that.
  - Directed requests (to our call) are still answered.
- **No automatic beacons** in any scope. Aether DV has none today; keep it that way unless a future beacon feature is limited to direct and repeater scopes.

### 4.7 Voice and data together

D-STAR lets the *same* transmitter carry voice and slow data together; two stations cannot transmit on one repeater at once. "Simultaneous voice and data" therefore means two things:

1. **Coexistence**: interleaving data between voice overs without stepping on them. §4.3–4.5 cover this.
2. **Data inside voice**: with the radio's DV Data TX set to **PTT**, bytes written to the port go out inside the operator's next voice transmission [DOC: Icom manuals].
   - Useful for chat lines and position reports.
   - Unsuitable for ARQ, because timing is in the operator's hands and the radio's buffer size is [UNK].
   - Proposed as a later per-port option, "Send with my voice", that only allows Chat and Position and shows "waiting for your next PTT".
   - Fast Data cannot be used with voice; voice PTT reverts to slow data [DOC: `03` §1].

Receiving data inside other stations' voice (D-PRS positions and similar) already works and is unaffected.

### 4.8 Repeater diagnostics

- **Repeater access check**: Diagnostics sends one short directed frame to our own call (no one else replies), then reports:
  - whether the repeater acked (MMDVMHost, via `20 00`/`20 01`)
  - BER from the ack text
  - the linked reflector, if any
  - the time from end of over to ack

  This separates "repeater didn't hear me" (wrong R1, offset, tone, range) from "no station answered". Without CI-V it is shown as unavailable rather than guessed.
- **Path record per port:** last verified route, last known link, busy sources available, and measured repeater latency. This feeds the support bundle.

### 4.9 Where the code goes

| Crate / module | Change |
|---|---|
| `aether-civ` | `dstar` module: encode/decode `1F 00`, `1F 01`, `20 00`, `20 01`, `20 02`, `15 01`; per-model capability flags (`Documented` / `Unverified` / `None`) |
| `aether-link::channel` | New: channel-state aggregator (sans-I/O) |
| `aether-link::scheduler` | `on_channel`, voice gap, min gap, air-time budget, hold; profile = mode × path preset |
| `aether-link::legacy_arq` | `pause` / `resume` |
| `aetherdv::route` | New: route-guard decision function + tests |
| `aetherdv::civ` | From one-shot reads to a long-lived CI-V session task per radio (poll + transceive), emitting `RadioState` events to its port |
| `aetherdv::ports` / `engine` | Consume `RadioState`; enforce hold/block; scope rules for auto-replies and files; ARQ pause |
| `aetherdv::config` | `[port.route]` |
| API | `ports` gains `path { via, repeater, scope, route { state, ur, r1, r2, checkedAt, source }, channel { state, kind, since, sources }, courtesy { used, budget, pausedUntil }, link { reflector, seenAt } }`. New commands: `ports.setPath`, `ports.verifyRoute`, `ports.applyRoute` (needs `allow_set`), `ports.hold` / `ports.resume`, `diag.repeaterCheck`. Events: `port.route`, `port.channel`, `port.courtesy`. |
| Store | Path record per port (migration 0002) |

### 4.10 Protocol changes

None to DDT2 or the legacy sessions. The ALP (ADR-0004) needs nothing for this either, because pausing is local and symmetric. One optional Aether-to-Aether addition is left for later: a capability flag saying "I pause timers on busy". It would let an Aether DV sender use longer windows toward Aether DV peers.

### 4.11 Radios without CI-V route and status support

Most radios in the field can't report their call signs or receive status. They get the same features and the same safeguards. What changes is where the facts come from, and the UI says which source it is using: "Route: confirmed by you", "Busy detection: data only".

Tiers depend on capability, not age, and are read from the model profile:

| Tier | Radios, as known today | Route | Busy sensing |
|---|---|---|---|
| **A: full** | IC-9700 [DOC]. IC-705, IC-905 and the ID-52 family with a second channel (USB + Bluetooth), once HW-R2 confirms them. | Read over CI-V | Voice, signal and data |
| **B: one port** | ID-50; ID-52/ID-52 PLUS on USB alone | As tier A, if data can go over the CI-V data path (`22 00`/`22 01`) on that single port (HW-R11). Otherwise tier C. | As tier A if so |
| **C: data port only** | ID-51 and ID-31 (PLUS), ID-4100, ID-5100, ID-880, IC-2820, IC-80AD/92AD, IC-7100/9100, Kenwood TH-D74/75, TM-D750 (until shown otherwise) | Operator | Data, plus voice where it can be inferred |

**Route on tier C**
- Setup asks the operator to store a **dedicated memory channel** for data and use it only for Aether DV. For example, "DATA W4DOC" with UR `CQCQCQ`, R1 `W4DOC  B`, R2 blank (or the gateway, for reflector scope). On these radios a stored memory is the closest thing to a fixed route. Each model's guide shows how to store one.
- The confirmation shows the exact UR/R1/R2 to check on the radio's screen, not just "I confirm".
- Confirmation is asked again:
  - at each port start
  - after the port reconnects
  - after 30 min without an Aether DV transmission, since the radio may have been used for voice in between (configurable)

**Busy sensing on tier C**
- **Data bytes**, as today.
- **Voice, where it can be inferred.** Radios pass the slow data in other stations' voice transmissions to the data port: D-PRS/NMEA positions, and everything on a Kenwood with "Data Frame Output = All" [COMM, `03` §1]. Bytes outside DDT2 frames that look like `$GP…` or `$$CRC` are treated as Busy(Voice), and the voice gap applies. This catches only voice users who send GPS or slow data. Whether a given radio does this depends on its settings (HW-R12).
- **An "unsensed" preset** so a voice user can always break in within one short over:
  - max over 8 s
  - at least 5 s between our overs
  - jitter 0–3 s
- **Pause sending** on the port plate and a keyboard shortcut, plus *Pause for…* (for example "net in progress, 30 min").
- **Optional hardware, later, each needing its own decision:**
  - a squelch/COS line wired to the serial adapter's DCD or CTS, which the port driver can read (whether it reflects DV activity is HW-R13)
  - an SDR watching the repeater's output frequency as a radio-independent carrier sensor

**What stays unavailable on tier C**
- These are shown as "needs CI-V", never guessed:
  - the repeater access check (ack, BER)
  - reflector link detection
  - setting the radio's route
- Reflector scope stays available, with its confirmations, because the operator controls R2 either way.

**Firmware and model notes in the guides**
- Older radios often run old firmware. The guides flag the known data-loss fixes: ID-51/ID-31 PLUS and ID-4100 2019 updates, ID-5100 E2 or later (`03` §3).
- The TH-D74 (and reportedly the TH-D75) cannot transmit slow data, only Fast Data [COMM]. On repeaters it is limited to repeater scope, Fast Data rules apply (R20), and its guide says so.

**Mixed nets.** Tier A stations yield to everything they hear. Tier C stations on the same repeater still behave better than D-RATS today, because of the shorter overs, the gaps and the route confirmation.

### 4.12 Saved repeaters (added 2026-12-07)

A port with `via = "repeater"` keeps a list of saved repeaters, each a call sign and module plus a scope (this repeater only, or the linked reflector). The operator picks one in the port's panel (**Repeater**, **Use**), or with `aetherdv-cli repeaters PORT use "W4DOC B"`. Owner decision 2026-12-07: this works the same on every radio, and the app does not tune the radio.

- **What changes.** Only the port's route: the R1 and R2 the engine expects, and the courtesy preset for the scope (the `[port.route]` timing fields still apply). The route guard starts again, so earlier confirmations and readings no longer count, and the port holds until the radio matches. On a tier A radio the CI-V reading opens it once the operator has tuned the radio. On tier C the operator confirms again.
- **What doesn't.** The radio. CI-V can select a memory channel (`08`) whose contents include UR/R1/R2 (`1A 00`), but it can't pick an entry from the DR repeater list, and route writes still wait for HW-R1. Switching between direct and a repeater stays a configuration-file change, because the port's preset and route checks differ.
- **Storage.** The list and the choice live in the database (`settings`, key `route.favorites.<port>`). The configuration file's repeater is always on the list. A repeater chosen in the app is kept across restarts until the configuration file's own route changes; then the file wins and the engine logs it.
- **API.** `ports.useRepeater`, `ports.saveRepeater` and `ports.removeRepeater`; the list is `saved` in the port's route state. The repeater in use can't be removed.

## 5. User experience

### 5.1 Port setup: "How do you reach other stations?"

1. **Direct (simplex)**, or **Through a repeater**.
2. Through a repeater: enter the repeater call sign and module. With CI-V, *Use the radio's current repeater* fills it from R1.
3. **Who should receive your data?**
   - **This repeater only** (recommended, the default). Text: "Stations in range of W4DOC B. Stays local even if the repeater is linked."
   - **Everyone on the linked reflector**. Text: "Every repeater and hotspot connected to the reflector W4DOC is linked to right now, which can change at any time. File transfers are limited."
4. The route check runs at once and shows the radio's UR/R1/R2 next to what this scope needs, with *Set radio* (CI-V, permitted) or *Show me how* (Radio Setup guide).

The wording follows Icom's own DR-mode terms where possible ("Local CQ" versus "Gateway CQ") so the radio and the app use the same language. The exact menu wording is to be checked per model in the guides.

### 5.2 Always visible (port strip)

Repeater ports show, in plain words:
- the repeater and scope
- route: *verified*, *not verified* or *held*
- channel: *clear*, *voice*, *data*, *other mode*, *courtesy pause 0:42* or *paused by you*

A held route turns the plate amber with the reason. A *Pause sending* control is on the plate and on a keyboard shortcut.

### 5.3 At send time

- Compose shows the estimated air time on RF ports ("about 14 s on air").
- Reflector scope adds the once-per-session confirmation and the file confirmation (§4.6).
- Transfers show *waiting for a clear channel* or *paused for courtesy* instead of a stalled progress bar.

### 5.4 Advanced (collapsed)

- Hold-off, jitter, voice gap, minimum gap, max over, air-time budget
- Route check: CI-V or operator; recheck interval
- Answer broadcast pings
- Fast Data on this path (ADR-0005 rules still apply)

Out-of-range values are refused with the reason. The presets are restored with one action.

### 5.5 Radio Setup tab

Each radio guide gets a "Using a repeater" section:
- how to set Local CQ versus Gateway CQ
- where R1/R2 are on that model
- whether CI-V route checks are available on it

Field reports keep improving these, as they do for the other guide sections.

## 6. Testing strategy

| Level | What | Pass criteria |
|---|---|---|
| Unit (sans-I/O) | Scheduler under scripted channel events. Property tests over random event sequences. | Never starts an over while Busy. Never starts non-control traffic within the voice gap. Air time within budget over every window. Chat not delayed by files beyond one over. Hold transmits nothing and loses nothing. |
| Unit | Route-guard decision table, every row in §4.2 plus padding/case variants | Exact verdicts; UR link/unlink/echo/route always blocked with R2 = `G` |
| Unit | CI-V `dstar` codec | Golden frames built from the IC-9700 guide layouts; round-trip; truncated/garbage input rejected |
| Unit | ARQ pause/resume | No retransmission while paused; RTO resumes with remaining time |
| Simulation (new harness in `aetherdv/tests`) | Repeater model following the MMDVMHost rules in §1.2 (R1/R2 checks, 750 ms ack, time-out), a reflector hub with N repeaters, a voice traffic generator (QSOs with 1–5 s turnarounds), D-RATS-like peers (0.5–2 s random delay, no busy sense) and Aether DV peers with and without CI-V | Repeater scope: zero frames on other repeaters. Voice overs stepped on: 0 with CI-V sense, measured and reported without. Message delivery ≥ 99 % at the given load. Air time ≤ budget. |
| Bench, no RF path to others | MMDVM duplex hotspot as a mini-repeater with MMDVMHost + ircDDBGateway, linked to a **private** XLX/loopback reflector. IC-9700 and ID-52 PLUS as stations. | R2 local stays off the reflector; R2 `G` reaches it; ack timing and text match the source; route guard and channel sense react to real radios; Fast Data pass-through by MMDVMHost build date |
| On air | A cooperating repeater (e.g. W4DOC or WX4GPB) with trustee permission, off-peak, first **unlinked**, then linked to a quiet or private module agreed with the trustee | §7 measurements. No reflector-scope test on a public, busy reflector. |

The simulator runs in CI. Bench and on-air results are recorded at level A in `07`, with captures from both stations.

## 7. Validation register (needs hardware or on air)

| ID | Question | How |
|---|---|---|
| HW-R1 | Does the data TX header use the current UR/R1/R2, including in DR mode? Does `1F 01` read and write them in VFO, memory and DR mode? | IC-9700 + hotspot header log |
| HW-R2 | `1F`/`20`/`15` support and payloads on ID-52 PLUS, ID-52, IC-705, IC-905, ID-50, ID-5200 | Each model's CI-V guide, then the radio |
| HW-R3 | Does an Icom radio with DV Data TX Auto key up while receiving, or wait? How long from first byte to RF header (carrier sense about 500 ms [DOC])? | Bench, scope on the hotspot RX |
| HW-R4 | `20 02` latency: time from repeater carrier to status change; behaviour during our own TX and the repeater ack | Bench |
| HW-R5 | Repeater latency (input to output) and ack timing on MMDVMHost and an Icom controller | Bench + on air |
| HW-R6 | Icom controller (§1.5): confirm local traffic reaches the gateway only as "heard" (gateway log); does the controller transmit the gateway's reply for R2 = `G` overs; does R2 blank and R2 = R1 both stay local; is local relay open to all call signs? | Trustee's gateway log and an off-peak on-air test |
| HW-R14 | Icom controller time-out timer and repeat latency; Fast Data through ID-RP2000V/4000V modules | On air with a trustee |
| HW-R7 | Radio buffer size and behaviour in DV Data TX = PTT ("send with my voice") | Bench |
| HW-R8 | Fast Data through the target repeaters (MMDVMHost build date; Icom unknown), and its effect on voice users | Bench, then on air with permission (R20) |
| HW-R9 | Kenwood TH-D74/75 and TM-D750: any way to read UR/R1/R2 or busy status | Manuals + bench |
| HW-R10 | Final preset values (§4.4) from measured delivery and voice-interference figures | Simulation, tuned to bench and on-air data |
| HW-R11 | ID-52 PLUS on one USB port: can data go over the CI-V data path (`22 00` TX, `22 01` RX) with call-sign and status commands on the same port? Throughput, buffering, flow control. | Bench (owner's ID-52 PLUS) |
| HW-R12 | Which tier C radios put other stations' slow data (D-PRS, NMEA, text) on the data port during voice, and with which settings | Bench with a voice station sending GPS |
| HW-R13 | Does an accessory-jack squelch/COS output follow DV activity, and can a USB-serial adapter's DCD or CTS read it reliably? | Bench, if the hardware option is pursued |

## 8. Implementation plan

Each step is a reviewable PR with tests. Behaviour for direct ports does not change until step 3, and then only through the shared scheduler code paths.

1. **R-1 Path, scope and route guard.**
   - `[port.route]`, the `route` module, CI-V `1F 00`/`1F 01` read
   - capability tiers in the model profiles; tier C confirmation with exact values and re-confirmation rules (§4.11)
   - auto-reply scope rules
   - port strip plate and the setup flow
   - API fields and events
2. **R-2 Channel sense.**
   - CI-V session task
   - `20 02` / `15 01` / `20 00` / `20 01`
   - `aether-link::channel`
   - scheduler `on_channel` and voice gap; ARQ pause
   - tier C: voice inferred from slow-data bytes; "unsensed" preset
   - spike: CI-V data path on a single port (HW-R11)
3. **R-3 Courtesy.**
   - presets per path, minimum gap, max over, air-time budget, operator hold
   - air-time estimates and send-time confirmations in the UI
4. **R-4 Diagnostics and guides.**
   - repeater access check, link detection, path record
   - "Using a repeater" in the Radio Setup guides
5. **R-5 Validation.**
   - simulator scenarios in CI
   - bench with a hotspot and private reflector, then on air (§7)
   - replace the presets with measured values

Later, each needing its own decision: "send with my voice" mode, call-sign-routed scope, a repeater-bridge port for ircDDBGateway's D-RATS server, Fast Data on proven repeater paths.

## 9. Owner decisions (2026-10-30)

The owner accepted the recommendations:

1. New repeater ports default to **this repeater only**.
2. **Reflector scope is offered**, with the double confirmation, file limits and other safeguards in §4.6.
3. UR/R1/R2 are **written via CI-V only with `allow_set`**, and only on a model that has passed HW-R1. Otherwise the app guides the operator.
4. Air-time budgets: **25 % per 10 min on a repeater, 10 % on a reflector**. These change if a repeater trustee asks for something else.

Radios without the CI-V features follow §4.11.

## 10. Implementation status (2026-10-30)

All five steps of §8 are implemented, apart from the on-air part of R-5. Validation level: **simulated**. Nothing has been through a real repeater yet, and every preset value is still a placeholder until §7 is measured.

| Step | What exists | Tests |
|---|---|---|
| R-1 | `[port.route]`; `aetherdv::route` (decision table, gate, operator confirmation and re-confirmation, per-link reflector confirmation); CI-V `1F 00`/`1F 01`/`0F` reads; broadcast-reply and file rules; API `ports.confirmRoute`/`verifyRoute`/`applyRoute` | Unit: every row of §4.2. End to end on a simulated IC-9700 (PTY): held → released after a frequency-change push; UR command blocked; operator confirmation without CI-V; reflector confirmation, 8 KiB limit, no broadcast replies; route write refused until HW-R1 |
| R-2 | One long-lived CI-V session per radio (Fast Data, route, `20 02` status or `15 01` squelch polling, `20 00`/`20 01` reads); `aether-link::channel`; scheduler `on_channel`, voice gap; voice inferred from relayed D-PRS/NMEA (switched off if the radio streams its own GPS); transfer timers paused while the channel is held | Unit and randomised invariants; PTY: voice holds traffic until the voice gap ends; inferred voice starts the gap |
| R-3 | Presets for direct / repeater / reflector, with "unsensed" limits; minimum gap; max over; air-time budget with a Control/Chat reserve; operator pause; UI route panel, plate status, held hints; CLI `route`, `pause`, `resume` | Unit; PTY: pause holds and resume releases |
| R-4 | Repeater access check (ack, BER, link from the ack text); link detection; route and channel in support bundles; "Using a repeater" in every radio guide | Unit (ack text parsing); PTY: access check reads ack, BER and link |
| R-5 | `aether-link/tests/repeater_sim.rs`: simulated-time repeater (MMDVMHost rules), reflector hub, voice QSOs, Aether DV stations with and without CI-V sensing, a D-RATS-style station, real scheduler and ARQ-1 | Runs in CI (below). Bench and on-air: not yet |

Decisions made while implementing:
- **Ports start held** until the first route check, so nothing leaves before the guard has decided.
- **The CI-V session polls** status (4 Hz) and reads the route every minute and after frequency or mode changes. It does not switch on the radio's own automatic outputs, so no radio setting changes behind the operator's back.
- **MMDVMHost acks are recognised by call signs.** MY is the repeater and UR is us. The flags don't identify them: the ack carries the "relay unavailable" flag and R1 = gateway [SRC: `DStarControl.cpp` `sendAck`, `DStarDefines.h`].
- **The access check** is a ping addressed to our own call. No station answers it; only the repeater acknowledges the over.
- **Route writes** (`1F 01` set) are implemented but refused on every model until HW-R1 passes (`route_write_tested` in the model profile).

### Simulation results

Three seeds, 2 h each, 2 data stations, QSOs every few minutes, a 6 kB file during voice activity:

| Stations | Data starting inside a QSO | Overlap with voice | Overs lost | Chat delivered |
|---|---|---|---|---|
| Aether DV, CI-V sensing | **0** | **0 s** | 0 | 100 % |
| Aether DV, no sensing (50 % of voice users send D-PRS) | 18–24 per run | 83 s total | 13–19 per run | ≈ 78 % |
| D-RATS style (no sensing) | 11–18 per run | 87 s total | 12–22 per run | ≈ 80 % |

With sensing, files finished, air time stayed within the 25 % budget (peak ≈ 12 %), and in repeater scope nothing reached the reflector.

The simulator found one real bug: the repeater's ack after a voice over replaced "voice just ended", so sensed stations lost the voice gap. It is fixed, and a regression test is in the scheduler.

**What this means.** Without voice sensing, Aether DV is about as likely as D-RATS to transmit over voice: neither can hear it. Inference from relayed D-PRS helps a little (88 s with no GPS users, 79 s with all). The other safeguards on those radios are short overs, the air-time cap and the operator's pause. Two hardware answers decide how much this matters in practice:
- **HW-R3:** does an Icom radio with DV Data TX = Auto refuse to key while receiving? If it does, the radio prevents doubling by itself.
- **HW-R2:** do the ID-52 family and IC-705 answer the same status commands as the IC-9700?

Until then, CI-V status (IC-9700, or Bluetooth CI-V on the ID-52 family) is the recommended setup for repeater use.

