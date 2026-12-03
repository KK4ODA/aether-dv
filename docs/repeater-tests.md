# Repeater tests: IC-9700 and ID-52 PLUS through WX4GPB C

For Aether DV **0.3.7 or later**, on air with the trustee's permission. Four tests, about 1 to 1½ hours including setup. Run them off-peak, with module C **unlinked** from any reflector.

The setup is the same as for the [bench tests](bench-tests.md): the IC-9700 on the mini PC as KK4ODA, with CI-V, and the ID-52 PLUS on the second PC as KK4ODA-1, without CI-V. Both radios now work through WX4GPB C instead of simplex, so every transmission reaches the other station only through the repeater.

What the tests answer (IDs from [`docs/10`](10-repeater-operation.md) §7):

| Test | Question | ID |
|---|---|---|
| R1 | Does the repeater relay Aether DV data, and what does it send back after each over? | HW-R5, HW-R6 |
| R2 | Does the route check hold data on the air when the radio is set for the gateway, and release it when the radio is put right? | HW-R1 (second half) |
| R3 | Does data wait for voice on the repeater, on a radio with CI-V and on one without? | HW-R3, HW-R4 |
| R4 | How long do a file and a message take through the repeater, within the air-time budget? | HW-R10 |

R1 and R2 matter most. If time is short, do those.

## Before the day

**Ask the trustee:**
1. Which controller and gateway WX4GPB runs: Icom (ID-RP2C, with RS-RP3C or ircDDBGateway) or MMDVMHost.
2. Whether module C will be unlinked during the test, and who unlinks it. Don't unlink or link it yourself unless the trustee asks you to.
3. The repeater's time-out timer, if set.
4. Whether they can keep the gateway's log or last-heard list for the test window. It shows whether local traffic reaches the gateway, and how.
5. A time that suits them. Aether DV's courtesy rules keep data to at most 25 % of any 10 minutes, but voice users still hear the data overs as short silent transmissions.

**On both computers:**
- Install 0.3.7. **Diagnostics** shows the version at the top; **Check for updates** there offers it.
- Sync the clock: Windows **Settings > Time & language > Date & time > Sync now**. The two summaries are compared by time, so a clock off by a few seconds hides the repeater's delay.
- On the IC-9700 computer, make a 2 kB file of random bytes. Text compresses to almost nothing (bench Test 5 sent 2 kB of text as 180 bytes), so it says little about throughput. In PowerShell:

  ```powershell
  $b = New-Object byte[] 2000; (New-Object Random).NextBytes($b); [IO.File]::WriteAllBytes("C:\AetherTest\random2k.bin", $b)
  ```

## Setup on the day

### Radios

**Both radios:** DV mode, **DR**, select **WX4GPB C**, then **Local CQ**. This sets UR = `CQCQCQ`, R1 = `WX4GPB C`, R2 = blank, and the repeater's offset. Use the lowest power that opens the repeater cleanly. Everything else stays as in bench-tests A4: DV Data TX = **Auto**, Fast Data **OFF**, GPS TX **OFF**, IC-9700 CI-V Transceive **OFF**.

**Check by voice first.** Key each radio and say your call sign. The other radio should show the call and `WX4GPB C` as the repeater, and you should hear the audio through it. If one side doesn't reach the repeater, raise its power one step.

With the radios a few metres apart, one transmitting on the input can desensitise the other a little. If the voice check is clean, ignore it.

### Configuration

**`C:\AetherTest\ic9700\ic9700.toml`:** add these lines directly under the `[port.civ]` block (CI-V stays on for all four tests):

```toml
[port.route]
via = "repeater"
repeater = "WX4GPB C"
scope = "repeater"
```

**`C:\AetherTest\id52\id52plus.toml`:** add the same four lines directly under the ID-52 PLUS `[[port]]` block.

Restart both engines.

### Checks

**IC-9700:** click its plate in the top bar.
- **Route** should say **Route OK. Read from the radio.** The Radio and Needed columns both show UR `CQCQCQ`, R1 `WX4GPB C`, R2 blank.
- **Channel** should say "Data and voice are detected from the radio (CI-V)", with an air-time meter of 0 of 150 s.
- If the plate says **Radio set for another route**, the table shows which call sign differs. Put the radio back on Local CQ and click **Check the radio again**.

**ID-52 PLUS:** click its plate. It says **Confirm the route**, because this radio can't report its call signs. Check the radio's screen (UR CQCQCQ, R1 WX4GPB C, R2 blank), then click **The radio matches**. The confirmation lapses after 30 minutes without sending, and when the engine restarts; confirm again when the plate asks.

**Announce the test** by voice from the IC-9700, for example: "KK4ODA testing data through WX4GPB C for about an hour, with the trustee's permission. Break at any time." If anyone calls during a test, click **Pause sending** on both plates, answer by voice, and **Resume sending** afterwards. Note the interruption with a marker.

## Test R1: Repeater access and first contact (HW-R5, HW-R6)

1. Start a radio test on **both** engines: "Test R1 access".
2. **IC-9700:** plate > **Repeater access** > **Check access**. The radio keys for about a second.
   - Watch the IC-9700's display just after the over. Note anything it shows (a reply call sign, `RPT?`, `UR?`, or nothing) with a marker.
   - After about 6 seconds the panel shows the result. On an Icom controller, "no acknowledgement from the repeater" is the expected result: those controllers reply only when they refuse to relay. An MMDVMHost repeater with acknowledgements on shows **Acknowledged**, with BER and link.
3. **IC-9700 > Chat:** To = `KK4ODA-1`, "hello through WX4GPB C". The ID-52 PLUS should receive it about 1 to 2 seconds after the IC-9700 unkeys.
4. **ID-52 PLUS > Chat:** reply to `KK4ODA`, "hello back through WX4GPB C".
5. Wait 30 seconds, **Finish test** on both, and paste both summaries.
6. If the trustee offered the gateway log, ask for the entries for KK4ODA during this window. Public last-heard pages (ircDDB, dstarusers.org) may also list KK4ODA via WX4GPB C. A screenshot is enough.

**What the results mean:** the access check's result and your display note tell us whether WX4GPB acknowledges overs. The IC-9700 summary times each over from its own transmit state. The ID-52 PLUS summary times each reception, so the gap between the two is the repeater's delay from input to output (HW-R5). An entry for KK4ODA in the gateway log with no data is the "heard" notice expected from an Icom controller for local traffic (HW-R6).

## Test R2: Route check on the air (HW-R1)

**Only with module C unlinked.** In this test the IC-9700 is set for the gateway on purpose, and Aether DV must keep data off it. If the check failed, data would go to the gateway. On an unlinked module it goes no further, but on a linked one it would reach the reflector.

1. Start a radio test on **both** engines: "Test R2 route check".
2. **IC-9700:** in DR mode on WX4GPB C, select **Use Reflector** (Icom's name for R2 = `WX4GPB G`). Click **Changed a radio setting**.
3. Click **Check the radio again** in the IC-9700's plate. The plate should turn amber: **Radio set for another route**, with R2 `WX4GPB G` against blank.
4. **IC-9700 > Chat:** To = `KK4ODA-1`, "R2 test one". It should show **Queued**. Watch the IC-9700's TX indicator for 20 seconds: it must **not** key. Type a marker: "held, no TX" or "transmitted".
5. Put the IC-9700 back on **Local CQ**. Click **Changed a radio setting**. Don't click **Check the radio again**: while sending is held, Aether DV re-reads the radio every 10 seconds by itself. Within about 10 seconds the plate should go green, and "R2 test one" should go out and reach the ID-52 PLUS.
6. **Pre-send check.** Leave both radios idle for at least **30 seconds**. Then:
   1. On the IC-9700, select **Use Reflector** again, and click **Changed a radio setting**. Don't click anything in the plate.
   2. Within 10 seconds of the change, send "R2 test two" to `KK4ODA-1`.

   The IC-9700 must **not** key. Before the first transmission after a quiet spell, Aether DV reads the radio's call signs again, sees R2, and holds the chat. Type a marker: "held, no TX" or "transmitted".
7. Put the radio back on **Local CQ** and click **Changed a radio setting**. "R2 test two" should go out within about 10 seconds.
8. Wait 30 seconds, **Finish test** on both, and paste both summaries.

**What the results mean:** "held, no TX" in steps 4 and 6 means the route check keeps data off the gateway on the air. The summaries also show whether the ID-52 PLUS received anything while the IC-9700 was held: it must not.

## Test R3: Voice on the repeater (HW-R3, HW-R4)

Each radio talks through the repeater while the other has data to send. The IC-9700 senses voice over CI-V. The ID-52 PLUS has no CI-V, so it can rely only on the radio's own behaviour.

**Part A: the IC-9700 sends while the ID-52 PLUS talks.**
1. Start a radio test on **both** engines: "Test R3 voice".
2. **ID-52 PLUS:** key voice and talk (or count) for about **15 seconds**. Click **Keyed voice** on the IC-9700's card when it starts.
3. About 5 seconds in, send from the IC-9700 to `KK4ODA-1`: "R3 test one during voice". The plate should say **Voice on the channel**, and the chat **Queued**.
4. Release the ID-52 PLUS's PTT. Click **Voice ended** on the IC-9700's card.
5. Expected: the plate says **Waiting after voice until** a time about 10 seconds after the voice ended. That gap leaves room for a reply. The IC-9700 sends 1.5 to 3 seconds after that time.

**Part B: the ID-52 PLUS sends while the IC-9700 talks.**
1. Wait 20 seconds after Part A's chat arrives.
2. **IC-9700:** key voice and talk for about **15 seconds**. Click **Keyed voice** on the ID-52 PLUS's card.
3. About 5 seconds in, send from the ID-52 PLUS to `KK4ODA`: "R3 test two during voice".
4. Watch the ID-52 PLUS's TX indicator and type what you saw on its card: "ID-52 transmitted during voice", "ID-52 waited until the voice ended", or "ID-52 never transmitted".
5. Release the IC-9700's PTT and click **Voice ended** on the ID-52 PLUS's card.
6. Wait 30 seconds, **Finish test** on both, and paste both summaries.

**What the results mean:** Part A measures the IC-9700's voice sensing on a repeater's output, including the repeater's own tail. Part B shows what a radio without CI-V does on a repeater. On simplex the ID-52 PLUS waited for the voice to end (bench Test 1). If it waits here too, Aether DV can rely on the radio for the first protection. If it transmits during voice, it doubles a voice user, and radios without CI-V need **Pause sending** during voice contacts.

## Test R4: File and message (HW-R10)

1. Start a radio test on **both** engines: "Test R4 file".
2. **IC-9700 > Chat**, on the **KK4ODA-1** tab: **Send file…**, pick `C:\AetherTest\random2k.bin`, **Send**.
3. Open the IC-9700's plate and watch the air-time meter. The file goes as about 17 overs of 2 seconds each, with gaps of at least 2.5 seconds between them. Expect about 3 minutes: 5 kB of random bytes took 322 s on simplex, and the repeater path leaves longer gaps.
4. When the file has arrived, **ID-52 PLUS > Messages > New ICS-213** to `KK4ODA`: a short subject and two lines of message. **Send** it through ID-52PLUS.
5. When the IC-9700 shows the message received, wait 30 seconds, **Finish test** on both, and paste both summaries.

**Optional, only if the channel stays quiet:** send the file four more times in a row from the IC-9700. Near 150 seconds of air time in 10 minutes, the air-time limit holds sending until older overs age out: the meter fills, and the plate says **Courtesy pause until** a time. This takes about 10 minutes of repeater time; skip it if anyone else is on.

**What the results mean:** the summaries give each over's air time, the gaps the repeater path leaves, and the total time. They tune the repeater timing values (HW-R10), which so far come from simplex and simulation.

## After the tests

1. Announce the end by voice: "KK4ODA test complete, thanks to the WX4GPB trustee."
2. In both `.toml` files, put `#` in front of the four `[port.route]` lines (or delete them) before going back to simplex. A port with `[port.route]` expects a repeater.
3. Restart both engines.

## If something goes wrong

| Symptom | Likely cause | Fix |
|---|---|---|
| Chat stays **Queued** and the plate is amber | The radio isn't on Local CQ for WX4GPB C | Click the plate; the table shows which call sign differs |
| ID-52 PLUS plate asks to confirm again | 30 minutes without sending, or the engine restarted | Check the radio's screen, then **The radio matches** |
| The radio keys but the other side receives nothing | Not reaching the repeater, or the module is linked and busy | Voice-check again; raise power one step; check the radio's display after the over |
| Radio shows `RPT?` after an over | The repeater refused to relay: wrong R1, or relay limited to registered call signs | Check R1; ask the trustee whether KK4ODA is registered |
| Plate says **Courtesy pause until** a time, with the air-time meter full | The 25 % air-time limit (150 s per 10 minutes) | Wait; the meter shows when it frees up |

Anything else: click **Something went wrong** on the test card, type what you saw, finish the test, and paste the summary.

## Checklist of what to send

- [ ] Trustee's answers (controller and gateway, time-out timer, link state during the test)
- [ ] Test R1 summaries (both), the IC-9700 display note, and the gateway log or a last-heard screenshot if available
- [ ] Test R2 summaries (both) and your "held, no TX" markers
- [ ] Test R3 summaries (both)
- [ ] Test R4 summaries (both)
