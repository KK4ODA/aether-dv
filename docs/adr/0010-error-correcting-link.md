# ADR-0010: Error-correcting frames on radio ports, with a D-RATS compatible mode

Status: **Proposed** 2026-12-03 · Validation level: **Simulated** (no on-air test yet) · Code: `crates/aether-fec`, `crates/aetherdv/src/ports.rs`

## Context
D-STAR slow data has no error correction (`03` §1.1). A D-RATS frame is `[SOB]`, yEnc, `[EOB]`, with a CRC-16 inside, so one wrong bit loses the frame.

The on-air tests through WX4GPB C (`bench-results.md`, 2026-12-02/03) measured about 1 bad bit in 100 to 200 on a marginal path. That damaged the data in two ways:
- Bit errors in data bytes changed those bytes.
- A bit error in a slow-data block's mini-header made the receiving radio drop or shorten that block. The data port lost 1 to 5 bytes with no trace.

At that error rate almost no D-RATS chat frame arrives. In the simulation below, 5% arrive at 0.5% bit errors and none at 1%. From the forest, the ID-52 at 5 W never got a message through, although the IC-9700 received its transmissions.

## Decision
1. **A new frame format, `aether-fec`**, carries the same DDT2 frame (the bytes inside the yEnc envelope).
   - The frame, its length and a CRC-32 are split into `k` data packets of 8 bytes. `k` parity packets are added (Cauchy erasure code over GF(256)). Any `k` of the `2k` packets rebuild the frame.
   - Each packet is `tag, index, k, 8 data bytes, 10 Reed-Solomon parity bytes`: 21 bytes. The parity corrects up to 4 wrong bytes, or restores 1 to 5 bytes the radio dropped while correcting fewer. The receiver finds packets by trying every byte offset, so no markers are needed.
   - The tag comes from the CRC-32, so packets from two copies of a frame combine. A packet whose index was already seen after the frame was delivered starts a new copy, which is delivered again (an ARQ sender resends a block whose acknowledgement was lost).
   - Packets are XORed with a fixed pseudo-random pattern, then the bytes radios and D-STAR reserve (the D-RATS escape set, `=` and 0x76) are escaped.
2. **A per-port switch.** `link = "ecc"` (the default for radio ports) sends the new format. `link = "drats"` sends D-RATS envelopes as before. The app shows it as **D-RATS compatible mode** in the port sheet. `ports.setLink` changes it at run time; the app remembers the choice on each computer, like the transmission size. Ratflector ports always send D-RATS.
3. **Receivers decode both formats on every radio port**, whatever the switch says. An Aether DV station in D-RATS compatible mode still reads error-corrected frames.
4. **Transmissions split between packets.** An error-corrected frame is queued as several items of whole packets, each within the transmission size (180 bytes by default). The receiver restores the last packet of a transmission after 600 ms of quiet. A receiver doesn't start a transmission of its own while another station's frame has packets still to come (its last packet not yet seen), for its own gap between overs plus 2.5 s after that frame's latest packet, and at least 6 s: a frame can be rebuilt from its first over, and an answer sent at once can collide with the sender's next over (forest test, 2026-12-04). The wait was 30 s until 2026-12-08, while Windows delayed the senders' writes, and a fixed 6 s until 0.3.26: a sender with a 6 s gap then lost a receipt to that collision (2026-12-10).
5. **Frames too big for the format go as D-RATS** (raw frames over 1010 bytes, where k + m would pass 255 packets). None of today's DV slow data frames is that big.

## Simulation
`crates/aether-fec/src/sim.rs` models DV slow data between two radios: 5-byte blocks with a mini-header, independent bit errors at rate `ber` on every bit, and a receiver that drops a block whose mini-header no longer says user data. It reproduces both kinds of damage seen on air. 2000 trials per cell; run with `cargo test -p aether-fec --release -- --ignored --nocapture`.

Chat line (50-byte frame): 60 bytes on air as D-RATS, 300 as error-corrected.

| Bit error rate | D-RATS | Error-corrected | Error-corrected, sent twice |
|---|---|---|---|
| 0.1% | 54% | 100% | 100% |
| 0.2% | 28% | 100% | 100% |
| 0.5% | 5% | 100% | 100% |
| 1% | 0% | 98% | 100% |
| 1.5% | 0% | 77% | 100% |
| 2% | 0% | 31% | 88% |

Packet geometries tried (same 50-byte frame; data bytes D, Reed-Solomon parity P, parity packets as a share of data packets):

| D | P | Parity packets | Bytes on air | 0.5% | 1% | 1.5% | 2% |
|---|---|---|---|---|---|---|---|
| 24 | 8 | 50% | 177 | 84% | 24% | 3% | 0% |
| 16 | 8 | 50% | 169 | 88% | 38% | 6% | 0% |
| 12 | 12 | 100% | 285 | 100% | 93% | 61% | 18% |
| 8 | 8 | 100% | 277 | 100% | 97% | 62% | 17% |
| **8** | **10** | **100%** | **300** | **100%** | **98%** | **77%** | **31%** |
| 8 | 12 | 100% | 329 | 100% | 98% | 80% | 41% |
| 6 | 10 | 100% | 391 | 100% | 99% | 85% | 37% |

Small packets win: a packet that loses two slow-data blocks can't be restored, and a short packet spans fewer blocks. 8 data bytes with 10 parity bytes is the chosen default: past it, each gain at 1.5% costs more air time than the gain is worth.

## Consequences
- **Air time is about five times D-RATS.** A chat line is 300 bytes in 2 transmissions instead of 60 in one. A 120-byte file block is 836 bytes in 5 transmissions instead of 163 in one. On a clean path D-RATS compatible mode is faster.
- **D-RATS stations can't read error-corrected frames.** To reach them, the operator turns on D-RATS compatible mode. Aether DV 0.3.7 and earlier also can't read them.
- **The repeater answers each transmission.** WX4GPB C sent its "UR?" header after every over (on-air test R1); a split frame draws one answer per piece. The access check waits for the whole frame to be written.
- File transfer timers pause while the radio takes a burst (as for D-RATS), so the longer bursts don't trigger resends. The ARQ's own air-time estimate still assumes D-RATS sizes; on-air tests will show whether that needs a factor.
- **Not tested on air.** The simulation assumes independent bit errors. Fading gives bursts of errors, which the parity packets (whole lost packets) handle better than the in-packet parity. Repeating test R1 with the ID-52 at the edge of coverage is the next step.
- Captures record each error-corrected frame with the decoder's counts (`ecc_frame`): packets corrected, restored after dropped bytes, and frames rebuilt from parity packets. The capture summary prints them.

## Alternatives considered
- **Send each D-RATS frame several times.** Five copies take the air time of one error-corrected frame. At 0.5% bit errors they get a chat line through 23% of the time (1 - 0.95^5); at 1%, almost never.
- **Larger packets with more parity** (the table): fewer bytes per frame at 0.5%, far worse at 1% and above.
- **A link-layer acknowledgement and resend for chat, alone.** A resend fails as often as the first try when every frame is damaged. Receipts and resends now come on top of error-corrected frames ([ADR-0011](0011-chat-receipts.md)).
