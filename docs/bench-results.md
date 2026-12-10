# Bench results

Results of the tests in [bench-tests.md](bench-tests.md). Validation level: **Hardware** (two radios on simplex, low power, a few metres apart) and, since 2026-12-02, **on air** through WX4GPB C. Against unmodified D-RATS since 2026-12-09, through a ratflector (see the last section).

## 2026-11-03/04: IC-9700 and ID-52 PLUS on simplex (KK4ODA)

Setup: IC-9700 on a mini PC (CI-V on USB A through a VSPE splitter, nothing else on the second port; DV data on USB B). ID-52 PLUS on a second PC, USB DV data only. Engines 0.2.1–0.2.4.

| Test | Question | Result |
|---|---|---|
| 1 (HW-R3) | Does a radio send data while receiving voice? | **ID-52 PLUS waits.** It held a 50-byte chat 16.6 s, until the IC-9700's voice ended, then sent it. **Reverse direction: the IC-9700 waits too** (run by the operator; reported 2026-12-08 without a capture or timings). |
| 2 (HW-R4) | How fast does the IC-9700 report voice over CI-V? | **Within 0.2–0.4 s** of key-up and release, operator click delay included; 0.25 s of it is the status poll interval. A chat sent during voice was held and went out 1.2 s after the voice ended (simplex holdoff). |
| 5 (HW-R10) | Key-up and air time | See below. |

### Air time (TX on to TX off, IC-9700 over CI-V)

| Bytes | 39–50 | 95 | 120 | 179 |
|---|---|---|---|---|
| Seconds on air | 0.99–1.12 | 1.42 | 1.67 | 2.13 |

Fit: **0.67 s + 1 s per 122 bytes**. The engine's profile uses these figures since this test (it estimated 1.1 s + 1 s per 119 bytes before).

### Key-up (data handed to the radio until TX on)

- **IC-9700: 0.07–3.44 s, mean 1.5 s,** on a quiet channel too, unrelated to size. The radio's XOFF on the data port arrives at the same moment as the CI-V TX-on reading (within 0.03 s), so the delay is real, not a CI-V or VSPE timing artefact. Cause unknown; to be retested with CI-V polling off and on the faster PC.
- **ID-52 PLUS: about 0.3 s** every time, judged from when the IC-9700 sensed it (that includes up to 0.25 s of CI-V polling; both PCs' clocks assumed in sync).

### Other findings

- **Flow control.** Both radios send **XOFF (0x13) then XON (0x11)** on the data port for blocks of about 95 bytes or more: the ID-52 PLUS about 50 ms into the write, the IC-9700 when it starts transmitting. XOFF lasted 0.3–1.0 s. Nothing was lost at these sizes, but the engine now honours them by default (`flow = "xonxoff"`): it writes in 32-byte pieces, pauses on XOFF, and drops the two bytes from received data.
- **Data reported as voice.** The IC-9700's CI-V receive status shows another station's *data* as voice. Without a fix, a repeater path would wait the 10 s voice gap after every data over. The scheduler now treats a "voice" period in which D-RATS frames arrived as data.
- **Caller reports.** The IC-9700 reports the caller (`20 00`) about 0.5 s after a transmission starts and again about 1.6 s after it ends.
- **CI-V call-sign reads** work in VFO mode: UR `CQCQCQ`, R1 `W4DOC  D`, R2 `W4DOC  G` read correctly (first part of HW-R1).
- **Files.** A 2 kB text file (180 bytes compressed) crossed in 8 overs, about 25 s each way, with no retransmissions. Throughput still needs a less compressible file.

## 2026-11-05: Tests 5b and 5c (0.3.0)

Same setup. 5b repeats Test 5 with flow control on and the new chat screen; 5c sends three chats from the IC-9700 with CI-V turned off.

### The IC-9700 takes data only when it is ready to transmit

The summary's new **write s** column (data handed to the OS until the write returns) matches **keyup s** on the IC-9700: the USB write itself waits until the radio keys up. A slow PC can't explain this (47 bytes take milliseconds); the radio holds off its USB input.

| Radio | write s |
|---|---|
| IC-9700, CI-V polling on (5b) | 0.05–6.5 s; quiet-channel chats 4.45, 5.68, 6.52 |
| IC-9700, CI-V off (5c) | 0.11, 1.71, 1.34 |
| ID-52 PLUS (no CI-V) | 0.06–0.84, mostly ~0.2 |

So CI-V polling (status 4×/s, TX state 10×/s during tests) roughly triples the IC-9700's delay, and the radio still takes up to ~2 s by itself. Since 0.3.1 the engine stops all CI-V polling while a burst is being written.

### Other findings

- **Split writes became split overs.** With 0.2.5–0.3.0 writing in 32-byte pieces, the IC-9700 transmitted what it had and took nothing more until the over ended. A 179-byte burst reached the ID-52 PLUS as 32 + 32 + 83 bytes over about 12 s. Each burst now goes to the driver in one write; XOFF holds the next burst back.
- **Retry timers counted from hand-off.** The file offer was written 6.5 s late, so its retry fired while the first copy was barely on the air, and the ID-52 PLUS answered twice. Transfer timers now move by the write delay.
- **Flow control** worked on both radios (XOFF/XON 0.4–1.4 s apart, writes paused).
- **Air time** matched the new estimate within about 0.15 s on average.

## 2026-11-05: Test 5b repeated (0.3.1) and the first large file

**5b with 0.3.1:** each block went out in one transmission (745 bytes sent and received on both sides), with no duplicate offers. Each file took 26–29 s each way, against 65 s with 0.3.0. With CI-V paused while writing, the IC-9700's quiet-channel write times were 1.40, 0.52 and 0.87 s, as fast as with CI-V off. Its slowest writes (2.3–3.7 s) all came 2–3 s after it had received the other station; the radio seems to need that long after a reception. Air-time estimate within 0.05 s on average.

**Large file (20,000 random bytes, IC-9700 → ID-52 PLUS): stuck at 0 blocks.** Each ARQ burst was about 1,260 bytes (4 × 256-byte blocks plus REQACK), written in one go. The IC-9700 transmitted only about 260 bytes of each (2.2 s on air against 11 s estimated). The ID-52 PLUS received every block cut short (bad checksums) and answered `ACK []` 25 times. The IC-9700's flow control during the write: XOFF after about 100 bytes, then everything arriving before the next XON was dropped (99 + 99 + 42 bytes got through). So the radio keeps roughly one over's worth (writes up to 179 bytes always went out whole) and loses the rest.

Since 0.3.2, DV slow data is written in pieces of at most 180 bytes of whole frames, each left to go on the air before the next. File blocks are 120 bytes (about 170 on the wire), so each block fits one piece. A frame larger than a piece is written in XOFF-checked 32-byte chunks: split over several transmissions, but nothing lost. The cost is one transmission per block: about 25–30 bytes per second on DV slow data, measured over a simulated link.

## 2026-11-05: Large file again (0.3.2): delivered, but slowly

5,000 random bytes IC-9700 → ID-52 PLUS: **received**, in about 7 minutes (~12 B/s). Power was raised mid-test on both radios (IC-9700 at 129.8 s, ID-52 PLUS to Mid).

- **Pieces worked:** the ID-52 PLUS received each piece as one over of about 160 bytes, with no truncated frames from oversized writes.
- **Why so slow: retries fired during long writes.** A 4-block burst now takes 12–20 s to write, over by over. The retry timer kept running from hand-off and expired before the last piece was on the air. The IC-9700 then sent an acknowledgement request at the same moment the ID-52 PLUS answered: 52.2 s and 70.5 s on the two clocks, which are 0.1 s apart once aligned. The answer was lost, followed by resends (9,835 bytes sent for ~7,200 needed) and gaps of up to 20 s. Moving the timers after the write (0.3.1) was too late. Since 0.3.3 the transfer timers are held from hand-off until the whole burst has been written.
- The summary's key-up for these bursts was not meaningful (CI-V is quiet during the whole write). It now shows the number of overs and leaves key-up blank for multi-over bursts.

## 2026-11-05: CI-V Transceive off; 8-block windows

**Transceive OFF** (the only IC-9700 setting changed after a full settings check): 5 kB in 322 s, against 328 s with it on. Per-window write times were unchanged: 15–38 s, against 16–45 s. Both runs were clean (7,464–7,467 bytes, no resends). The IC-9700's 1–3 s before it takes the next piece after each over looks built in. Transceive stays OFF: it does no harm, and the radio's announcements are unneeded load.

**Stale-ACK guard after a held write (fixed in 0.3.4).** Releasing the write hold shifted every sender timer by the whole write time, including the guard that ignores ACKs arriving too early. That guard already allowed for the burst's air time, so it was counted twice: the real ACK was ignored and the sender waited for its retry timer, about 12 s per window. On the simulated link a 3 kB file took 104–112 s with 4-block windows. With the fix it takes 92–93 s, and with 8-block windows (also 0.3.4) 81–82 s.

**`piece_bytes`** (new, per serial port, default 180) sets the most bytes per over. It's for experiments: at 220 the REQACK would join the last block of each window, but the radios haven't been shown to take 220-byte writes whole.

## 2026-11-05: 0.3.4 on the radios; 0.3.5 changes

**0.3.4, 5 kB IC-9700 → ID-52 PLUS: about 250 s (~20 B/s, against 322–328 s with 0.3.3).** No resends: 7,277 bytes sent and received. Each 8-block group took 9–10 transmissions and 28–46 s to write. Each new group started about 1.6 s after the answer. The ID-52 PLUS showed gaps of 1–7 s between pieces (each about 1.6 s on air), and sometimes several pieces in one transmission: 643 bytes in one 8.8 s over. The IC-9700 can chain pieces, but not reliably.

**0.3.5:**
- **CI-V quiet for the whole write.** The 10 s cap let polling resume during long writes, visible as CI-V readings mid-write; the cap is now 120 s.
- **Transmission size in the app**, per DV slow data port: 180 (tested, default) or 220 bytes, also `ports.setPieceBytes`. At 220 the acknowledgement and the request ride with a block: 8 transmissions per 8-block group instead of 10. Simulated link, 3 kB: 76 s against 81–82 s. On the radios, 220 is unproven; if they drop bytes at that size, the blocks are resent.

## 2026-11-05: 0.3.5 on the radios

**5 kB IC-9700 → ID-52 PLUS: about 285 s at 180 bytes, about 268 s at 220 bytes.** Both files arrived intact. At 220 there were no resends, and every 220-byte piece arrived whole, so the radios take that size. Both runs were within the spread of 0.3.4 (about 250 s). The time is set by the IC-9700's own pauses between transmissions: 10–18 s at times, with CI-V quiet and the channel clear. Tuning of DV slow data speed stops here; 180 stays the default and 220 is the user's choice.

**UR/R1/R2 over CI-V.** The summaries reported R1 "W4DOC D" and R2 "W4DOC G" while the IC-9700's call-sign screen showed R1 and R2 blank (MAIN, VFO, DV, duplex off). The radio keeps R1/R2 while duplex is off, but neither shows nor sends them: with DUP− set, the same screen showed W4DOC D / W4DOC G, and with duplex off the ID-52 PLUS's RX history showed no repeater fields for the IC-9700's calls. CI-V `1F 01` returns the stored values either way. Since 0.3.6 the summary says when R1/R2 are stored but not sent, and the gateway note appears only when duplex can't be read (duplex on already holds a direct port).

## 2026-11-06: Test 3, call signs over CI-V (0.3.6)

**IC-9700: CI-V reads UR/R1/R2 and duplex correctly in VFO, memory and DR mode.** Every change on the radio was picked up; while sending was held (re-read every 10 s) the new reading arrived before the operator had clicked the marker. DR mode, FROM WX4GPB C:
- **Local CQ:** UR CQCQCQ, R1 WX4GPB C, R2 blank: what Aether DV requires for "this repeater only". Sending allowed.
- **Reflector > Use Reflector:** R2 WX4GPB G, held as "would reach the linked reflector".
- **Gateway CQ:** UR is a routing command ("/PP5DSTC", "/W4DOC C") with R2 on the gateway: blocked both times.

While sending was allowed, a change on the radio took up to 60 s to be noticed (the regular re-read), because with CI-V Transceive off the radio announces nothing. Since 0.3.7, a repeater port with CI-V re-reads the route before its first transmission after 20 s of quiet (not between the overs of one transfer), and holds the message if the route has changed.

## 2026-12-02/03: on air through WX4GPB C (0.3.7)

Procedure: [repeater-tests.md](repeater-tests.md). WX4GPB C (2 m, Stone Mountain), unlinked, with the trustee's permission. IC-9700 at home (CI-V, roof antenna); ID-52 PLUS first a few metres away on a J-pole in the front yard, then about a mile away on a mag mount at 5 W. Both radios in DR mode, Local CQ.

| Test | Result |
|---|---|
| R1, access check | WX4GPB C answers every over with a reply header: caller WX4GPB C, to KK4ODA, flag "UR?" (the IC-9700 shows "UR?: WX4GPB C"), no text. 1 of 4 checks counted it; two engine bugs hid the rest (fixed in 0.3.8). |
| R1, chat at home | Failed both ways: bit errors (below). |
| R2, route check | **Passed.** Use Reflector (R2 WX4GPB G) held a chat for 72 s and again for 70 s with no transmission; back on Local CQ it went out 1.3–5 s later. The once-a-minute re-read caught the second change before the chat was queued, so the pre-send re-read didn't decide that case; in R1 it read the route before each of four transmissions in about 0.05 s. |
| Forest, IC-9700 → ID-52 PLUS | **Passed.** The chat arrived intact. |
| Forest, ID-52 PLUS → IC-9700 | Failed: both frames arrived with bit errors. |

**Bit errors, not lost frames.** Every over arrived at about its full length, with single bits flipped and the odd byte dropped: `[SOB]` as `[sOB]`, `[EOB]` as `[EMB]`, `KK4ODA` as `KI4DA`. That is roughly 1 bad bit in 100–200. D-STAR voice corrects that and sounds clean; slow data has no error correction, so one bad bit fails the frame's checksum and the frame is dropped.
- **At home** the cause was desense: the receiving radio listens to the repeater output while the sending radio, a few metres away, transmits on the input 600 kHz below. The IC-9700 received only garbage from the ID-52 PLUS; the ID-52 PLUS received the IC-9700's frames with 1–5 errors each.
- **From the forest** the IC-9700 (85 W, X50) reached the ID-52 PLUS cleanly. The ID-52 PLUS (5 W, mag mount) did not reach the IC-9700 cleanly, and the errors were already on the repeater's output: about 1.2 s after each over the ID-52 PLUS heard the repeater still relaying it, and that echo had the same `[EMB]` as the copy at home. The uplink into the repeater was marginal.

**The IC-9700 holds XOFF long after hand-off through the repeater.** It accepted the burst within 0.01–1.1 s in three cases and after 4.5–29 s in five (simplex: within about 2 s). Against the ID-52 PLUS's reception times (clocks synced, about ±0.5 s), it keyed up about 1.4 s after hand-off for the forest chat, which it accepted only at 4.7 s, and about 3.9 and 7.4 s after hand-off for R1 checks 4 and 3 (accepted at 4.5 and 9.8 s). So part of the wait is the radio holding XOFF after its over, and part is a delay before key-up. CI-V showed nothing on the channel meanwhile. Not yet explained.

**Fixed in 0.3.8:**
- **Access check, repeated answers.** The engine dropped a received header identical to the previous one, so the repeater's second and later "UR?" replies didn't count. The repeat filter now resets with each of our transmissions.
- **Access check, late writes.** The 6 s answer window started at the estimated end of the over, so a check the radio took 4.5–10 s late ended before it was on the air. The window now starts when the radio has taken the whole burst.
- **Access check, call sign with SSID.** The repeater answers the radio's MY call (KK4ODA); a station named KK4ODA-1 now matches it too.
- **TX timing during long writes.** CI-V stays quiet while the radio takes a burst (bench Test 5b), so a radio that keyed during that time showed no key-up or air time. While a test is recording, the TX state (`1C 00`, nothing else) is now read twice a second during the write, and watched up to 40 s after hand-off.

**Next:** error-corrected frames between Aether DV stations, with a D-RATS compatible mode, are in [ADR-0010](adr/0010-error-correcting-link.md) (simulated: 98% of chat lines at 1% bit errors, against none as D-RATS). Repeat R1 from the forest with them, then R1, R3 and R4 with the ID-52 PLUS where it has a clear path to the repeater. Chat receipts with resends ([ADR-0011](adr/0011-chat-receipts.md)) are tested in the same run.

## 2026-12-04: TM-D750 from the forest through WX4GPB C (0.3.10)

The ID-52 PLUS (5 W) still didn't reach the repeater cleanly from the forest, so the laptop used the **Kenwood TM-D750** (50 W mobile) as KK4ODA-1, with `profile = "kenwood-tmd750"`, `mode = "slow"`, error-corrected frames and receipts. IC-9700 at home as before (CI-V, slow, Fast Data off). Both radios DR, WX4GPB C, Local CQ. The two summaries were aligned by their start times; both recorded the same 86 B over 0.15 s apart, so the clocks agree within about 0.2 s. Times below are the IC-9700's.

| Result | Evidence |
|---|---|
| The TM-D750 receives slow data | It received the IC-9700's chat lines and receipt in full (175, 173 + 88 B), 4 bytes corrected. Menu 618 = All. |
| The TM-D750 sends computer data **only in Data mode** | With Data mode off it took the bytes and never keyed. With Data mode on ([KEY], [F], [FROM]) it keyed. |
| The IC-9700 decodes the TM-D750's Data mode overs **with its own Fast Data off** | 172–173 B arrived in 0.3–0.4 s (slow data takes about 1.5 s for that), and decoded: 2 error-corrected frames, 2 packets restored after dropped bytes. |
| Chat both ways through the repeater, with receipts | The laptop's line: delivered on the first transmission, receipt 15 s after the line. The IC-9700's line: delivered after 2 transmissions (a receipt lost, below). |
| The TM-D750 can hold data before it keys | One 172 B receipt took 8.7 s to be accepted by the radio, with no XOFF; another took 1.4 s. |
| The IC-9700's XOFF hold through the repeater, again | Its chat line (2 overs) went out at 58 s and 73 s: the second over was held 14 s. The resend took 30 s to be accepted. |

**A receipt lost to a collision.** The IC-9700's line was 261 B in 2 overs. The laptop rebuilt it from the first over alone: 173 B is about 8 of the frame's 12 packets, and any 6 rebuild it and queued the receipt at 65 s, in the gap the IC-9700's XOFF hold left. The TM-D750 took the receipt at 73.7 s, exactly when the IC-9700's second over went out. The IC-9700 heard 19 B of garbage and a header with blank call signs. Its resend (120–150 s) drew a second receipt, which arrived at 153.5 s.

The small bursts the IC-9700 receives about 1 s after each of its own overs (5–19 B) are its own transmission's tail from the repeater, which relays about 1.2 s behind.

**Fixed in 0.3.11:** a radio port doesn't start a transmission while another station's error-corrected frame has overs to come. The decoder knows each frame's packet count, and the sender sends packets in index order, so a frame whose last packet hasn't arrived has more coming. The port waits for it, or for 30 s after the frame's latest packet, shown as **Another station is still sending**. Frames this station sent itself, heard back from the repeater, don't count.

**Next:** R1 from the forest again with the TM-D750 in Data mode. The bench tests in [bench-tests-tmd750.md](bench-tests-tmd750.md) are partly answered: K1 to K3 (receives slow data, sends only in Data mode) and the receive half of K4.

## 2026-12-06: Fast Data both ways through WX4GPB C, test F1 (0.3.11)

TM-D750 in the forest as KK4ODA-1 (Data mode, `mode = "fast"`, `piece_bytes = 180`) and the IC-9700 at home (Fast Data ON over CI-V, `mode = "fast"`, `piece_bytes = 180`), both DR on WX4GPB C, error-corrected frames, 1 send per chat line. The engines' clocks differ by about 25 s; the logs were aligned on the IC-9700's one-over transmissions.

| Result | Evidence |
|---|---|
| The TM-D750 decodes the IC-9700's Fast Data (the open half of K4) | 8 error-corrected frames received from the IC-9700, each burst arriving at once. Chat and receipts worked both ways. |
| The IC-9700 to TM-D750 direction is noisy, the other is clean | At the TM-D750: 54 of 75 packets corrected, 3 frames rebuilt with parity. At the IC-9700: 5 of 119 corrected, none needed parity. |
| The TM-D750 holds data before it keys | Write waits 0.2 to 20 s; XOFF held 20 s while it received. A chat line accepted 14.5 s after it was queued got its receipt 115 s after transmission, after the 45 s wait had given up (counted as delivered when it came). |
| The IC-9700 reports the TM-D750's Fast Data overs as voice | CI-V DV RX status said voice during each over. Second overs (86 B, 45 B) appeared as 0.2 to 0.3 s of "voice" 2 to 4 s after the first, with no bytes on the data port. 33.8 s of voice holds. |
| The IC-9700 often missed the TM-D750's second over | It heard 1 of 4 second overs of the file offer, rebuilt each copy from the first, and waited 67.4 s in all for the rest. |
| A 2 KB file did not get through | The offer went 4 times and the acknowledgement request 3 times (12 to 20 s timers). The IC-9700's answers took about a minute (voice holds, waits for the rest of frames, 38 s of XOFF while writing). Its queue grew to 8 overs; the operator cancelled after 140 s with 0 of 192 bytes received. |

**Fixed in 0.3.12:** a "voice" report up to 1 s long within 20 s of another station's data counts as that station's next over, and error-corrected packets that complete no new frame (resent copies, parity overs) count as data too: neither starts a voice hold. Through a repeater, file and form transfers wait 60 s for an answer before asking again (was 8 to 15 s for the session request, 12 s for acknowledgements).

**Next:** F1's file transfer again. Raise `receipt_wait_s` to about 120 on the TM-D750 through the repeater.

## 2026-12-07: IC-9700 slow to key through W4DOC C (0.3.13)

IC-9700 on firmware 1.50 through W4DOC C, Fast Data, error-corrected frames, CI-V Transceive ON. Two tests: **DATA Function** ([DATA] jack) on GPS/Weather, then back on DV Data. Both were slow, so that setting is not the cause.

| Result | Test 1 (GPS/Weather) | Test 2 (DV Data) |
|---|---|---|
| The radio held data on USB (B) | A burst was taken 175.9 s after hand-off; the next, 347 B in 2 overs, not within the 32 s left | 215 B in 2 overs taken 100.2 s after hand-off |
| Key-ups (0.6 to 0.9 s each) | 14.8, 39.2 and 52.2 s | First over 11.9 s after hand-off, second over 88 s after the first |
| XOFF | Only 0.3 s, at a key-up | Only 0.3 s, at the first key-up |
| Own over heard back from the repeater | 43 B, 0.1 s after key-down | 43 B, 0.1 s after key-down |

Key-up and key-down times are inferred from CI-V Transceive's frequency reports (the duplex shift), in pairs 0.6 to 0.9 s apart. CI-V polling pauses while a write is in progress, so the channel state during the waits was not recorded. For most of each wait the radio sent no XOFF and still did not read the port. On a quiet simplex channel in November it keyed 0.1 to 3.4 s after a write (Tests 5b/5c). On WX4GPB C in F1 it held writes up to 38 s. Cause unknown.

Chat lines stay **Queued** during such a wait: a line shows as sent only after the radio takes the whole write.

**Next:** with CI-V Transceive OFF (as the radio guide says), the same test through W4DOC C, then the same test on simplex. Watch the radio's RX indicator and S-meter while it waits.

**Fixed in 0.3.14:** `chat.history` now carries the receipt state, so reloading the chat (switching tabs) no longer turns **Waiting for receipt** or **No receipt** into plain **Transmitted**.

## 2026-12-08: the wait is in the PC, not the radio (0.3.14)

Same test with `dtr = true` and `rts = true`: one 264-byte burst in 2 overs took 133.6 s from hand-off to the end of the write, with only 0.4 s of XOFF. Raising DTR and RTS changed nothing.

The bytes waited in Aether DV, not in the radio. Up to 0.3.14 the serial port had a reader thread and a writer thread on one handle. serialport opens a Windows COM port for synchronous I/O, and Windows runs one call at a time on such a handle, even on a duplicate. The reader started a new read the moment the last one ended, so the writer could wait minutes for its turn. When the bytes did get through, the radio keyed at once, as it did on text pasted from PuTTY. The CI-V port has always used one thread, and it never waited. wezterm's serial code and kioto-serial describe the same Windows behaviour. Linux and macOS do not serialize these calls, which is why the pseudo-terminal tests never showed it. The holds of up to 38 s on WX4GPB C in F1 and the "radio held data on USB (B)" row above are the same fault.

**Fixed in 0.3.15:** one thread owns the data port and takes turns: it reads for at most 10 ms, then writes whatever is waiting. A write now starts within 10 ms of hand-off.

## 2026-12-08: 0.3.15 through W4DOC C, IC-9700 and TM-D750

Both stations ran 0.3.15 on Windows. The fix worked: every IC-9700 write reached the radio in 0.01 to 0.02 s (multi-over bursts: 1.65 and 3.08 s, the planned gaps between overs), and it keyed 0.04 to 0.30 s after hand-off. A file transfer from the TM-D750 completed. (The D750 station's clock started 24.2 s after the IC-9700's; times below are on the IC-9700's clock.)

| Result | Measured |
|---|---|
| IC-9700 key-up | mean 0.14 s, max 0.30 s (5 single overs) |
| IC-9700 multi-over bursts at the D750 | 2 of 2 whole (572 B in 3 overs, 261 B in 2) |
| D750 multi-over bursts at the IC-9700 | 2 of 6 whole. The later overs of the 343, 264 and 265 B bursts were lost; 996 of the file's 1588 B arrived |
| Receipts from the IC-9700 | 30.0 s after the D750's line, twice (rx 41.0, tx 71.0; rx 277.1, tx 307.1) |

The receipts waited for overs that never came. The D750's line was rebuilt from its first over, but its last packet was in the lost second over, so the IC-9700 held its own transmissions for the full 30 s incoming wait. That wait dated from the Windows write delays. The receipt had also waited 10 s for a reply to ride on.

**Fixed in 0.3.16:** the incoming wait is 6 s and the ride time 2 s. A receipt should now go out about 4 to 10 s after the line arrives.

**Open:** why the TM-D750's later overs are lost through W4DOC C while the IC-9700's arrive. The D750 has no CI-V, so its key-up and air times are not recorded. The D750 is in a truck with a tribander, so its path to the repeater is weaker than the IC-9700's roof antenna, but all 9 of its first overs arrived. The likely cause is the repeater's reply to each over: Aether DV wrote the next over 0.4 s after the last one's estimated end, and one reply from W4DOC C began about 2.6 s after an over. The IC-9700 holds data written while it receives (bench Test 1, reverse); the D750 may drop it.

**Changed in 0.3.17:** through a repeater or reflector the gap between overs is 3.5 s (`piece_gap_ms` under `[port.route]`; direct ports keep 0.4 s).

## 2026-12-08: 0.3.17 through W4DOC C, and an engine crash

The 3.5 s gap between overs worked for the IC-9700: all 8 of its multi-over sends reached the TM-D750 whole, and receipts went out 2.3 to 6.0 s after a line (about 5.5 s from the D750). From the D750, all 1588 B of the 8-over file arrived, but the D750 sometimes held an over and sent it with the next write: overs 2+3 and 4+5 of the file arrived as one transmission each, the 44 B last over of a 263 B line came 11 s late with the next message, and the 113 B fourth over of a 739 B line was lost. The cause is unproven (the D750 has no CI-V); it may hold data that arrives while it receives the repeater's reply.

A second test with `piece_gap_ms = 6000` on the D750 ended when both engines stopped. The D750's console log shows a panic in the position scanner at `aether-geo/src/lib.rs:556`: a damaged byte after a `$G…*hh` sentence became U+FFFD and the scanner sliced inside it. The IC-9700's log was overwritten on restart; it probably failed the same way.

**Fixed in 0.3.18:** the scanner checks every slice, the app shows why its engine stopped, and the previous console log is kept.

**Next:** repeat the D750 multi-over test with `piece_gap_ms = 6000` on the D750 only. If overs are still held, set `piece_bytes = 400` instead.

## 2026-12-09: C1 against D-RATS through its own ratflector (0.3.22)

Setup: one Windows PC (HAM-MiniPC). Aether 0.3.22 as KK4ODA and D-RATS at commit d0e7a39 (`0.4.2.dev8`, MSYS2 UCRT64, Python 3.14) as WD5EMA, both connected to `d-rats_repeater.py` on 127.0.0.1:9000. `aetherdv-bench --port net --peer WD5EMA --rounds 50`, all five tests, 3 s between tests.

| Test | n | ok | Success | Median s | p90 s | Goodput B/s (median) |
|---|---|---|---|---|---|---|
| ping | 50 | 50 | 100 % | 1.6 | 2.1 | |
| version | 50 | 50 | 100 % | 1.8 | 2.6 | |
| file1k | 50 | 50 | 100 % | 7.5 | 8.4 | 140 |
| file10k | 50 | 50 | 100 % | 14.8 | 17.0 | 693 |
| form (ICS-213) | 50 | 50 | 100 % | 7.7 | 8.8 | |

- **All 250 exchanges passed.** The D-RATS log agrees: 150 transfer sessions completed (100 files, 50 forms in its Inbox) and 50 version requests answered, with no tracebacks, broken blocks or checksum failures. D-RATS never resent a block. Report: [c1-ratflector-2026-12-09.json](phase-c/evidence/c1-ratflector-2026-12-09.json).
- **Aether resent blocks in 9 of 100 files**: 1 of the 1 KB files (1 retry) and 8 of the 10 KB files (14 retries). Every one completed. The likely cause is D-RATS's pre-transmit wait (next item) delaying its ACKs past Aether's retransmit timer; the Aether support bundle would confirm it.
- **D-RATS paces the transfers.** Before each of its 804 transmissions it waited a random 0.5 to 2.0 s (mean 1.2 s), on a network port as on a radio. That wait, not the path or Aether, sets the times above: a 1 KB file needs about four D-RATS transmissions.
- **D-RATS status** arrives after each ping reply and is shown as `status: Online, "Online (D-RATS)"`.
- **An earlier run stopped at round 5.** D-RATS closed while receiving the fifth form, and everything after it timed out. D-RATS left nothing in `debug.log` and Windows logged no crash, so it exited rather than crashed; the cause is unknown. It did not happen again in the 50 rounds above, with D-RATS's console saved to a file.
- **Setup finding.** A new D-RATS install has a network port pointing at `ref.d-rats.com`, which does not resolve. Until it pointed at the local ratflector, D-RATS heard nothing from Aether ([Ratflectors](ratflectors.md)).


## 2026-12-10: TM-D750 in the truck through W4DOC C, receipts one way only (0.3.26)

TM-D750 as KK4ODA-1 (Fast Data, `piece_gap_ms = 6000`, 220-byte transmissions) and the IC-9700 at home as KK4ODA (Fast Data, CI-V, the default 3.5 s gap), both on W4DOC C. One chat line each way. The summaries' start times are 17.0 s apart; on that offset the IC-9700's 218 B over reached the D750 0.1 to 0.2 s after the IC-9700's key-down, so the clocks agree to a few tenths of a second. Times below are the IC-9700's.

| Result | Evidence |
|---|---|
| IC-9700 to D750: line and receipt arrived | The 218 B line went in one over at 26.8 s. The D750 wrote its 183 B receipt 3.9 s after the line arrived; the IC-9700 received it at 33.6 to 33.9 s. |
| D750 to IC-9700: line arrived, receipt lost | The 265 B line went in two overs, 200 B and 65 B. The IC-9700 rebuilt it from the first over, without parity packets, at 48.3 s. |
| The receipt collided with the D750's second over | The D750 wrote its second over 7.14 s after the first (1.13 s air estimate plus the 6.0 s gap), at 53.4 s. The IC-9700's CI-V sensed the D750's earlier overs 1.2 and 1.5 s after it wrote them, so it keyed at about 54.6 to 54.9 s. The IC-9700 waited 6.0 s after the line's last packet for the rest, then keyed its 176 B receipt at 54.34 s, on the air until 55.14 s. |
| The D750 heard 65 B of the receipt | At 55.1 s, the end of the receipt's over. The receipt is 8 packets, and any 4 rebuild it; 65 B holds at most 3. The IC-9700 never received the D750's second over. |

Only the D750's line needed a second over, so only the D750 was answered while it was still sending. With the default 3.5 s gap its second over would have started about 4 s after the first ended, inside the IC-9700's 6 s wait. The 6 s gap was the next step proposed on 2026-12-08, on the D750 only. With one station on a longer gap, the other's answers land on its later overs. This test doesn't show whether the D750 still holds or loses its later overs, because the IC-9700 was transmitting when the second over went out.

**Fixed in 0.3.27:** a port waits for the rest of another station's frame for its own gap between overs plus 2.5 s, and at least 6 s. That is 6 s with the defaults and 8.5 s with `piece_gap_ms = 6000`. A receiver can't know the sender's gap, so set the same `piece_gap_ms` on every station on the repeater.

**Next:** on 0.3.26, remove `piece_gap_ms` from the D750 and repeat. From 0.3.27, the 6 s gap test needs `piece_gap_ms = 6000` on both stations. Use a line long enough for two overs (more than about 220 B on the wire, as here).
