# Bench tests: Kenwood TM-D750 with the IC-9700 on simplex

For Aether DV **0.3.10 or later** (it raises DTR on Kenwood ports on Windows too). Four tests, about an hour.

**Partly answered on air on 2026-12-04** ([bench-results.md](bench-results.md)): the TM-D750 receives slow data (K2) and sends computer data only in Data mode (K3), and an IC-9700 with Fast Data off decodes its Data mode overs (K4, one direction). K1 to K4 are still useful on simplex, for files and for the Data mode off/on details.

The TM-D750 manual describes the same data menus as the TH-D74 and TH-D75: Menu 614 (Data TX End Timing), 618 (Data Frame Output) and 985 (PC input/output for DV/DR). It describes sending data from a computer only in **Data mode**, on its Fast Data page (p. 107). The TH-D74 is reported to receive slow data but send only Fast Data. These tests find out whether the TM-D750 does the same.

| Test | Question | ID |
|---|---|---|
| K1 | Does Aether DV open the TM-D750's data port, and does the radio pass received D-STAR data to it? | HW-K1 |
| K2 | Does the TM-D750 receive slow data from the IC-9700, with Data mode off and on? | HW-K2 |
| K3 | Does the TM-D750 send slow data (Data mode off)? | HW-K3 |
| K4 | Does Fast Data work both ways between the TM-D750 (Data mode) and the IC-9700 (Fast Data on)? | HW-K4 |

Record each test with **Diagnostics → Radio test** on both engines, as in `bench-tests.md` Part B, and paste both summaries.

## Preparation

### Driver (Windows)

Install Kenwood's virtual COM port driver **before** plugging in the radio: https://www.kenwood.com/i/products/info/amateur/software_download.html. Without it, Windows may install a driver that doesn't work with the radio (manual p. 125). Linux and macOS need no driver.

Connect the radio directly to the computer, with no USB hub (the manual says hubs aren't supported, p. 125). Use the USB-C port on the main unit; the front panel's port also carries data.

### TM-D750 menus

- Menu 980 **USB Function** = **COM+AF In/Out**
- Menu 985 **DV/DR** = **USB (Main Unit)** (or **USB (Panel)** if you use the panel's port)
- Menu 618 **Data Frame Output** = **All**
- Menu 614 **Data TX End Timing** = **1** (seconds). Not Off: on the TH-D75, Off stops data transmission without any message.
- Menu 610 **My Callsign** = KK4ODA; Menu 630 **GPS Info. in Frame** = **Off**
- DV mode (press [DV/DR] until DV shows, not DR), VFO, the simplex frequency, lowest power
- Data mode **off** for now. Data mode is turned on and off with [KEY] (digital soft keys), then [F], then [FROM]; the display shows a DATA icon while it's on.

The new COM port in Device Manager → Ports is the TM-D750's.

### Configuration

Create `C:\AetherTest\tmd750\` and in it **`tmd750.toml`**:

```toml
callsign = "KK4ODA-2"
db = "aether.db"
api_listen = "127.0.0.1:7375"
capture = true

[[port]]
kind = "serial"
name = "TM-D750"
path = "COM9"            # the TM-D750's port; see Device Manager
baud = 9600              # ignored over USB (the radio runs at USB speed)
profile = "kenwood-tmd750"
mode = "slow"
flow = "xonxoff"
link = "drats"           # D-RATS frames first: smaller, and the receiver reads both
```

The IC-9700 uses its configuration from `bench-tests.md` A3, with `link = "drats"` added under its `[[port]]`.

Start both engines as in `bench-tests.md` A5. For the TM-D750 from PowerShell:

```powershell
cd C:\AetherTest\tmd750
& "<AetherDV folder>\aetherdv.exe" --config tmd750.toml
```

and in a second window:

```powershell
function ad750 { & "<AetherDV folder>\aetherdv-cli.exe" --api 127.0.0.1:7375 --token-file C:\AetherTest\tmd750\aetherdv.token @args }
```

## Test K1: Port and received data (HW-K1)

1. `ad750 ports` shows `"state":"ready"`. "absent" means a wrong COM number, a missing driver, or Mass Storage in Menu 980.
2. `ad750 test start K1`
3. From the IC-9700, key up in DV voice for 3 seconds and say your call. `ad750 test mark voice from 9700`
4. `ad750 test finish`

The summary shows whether any bytes arrived during the voice transmission. With Menu 618 = All the radio should pass the transmission's slow data (at least the idle pattern or a message). No bytes at all means Menu 985 or 980 is wrong, or the radio sends nothing without Data mode.

## Test K2: Receiving slow data (HW-K2)

1. Start a test on both engines: "K2".
2. From the IC-9700, send a chat line to KK4ODA-2: "k2 data mode off".
3. Note whether the TM-D750 engine shows it (`ad750 history`, or the app if it runs on its own computer).
4. Turn the TM-D750's Data mode **on** (DATA icon). Send "k2 data mode on" from the IC-9700.
5. Turn Data mode **off** again. Finish both tests.

## Test K3: Sending slow data (HW-K3)

1. Start a test on both engines: "K3". Data mode off on the TM-D750.
2. `ad750 send TM-D750 KK4ODA k3 slow from 750`
3. Watch the TM-D750: does it key up (TX shown) within a few seconds? Mark what you saw:
   - `ad750 test mark keyed up`
   - `ad750 test mark never keyed`
4. Does the IC-9700 show the line? Finish both tests.

If it never keys: turn Data mode **on** and send "k3 data mode on". The radio may then send, but as Fast Data, which the IC-9700 in slow mode can't read. Mark whether it keyed.

## Test K4: Fast Data both ways (HW-K4)

1. **IC-9700:** `SET > DV/DD Set > DV Fast Data > Fast Data` = **ON**. In `ic9700.toml` set `mode = "fast"`; restart its engine.
2. **TM-D750:** Data mode **on**. In `tmd750.toml` set `mode = "fast"`; restart its engine.
3. Start a test on both engines: "K4".
4. From the IC-9700: chat to KK4ODA-2, "k4 fast from 9700".
5. From the TM-D750: `ad750 send TM-D750 KK4ODA k4 fast from 750`
6. If both lines arrive, send a small file (about 2 KB) each way: `ad750 send-file TM-D750 KK4ODA <file>`, and from the IC-9700 with **Send file…** in the app's Chat.
7. Finish both tests. Then set `link = "ecc"` on both, restart, and repeat steps 4 and 5 with "k4 ecc".

Afterwards set the IC-9700's Fast Data back to **OFF** and `mode = "slow"` for the other tests.

## What the results decide

- **K3 sends slow data:** the TM-D750 works like the Icom radios. Its guide moves to `tested` and it can join R1 with slow data.
- **K3 sends only in Data mode, and K4 works:** the TM-D750 is a Fast Data radio for Aether DV. It talks to Icom radios in Fast Data on simplex. Fast Data through repeaters is still unverified, so R1 stays with the Icom radios.
- **K2 receives but nothing sends:** the TM-D750 can monitor tests. Its guide says receive only.
- **K1 gets no bytes at all:** send the K1 summary and a photo of Menus 980 and 985. Bluetooth (Menu 985 = Bluetooth) is the next thing to try.

## Checklist of what to send

- [ ] K1 summary (TM-D750)
- [ ] K2 summaries (both), and which lines arrived
- [ ] K3 summaries (both), with keyed or never keyed, for Data mode off and on
- [ ] K4 summaries (both), for D-RATS and ECC frames, and the file results
- [ ] The TM-D750's firmware version (Menu 992, Version)
