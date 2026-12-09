# Bench tests: profiles, packet, HF and FM modems, MT63 text

For the first release with **Station** (the version after 0.3.25); until then, a build of the branch `feat/profiles-and-ports`. Six tests. Each feature was tested only in simulation (`crates/aetherdv/tests/packet.rs`, `rpmi.rs`, `text.rs`, `ratflectors.rs`, and `profile.rs`'s unit tests), so these answer what simulation cannot. Do them in any order; PT1 first if you do only one.

| Test | Question | Validation ID (design note 14 §6) |
|---|---|---|
| PT1 | Can a new operator make a profile and start the engine without touching a file? | — |
| PT2 | Do two Aether DV stations exchange chat, a message and a file over FM packet, through Direwolf and Soundmodem? | PP-2 |
| PT3 | Do D-RATS and Aether DV read each other on packet? | PP-1 |
| PT4 | Do two Aether DV stations exchange a message, a file and receipts through Aether HF on HF? | PP-3 |
| PT5 | The same through VARA FM, if you have it | PP-4 |
| PT6 | Does flmsg read Aether DV's MT63 ICS-213, and Aether DV read flmsg's? | PP-5 |

Record each test with **Diagnostics**, **Radio test**, and send the summaries, the outputs each test names, and a support bundle with captures.

---

## PT1. A profile from nothing

On the Windows computer, with no engine running.

1. Open **Station**. Under **New profile**, enter **Profile name** `Bench new` and your **Call sign**, and click **New profile**.
2. Choose **D-STAR radio** and click **Add port**. Fill in **Data port** and **Radio** for the IC-9700 from **Radio Setup**, and the **CI-V port**. Click **Done**.
3. Click **Save and start**. The engine starts, and the IC-9700's plate appears.
4. In **Station**, change **Receipt wait (s)** to 30, and click **Save and restart**.
5. Open your existing `ic9700.toml` with **Folder** and **Show profiles** (its folder), **Edit** it, change nothing, and **Save**. Open the file in Notepad: every comment must still be there.
6. **Duplicate** it as `ic9700 copy`, then **Rename** the copy to `ic9700 test`.
7. Under **Ratflectors**, add a ratflector, then **Disable** it. Close and open the profile in **Station**: the ratflector is there with **Disabled** ticked.

**Pass:** each step works with no file edited by hand, and step 5 leaves the file's text unchanged. **Send back:** `Bench new.toml`, and anything the app said that you did not expect.

## PT2. FM packet between two Aether DV stations

Two FM radios with sound-card interfaces, on simplex, a few metres apart. For example the IC-9700 on FM through its own USB audio, with UZ7HO Soundmodem (AGWPE, port 8000), and a second radio with Direwolf (KISS, port 8001). Set each modem up and check that it decodes the other's packets before starting.

1. On each station, add a **Packet modem** port: **Protocol** AGWPE and **Modem port** 8000 for Soundmodem; KISS and 8001 for Direwolf. **Save and restart**.
2. Chat from each station to the other, and to everyone. Lines to one station should show **Delivered**.
3. Send an ICS-213 each way. Both should reach **Delivered**.
4. Send a 2 KB text file each way. Write down the transfer time from **Transfers**.
5. Turn on **D-RATS compatible mode** for one test message, then off again.

**Pass:** steps 2 to 4 work both ways. **Send back:** the times from step 4, and the modems' own logs if anything failed. They answer PP-2: the real rate against the 100 bytes a second Aether DV assumes.

## PT3. D-RATS on packet

The PT2 channel, with a D-RATS 0.4.2 station on a TNC (KISS) port to its own modem.

1. Chat from D-RATS to everyone and to your call sign; then from Aether DV to D-RATS, with **D-RATS compatible mode** on and off.
2. Send an ICS-213 and a small file each way.
3. In Direwolf's window, check the frames from Aether DV decode as AX.25 from your call sign to `DRATS`.

**Pass:** D-RATS shows Aether DV's chat, form and file, and Aether DV shows D-RATS's. Note which of D-RATS's port types you used. **Send back:** D-RATS's `debug.log` and a support bundle with captures.

## PT4. Aether HF on HF

Your station and a second Aether HF station (for example WD5EMA), both with Aether HF and both with Aether DV.

1. In Aether HF's Setup, leave the external programs port at 8300.
2. On each station add an **HF or FM modem** port with **Modem** set to Aether HF (its VARA-compatible port). **Save and restart**. The plate should name Aether HF.
3. Send an ICS-213 to the other station. Aether HF calls, the message goes, and it reaches **Delivered** with the other station's call sign.
4. Send a 2 KB file. It should show **Delivered** in **Transfers**.
5. Wait for the link to hang up (60 s by default). Aether HF's window shows the session end.
6. Send a chat line to a call sign that is not on the air. After the call fails, the line shows **Not sent** with Aether HF's reason.

**Pass:** steps 3 to 6 as described. **Send back:** the times from **Delivery** for step 3, Aether HF's session log, and a support bundle.

## PT5. VARA FM (optional)

As PT4 with VARA FM on two FM stations and **Modem** set to VARA FM. **Pass and send back:** as PT4.

## PT6. MT63 text and flmsg

Your station with fldigi and Aether DV, and a second station with fldigi and flmsg (the usual ARES set-up), on an FM simplex channel. Both in MT63-2KL, both with fldigi's "8-bit extended characters" at the same setting.

1. On your station, keep flmsg closed. Add an **MT63 text** port with **Mode** MT63-2000 long. **Save and restart**.
2. Chat to everyone from Aether DV. The other station's fldigi shows `CQ DE <your call>: ...`.
3. Send an ICS-213 to the other station on this port. In flmsg it must open as an ICS-213 with every field right and no checksum warning. In Aether DV it ends **Unconfirmed**.
4. From flmsg, send an ICS-213 with AutoSend. It appears in Aether DV's **Inbox**, from the other station's call sign, with the same fields.
5. Repeat step 3 with a message holding curly quotes and a dash. The log says characters were replaced; flmsg shows plain ones.

**Pass:** steps 2 to 4 both ways. **Send back:** a screenshot of the message in flmsg, fldigi's received text around it, and a support bundle.
