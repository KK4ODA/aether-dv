# ADR-0011: Chat receipts and resends between Aether DV stations

Status: **Proposed** 2026-12-04 · Validation level: **Simulated** (pty radio, no on-air test yet) · Code: `crates/aetherdv/src/engine/receipts.rs`

## Context
D-RATS chat has no delivery evidence. A line is "transmitted" when it has been on the air, and the sender never learns whether it arrived. On a marginal path that is most of the time (on-air tests through WX4GPB C, `bench-results.md` 2026-12-02/03). Error-corrected frames (ADR-0010) make each line far more likely to arrive, but not certain: in the simulation, 98% arrive at 1% bit errors and 77% at 1.5%. Two copies reach 100% at 1.5%.

Only Aether DV reads error-corrected frames, so a station that receives one knows the sender is Aether DV.

## Decision
1. **Receipt request.** A chat line to one station (not CQCQCQ) on a radio port in error-corrected mode carries a non-zero DDT2 `seq`, taken from the line's id (1 to 65535), unless the port's `chat_sends` is 0. Lines in D-RATS compatible mode keep `seq` 0, as before. A receiver acts on `seq` only in an error-corrected frame, so whatever D-RATS puts there doesn't matter.
2. **Receipt.** A station that receives an error-corrected chat line addressed to it with a non-zero `seq` owes the sender a receipt. It holds the receipts it owes one station on one port for 2 s (amended 2026-12-04, and from 10 s on 2026-12-08):
   - **Riding.** If the operator sends a chat line to that station on that port in those 2 s, the receipts go in front of the line's DDT2 frame inside its error-corrected packets: byte `0xAE`, version 1, the count, then each `seq` as a big-endian u16 (at most 32). DDT2 frames start with `0xDD` or `0x22`, so the first byte tells them apart. The receiver reads them as one receipt frame from the line's sender, then the line. If the line goes as D-RATS, the receipts go on their own at once.
   - **On their own.** Otherwise one chat-session frame of type `0x41` (`chat::RECEIPT`) names them all, addressed to the sender: the first `seq` in the frame's `seq`, the rest in its payload as big-endian u16 (at most 32 per frame).

   Receipts are always error-corrected, whatever the receiving port's setting, so D-RATS stations never see the new type.
3. **Resend.** The sender waits `receipt_wait_s` (default 45 s) after its transmission ends. Without a receipt it sends the same line again, with the same `seq`. A line goes out at most `chat_sends` times (per radio port, 1 to 3, default 1; 0 asks for no receipt; amended 2026-12-04, was 4 for every line). The operator can send a line without a receipt once more with **Send again** (`chat.resend`). The wait is paused while others hold the channel (the same rule as file transfer timers). A receipt that arrives up to 24 hours after the last try still counts.
4. **Duplicates.** The receiver remembers (sender, `seq`) for 30 minutes. A resent copy of a line already shown is owed a receipt again but not shown again.
5. **What the operator sees.** A line waiting for its receipt shows **Waiting for receipt**, then **Sent 2 times, waiting** and so on. Then it shows **Delivered** (with the time, stored as `receipt_at`) or **No receipt** with a **Send again** button after the last try. Lines to D-RATS stations, broadcast lines, lines sent in D-RATS compatible mode, and lines sent with the delivery check off show **Transmitted** as before. The port panel's **Chat delivery check** selector sets `chat_sends` (Off, Receipt with 1 send, Up to 2 sends, Up to 3 sends), remembered per computer.

## Consequences
- A line to a station that doesn't answer costs `chat_sends` sends. With error-corrected frames a chat line is 2 transmissions, so 2 at the default and 6 at most. An addressee that is off the air, or runs Aether DV 0.3.8 or earlier, never answers; 0.3.8 also shows each resent copy as a new line.
- A receipt on its own is about 175 bytes on the air (one transmission), whether it names one line or 32. A receipt riding with a reply adds 5 bytes for the first line and 2 for each more, before error correction: usually no extra transmission.
- On a net of 5 to 10 stations, directed lines cost one receipt each at most, and a station that answers in its own line costs none. Broadcast lines never ask for receipts. A busy net can turn the check off.
- Aether DV 0.3.10 and earlier can't read a line that carries receipts (the frame doesn't parse), and read only the first line named in a receipt frame. Both stations need 0.3.11 or later.
- The receipt says the addressee's engine decoded the line. It doesn't say anyone read it.
- Line ids repeat `seq` values after 65535 lines. With 30 minutes of duplicate memory that only matters if one station sends 65535 lines to the same station in 30 minutes.
- **Not tested on air.** R1 from the forest, with both radios in error-corrected mode, tests receipts as well.

## Alternatives considered
- **A new session type or ALP (ADR-0004).** Heavier, and it needs a capability exchange first. The receipt reuses the chat session and needs no setup, because an error-corrected frame already proves the peer is Aether DV.
- **Receipts in D-RATS mode, for peers known to be Aether DV.** That would show D-RATS stations on the frequency a chat type they don't know. Left out until there is a reason.
