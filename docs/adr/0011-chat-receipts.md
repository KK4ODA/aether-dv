# ADR-0011: Chat receipts and resends between Aether DV stations

Status: **Proposed** 2026-12-04 · Validation level: **Simulated** (pty radio, no on-air test yet) · Code: `crates/aetherdv/src/engine/receipts.rs`

## Context
D-RATS chat has no delivery evidence. A line is "transmitted" when it has been on the air, and the sender never learns whether it arrived. On a marginal path that is most of the time (on-air tests through WX4GPB C, `bench-results.md` 2026-12-02/03). Error-corrected frames (ADR-0010) make each line far more likely to arrive, but not certain: in the simulation, 98% arrive at 1% bit errors and 77% at 1.5%. Two copies reach 100% at 1.5%.

Only Aether DV reads error-corrected frames, so a station that receives one knows the sender is Aether DV.

## Decision
1. **Receipt request.** A chat line to one station (not CQCQCQ) on a radio port in error-corrected mode carries a non-zero DDT2 `seq`, taken from the line's id (1 to 65535). Lines in D-RATS compatible mode keep `seq` 0, as before. A receiver acts on `seq` only in an error-corrected frame, so whatever D-RATS puts there doesn't matter.
2. **Receipt.** A station that receives an error-corrected chat line addressed to it with a non-zero `seq` answers at once with a chat-session frame of type `0x41` (`chat::RECEIPT`), empty payload, the same `seq`, addressed to the sender. The receipt is always error-corrected, whatever the receiving port's setting, so D-RATS stations never see the new type.
3. **Resend.** The sender waits `receipt_wait_s` (default 45 s) after its transmission ends. Without a receipt it sends the same line again, with the same `seq`. A line goes out at most 4 times. The wait is paused while others hold the channel (the same rule as file transfer timers). A receipt that arrives up to 10 minutes after the last try still counts.
4. **Duplicates.** The receiver remembers (sender, `seq`) for 30 minutes. A resent copy of a line already shown is answered again but not shown again.
5. **What the operator sees.** A line waiting for its receipt shows **Waiting for receipt**, then **Sent 2 times, waiting** and so on. Then it shows **Delivered** (with the time, stored as `receipt_at`) or **No receipt** after the last try. Lines to D-RATS stations, broadcast lines, and lines sent in D-RATS compatible mode show **Transmitted** as before.

## Consequences
- A line to a station that doesn't answer costs up to 4 transmissions. With error-corrected frames a chat line is 2 transmissions, so 8 in all, over about 3 minutes. An addressee that is off the air, or runs Aether DV 0.3.8 or earlier, never answers; 0.3.8 also shows each resent copy as a new line.
- A receipt is about 175 bytes on the air (one transmission).
- The receipt says the addressee's engine decoded the line. It doesn't say anyone read it.
- Line ids repeat `seq` values after 65535 lines. With 30 minutes of duplicate memory that only matters if one station sends 65535 lines to the same station in 30 minutes.
- **Not tested on air.** R1 from the forest, with both radios in error-corrected mode, tests receipts as well.

## Alternatives considered
- **A new session type or ALP (ADR-0004).** Heavier, and it needs a capability exchange first. The receipt reuses the chat session and needs no setup, because an error-corrected frame already proves the peer is Aether DV.
- **Receipts in D-RATS mode, for peers known to be Aether DV.** That would show D-RATS stations on the frequency a chat type they don't know. Left out until there is a reason.
