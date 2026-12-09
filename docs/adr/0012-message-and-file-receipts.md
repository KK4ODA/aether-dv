# ADR-0012: End-to-end receipts for messages and files

Status: **Proposed** 2026-12-09 · Validation level: **Simulated** (two engines on aether-rfd, loopback) · Code: `crates/aetherdv/src/engine/delivery.rs`

## Context
A legacy transfer ends when the receiving station acknowledges every block. Aether DV shows that as **Handed off** (SM-7, evidence `arq_ack`). It proves the next station's engine held the blocks. It does not prove the object was stored, and when a relay carries the message (design note 13) it says nothing about the addressee. Emergency traffic needs that proof: the sender must be able to say "W4DRS stored ICS-213 KK4ODA.2a.ff at 14:05". D-RATS has no such receipt, and the storage schema already refuses `delivered` without `receipt` or `alp_complete` evidence. ADR-0004 (ALP) planned receipts inside a new protocol layer, gated on test data (E2). Chat receipts (ADR-0011) showed a lighter way: a new chat frame type, sent only to stations known to run Aether DV.

## Decision
1. **Receipt.** The station that stores an object sends one chat-session frame of type `0x42` (`chat::DELIVERY`) to the station it got the object from. The payload is ASCII: `1 M <mid> <by> <unix secs>` for a message, `1 F <sha> <by> <unix secs>` for a file, where `<sha>` is the first 16 hex digits of the SHA-256 of the uncompressed content and `<by>` is the station that stored it. It is error-corrected on a radio port, whatever the port's frame setting, because Aether DV always reads error-corrected frames. On a ratflector it is a plain frame.
2. **When a receipt is owed.**
   - A message: when it is stored in the inbox of the station it is addressed to, or arrives again after that (the sender resent it, so the first receipt may be lost).
   - A file: when it is saved.

   The receipt goes only to a station known to run Aether DV: its message asks for one, it has sent error-corrected frames or Aether DV frame types, or its version reply said Aether DV (remembered in the store). On an internet port a file receipt goes to any station: D-RATS has no branch for unknown chat types (`sessions/chat.py`, `incoming_data`) and drops them, and the frame costs no air time.
3. **The request in the message.** Aether DV puts `<receipt>1</receipt>` in the form's `<path>` of every message it originates. D-RATS reads `<path>` children by name (`formgui.py`: `src`, `dst`, `mid`, `e`) and ignores it. A receiving Aether DV station takes it as proof that the sender runs Aether DV.
4. **On the sender.** A receipt that names a message it sent, in state `sending`, `handed_off` or `queued`, moves it to **Delivered**, with an event whose evidence is `receipt` and whose hop is the station that stored it. A receipt that names a file marks every finished send to that station with that hash: `transfers.receipt_at` and `receipt_by` (storage migration 0002). A receipt is matched in the store, so one that arrives after a restart, or after the sender stopped asking, still counts.
5. **Query.** If no receipt has come twice `receipt_wait_s` after the handoff (90 s by default), and the station is known to run Aether DV, the sender sends one chat frame of type `0x43` (`chat::DELIVERY_QUERY`), payload `1 M <mid>` or `1 F <sha>`. It asks at most 3 times, the wait doubling each time (90, 180 and 360 s), and not while others hold the channel. A station answers a query only for an object it holds. A relay answers for a message it carried only once the addressee's receipt has reached it. The waiting is not kept across a restart.
6. **Relays.** A relay that receives the addressee's receipt for a message it carried marks its own copy delivered and passes the receipt, unchanged, to the station it had the message from, on the port it came in on (design note 13 §2).

## Consequences
- A message to an Aether DV station costs one more short transmission on the air (one error-corrected frame, as a chat receipt is), and up to 3 short queries when the receipt is lost.
- **Delivered** for a message means the addressee's engine stored it. It does not mean anyone read it.
- A file over the internet to a D-RATS station costs one extra frame that D-RATS drops.
- Stations on 0.3.24 and earlier send no receipts. Their messages stay **Handed off**, as before. They log nothing for a `0x42` or `0x43` frame addressed to them.
- A file receipt names a hash prefix. Two different files to the same station with the same first 64 bits of SHA-256 would both be marked; that needs about 2^32 files.
- The marker in `<path>` was read from the D-RATS source, not yet sent to a running D-RATS. The C1 bench form test sends it and checks D-RATS stores the form.

## Alternatives considered
- **ALP receipts (ADR-0004).** A new layer with capability exchange first. Heavier, and not needed: the chat session already carries Aether DV types safely.
- **Receipts to every station, D-RATS included.** On the air that costs a transmission D-RATS can't use. Kept for internet file receipts only, where it is free.
- **Acting on the last ARQ acknowledgement.** It is already shown as **Handed off**. It proves less, and nothing at all through a relay.
