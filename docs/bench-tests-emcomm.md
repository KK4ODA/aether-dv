# Bench tests: receipts, relays and the ICS-309 log

For Aether DV 0.3.25 or later. Until 0.3.25 is released, use a build of the branch `feat/emcomm`. Nine tests, about 2 hours in all, with the IC-9700 and the ID-52 PLUS on simplex and a private ratflector. Tests EM5 and EM9 also need a D-RATS station.

Each feature below was tested only in simulation (`crates/aetherdv/tests/delivery.rs`, `relay.rs`, `log.rs`). These tests answer what simulation cannot:

| Test | Question | Covers |
|---|---|---|
| EM1 | Does an ICS-213 sent over RF become **Delivered**, and how long after **Handed off**? | ADR-0012 |
| EM2 | Does a file sent over RF show **Delivered** in Transfers? | ADR-0012 |
| EM3 | Do receipts work when the ports are in **D-RATS compatible mode**? | ADR-0012 |
| EM4 | Is a lost receipt recovered by asking? (optional) | ADR-0012 |
| EM5 | Does D-RATS accept a message carrying the receipt request, and ignore receipt frames? | ADR-0012, C1 |
| EM6 | Does a relay carry a message from the ratflector to RF and return the receipt? | Note 13 §2.4 |
| EM7 | The same, from RF to the ratflector | Note 13 §2.4 |
| EM8 | Do the relay's size and hourly limits hold messages on RF? | Note 13 §2.4 |
| EM9 | Does the ICS-309 match what happened, and print cleanly? | ICS-309 log |

---

## Part A: Preparation

### A1. Three engines

The tests use the two engines from `docs/bench-tests.md` Part A and a third engine with no radio. The third engine plays a station that has internet but cannot hear the radios, such as a county office.

| Engine | Station call | Ports | Address |
|---|---|---|---|
| IC-9700 | `KK4ODA` | IC-9700 and the ratflector `net` | 127.0.0.1:7373 |
| ID-52 PLUS | `KK4ODA-1` | ID-52 PLUS only | 127.0.0.1:7374 |
| Office | `KK4ODA-2` | the ratflector `net` only | 127.0.0.1:7375 |

The ID-52 PLUS engine must not be on the ratflector. If it were, the relay would hear it there and send over the internet instead of RF.

Use the private ratflector from test C1 (`docs/ratflectors.md`, "Running your own"). Do not use a public ratflector: the relay tests send messages between call signs that are not on the air.

### A2. Configuration of the third engine

Create `C:\AetherTest\office\office.toml`, with the ratflector's address and port:

```toml
callsign = "KK4ODA-2"
db = "aether.db"
api_listen = "127.0.0.1:7375"

[[port]]
kind = "ratflector"
name = "net"
host = "192.168.1.20"
tcp_port = 9000
```

Start it from PowerShell, and define a short command for it, as for the ID-52 PLUS in `docs/bench-tests.md` A5:

```powershell
cd C:\AetherTest\office
& "<AetherDV folder>\aetherdv.exe" --config office.toml
```

```powershell
function aof { & "<AetherDV folder>\aetherdv-cli.exe" --api 127.0.0.1:7375 --token-file C:\AetherTest\office\aetherdv.token @args }
```

In the IC-9700 app, add the same ratflector under **Ratflectors** and name it `net`.

### A3. First contact

1. From the IC-9700 app, chat to `KK4ODA-1` on the IC-9700 port. It should show **Delivered**.
2. `a52 send ID-52PLUS KK4ODA hello` must appear in the IC-9700 app.
3. `aof send net KK4ODA hello` must appear in the IC-9700 app under the `net` tab.
4. `aof stations` must not list `KK4ODA-1`.

Record every test with **Diagnostics**, **Radio test** on the IC-9700 engine and `a52 test start` on the ID-52 PLUS engine (`docs/bench-tests.md` Part B).

---

## Part B: The tests

### EM1. ICS-213 receipt over RF

1. In the IC-9700 app: **Messages**, **New ICS-213**. **Send to station (callsign)** `KK4ODA-1`, **Send via** the IC-9700 port, subject `EM1-1`, a two-line message. **Send**.
2. Watch the **Delivery** panel. Write down the time of **Handed off** and of **Delivered**.
3. Repeat 4 more times (`EM1-2` to `EM1-5`).
4. Send 5 the other way:

   ```powershell
   a52 ics213 KK4ODA "EM1-6" "Shelter A needs 40 cots"
   a52 msg-send <id> ID-52PLUS
   a52 msg <id>
   ```

**Pass:** all 10 reach **Delivered**. The timeline names the receiving station (`stored by KK4ODA-1`) and the time. **Send back:** the 10 pairs of times. The gap is one transmission on slow data, so expect a few seconds.

### EM2. File receipt over RF

1. Make a text file of about 2 KB, `em2.txt`.
2. In the IC-9700 app, **Chat**, tab **KK4ODA-1**, **Send file…**, choose `em2.txt`.
3. In **Transfers**, the state goes to **Handed off**, then **Delivered**. Hover over **Delivered** to see the station and time.
4. Repeat 2 more times.

**Pass:** 3 of 3 show **Delivered**. **Send back:** the transfer times from **Transfers**.

### EM3. Receipts in D-RATS compatible mode

1. Turn on **D-RATS compatible mode** on both radio ports: in the IC-9700 app under **Frame format** in the port panel, and with `a52 link ID-52PLUS drats` on the ID-52 PLUS engine.
2. Repeat EM1 steps 1 and 2 three times, and EM2 once.
3. Turn **D-RATS compatible mode** off again on both (`a52 link ID-52PLUS ecc`).

The message and the file go as plain D-RATS frames. The receipt is always sent error-corrected, as chat receipts are, because only an Aether DV station asks for one.

**Pass:** 4 of 4 reach **Delivered**. **Fail** looks like: messages stay at **Handed off**, and the receiving engine's log has `delivery frame to KK4ODA not sent`. Send a support bundle from both engines.

### EM4. A lost receipt (optional)

This needs a way to make the receipt collide. Use the TM-D750 on the same simplex frequency in voice mode.

1. Send an ICS-213 from the IC-9700 to `KK4ODA-1`.
2. As soon as the message shows **Handed off**, key the TM-D750 for 3 seconds. Click the **Keyed voice** marker.
3. If the message still reaches **Delivered** within a few seconds, the receipt got through; try again with a longer key-up.
4. If it stays at **Handed off**, wait. With the default receipt wait (45 s) the IC-9700 asks after 90 s, again after 180 s, then after 360 s.

**Pass:** the message reaches **Delivered** after a question. The IC-9700 log shows `no receipt yet from KK4ODA-1 for …; asking (1 of 3)`. **Send back:** the radio test summaries from both engines.

### EM5. D-RATS station (with the D-RATS operator)

On the private ratflector, with a D-RATS 0.4.2 station, here called `W4DRS`.

1. From the IC-9700 app, send an ICS-213 to `W4DRS` on `net`.
2. The D-RATS operator opens it in the form view and as printable HTML. Check that all fields are right and D-RATS shows no error.
3. It must stay **Handed off** in Aether DV: D-RATS sends no receipt.
4. The D-RATS operator sends a file and an ICS-213 to `KK4ODA`. Aether DV sends a receipt for the file, because the file came over the internet. D-RATS should ignore it.
5. The D-RATS operator checks the D-RATS event log and debug log (`debug.log` in the D-RATS settings folder) for errors around the time of step 4.

**Pass:** D-RATS shows the form correctly, and its logs show no error or exception from the receipt frame. **Send back:** the D-RATS `debug.log`, a screenshot of the form in D-RATS, and a support bundle from the IC-9700 engine with captures.

### EM6. Relay: ratflector to RF

The office (`KK4ODA-2`) sends to the ID-52 PLUS through the IC-9700. Only the IC-9700 engine hears both.

1. Turn relaying on at the IC-9700: **Messages**, **Relay**, tick **Relay messages for other stations**, **Save**. Or `aetherdv-cli relay on` against that engine.
2. Send one message through the relay while the ID-52 PLUS engine is running:

   ```powershell
   aof ics213 "KK4ODA;KK4ODA-1" "EM6-1" "Water at the school is safe to drink"
   aof msg-send <id> net
   ```

3. `aof msg <id>` shows **handed_off** with hop `KK4ODA`. The IC-9700 sends the message on RF at once, because it heard KK4ODA-1 in A3. `a52 messages inbox` lists it, from `KK4ODA-2`.
4. `aof msg <id>` then shows **delivered**, hop `KK4ODA-1`. In the IC-9700 app, the relayed copy is in **Sent** as **Delivered**, marked **Relaying for KK4ODA-2**.
5. Now stop the ID-52 PLUS engine (Ctrl+C) and send `EM6-2` the same way.
6. The IC-9700 tries to send it on RF and gets no answer. Write down how long the transfer takes to fail. The message then stays **Queued** in the IC-9700's **Outbox** with "the last try failed; waiting for KK4ODA-1 to be heard again". The IC-9700 must not try again while the ID-52 PLUS stays silent: watch it for 5 minutes.
7. Start the ID-52 PLUS engine and send any chat: `a52 send ID-52PLUS KK4ODA here`. The IC-9700 sends EM6-2 on RF, and the office sees **delivered**.

**Pass:** steps 3, 4, 6 and 7 happen as described. **Send back:** `aof msg <id>` for both, `a52 msg <id>` for both (the xml shows the path), the time from step 6, and the radio test summaries.

### EM7. Relay: RF to ratflector

The reverse: the ID-52 PLUS reaches the office through the IC-9700.

```powershell
a52 ics213 "KK4ODA;KK4ODA-2" "EM7" "Generator at the shelter needs fuel"
a52 msg-send <id> ID-52PLUS
a52 msg <id>
```

**Pass:** `aof messages inbox` lists it, and `a52 msg <id>` shows **delivered** with hop `KK4ODA-2`. The receipt crossed from the ratflector to RF at the relay.

### EM8. Relay limits on RF

1. At the IC-9700: `aetherdv-cli relay perHourRf=1 maxRfBytes=512` (or set the same in **Relay**).
2. From the office, send two short messages through the relay to `KK4ODA-1`, as in EM6 step 3.
3. The first goes on RF. The second stays **Queued**, and the IC-9700 log says `the relay limit of 1 messages an hour on radio ports is reached`.
4. Cancel the second at the IC-9700: select it in **Outbox**, **Cancel**.
5. Send one message of about 1 KB (paste a long text into the message). It stays **Queued** with `over the relay limit of 512 bytes for radio ports`. Cancel it.
6. Put the limits back: `aetherdv-cli relay perHourRf=10 maxRfBytes=8192`.

**Pass:** the limits hold as described, and **Cancel** marks both messages **Failed**. The office copies stay **Handed off**.

### EM9. ICS-309 log

On the IC-9700 engine, after the tests above.

1. **Log**, **Period**: **Today since midnight**, **Port**: **All ports**.
2. Check that the list has the chat, EM1 to EM8 messages, and the files. Relayed messages show `Relayed:` before the subject, `KK4ODA-2` under **From**, and `KK4ODA-1 via KK4ODA` under **To**.
3. Fill in **Incident name** `Bench EM`, your name, and **Prepared by**. Click **Save ICS-309**.
4. Open the `.html` file in a browser and print it to PDF. Open the `.csv` file in a spreadsheet.

**Pass:** each test message appears once with its state, the times match the Delivery timelines, and the printout has 25 lines a page with blank lines on the last page. **Send back:** the `.html`, the PDF and the `.csv`.

---

## Part C: What to send

- The radio test summaries from EM1 to EM8, from each engine that ran one.
- The outputs named under each test.
- A support bundle with captures from the IC-9700 engine (`aetherdv-cli bundle captures`).
- For EM5: the D-RATS `debug.log`.
- Any step where the app said something this guide did not predict, with the time.
