# Features compared with D-RATS

Aether DV speaks the D-RATS protocol, so it does what a D-RATS station does on the air and adds what D-RATS lacks: repeater awareness, error correction, delivery receipts, and recovery after a crash. This page lists the features both have, the ones only Aether DV has, and what is planned. It describes Aether DV 0.3.25 and D-RATS 0.4.2 (commit d0e7a39).

Each Aether DV feature names how far it has been tested:
- **On air**: between real stations over RF, through a repeater or on simplex.
- **Bench**: with real radios a few metres apart.
- **D-RATS**: against an unmodified D-RATS station.
- **Simulated**: in the software simulator only.

## Features both have

| Feature | Aether DV | Tested |
|---|---|---|
| Chat to everyone (CQCQCQ) or to one station | Same frames as D-RATS, so D-RATS stations read every line | D-RATS, on air |
| Ping a station | Shows the round-trip time with the reply | D-RATS (50 of 50), on air |
| Ask a station's software version, and answer when asked | Yes | D-RATS (50 of 50) |
| Answer echo requests | Yes | Simulated |
| Station status (Online, Unattended, Offline) | Shows the status D-RATS stations send, by name. Does not send its own yet | D-RATS |
| List of stations heard | Per port, with the time last heard | On air |
| Send and receive files | Progress counted in blocks the other station acknowledged; honours a D-RATS station's resume request | D-RATS (100 of 100), on air |
| ICS-213 messages with Inbox, Outbox, Sent and Drafts | Same form format as D-RATS | D-RATS (50 of 50 each way) |
| Position reports, NMEA and D-PRS, sent and received | Fixed position or live from a GPS | Simulated |
| Map of the stations heard | Street map | Simulated |
| Radio on a serial port, several ports at once | IC-9700, ID-52 PLUS and TM-D750 tested | On air |
| DV slow data and DV Fast Data | Fast Data is a radio setting for both programs | On air (Fast Data: IC-9700 and TM-D750) |
| Ratflector client, with password login | Yes | D-RATS's own ratflector |
| Ratflector server | `aetherdv-rfd`, built from source on Linux | Simulated |
| Packet radio through a TNC or sound modem (KISS, AGWPE) | AX.25 UI frames from the station's own call sign, which D-RATS on a KISS or AGWPE port reads; reads D-RATS's frames with and without an AX.25 header. Direwolf, Soundmodem, radio TNCs | Simulated |
| Relay messages through other stations | Along a route the sender writes (`RELAY;STATION`, the D-RATS form), off by default, with limits on radio ports. No static routes yet | Simulated |

## Features only Aether DV has

### Built

**Repeater operation**
- **Knows where your data goes.** Each radio port is set up for simplex, one repeater, or the reflector the repeater is linked to. Aether DV reads the radio's UR, R1, R2 and duplex settings over CI-V (Icom) and holds data until they match. On a radio without CI-V, such as the TM-D750, it asks you to confirm them. *On air (WX4GPB C, W4DOC C).*
- **Never resends a gateway command.** A link or unlink command left in UR is blocked when R2 is the gateway. *Simulated.*
- **Saved repeaters.** Switch a port to another repeater from the app. *On air.*
- **Repeater timing.** Gaps between transmissions so the repeater can answer, and longer transfer timers through a repeater. *On air.*
- **Air-time limits.** At most 25 % of the air time on a repeater and 10 % on a reflector. **Pause sending** stops it for a net, indefinitely or for 30 minutes. *Simulated.*
- **Repeater access check.** Reports the repeater's acknowledgement, the bit error rate, and the linked reflector. *On air.*

**Radio handling**
- **Waits for voice users.** On the IC-9700, Aether DV sees voice over CI-V within 0.2 to 0.4 s and holds data until it ends. *Bench.*
- **Tuned to the radio.** Honours the radio's XON/XOFF flow control and writes at most one transmission's worth of data at a time (180 bytes by default on slow data). On Windows a write reaches the radio within 10 ms. *On air.*
- **Checks the DV Fast Data setting.** Reads the radio's Fast Data setting over CI-V at start-up and warns when it does not match the port (IC-9700, ID-52 PLUS). *Simulated.*
- **Setup guides in the app.** **Radio Setup** has step-by-step settings for each supported radio, updated from on-air tests.

**Reliability**
- **Error-corrected frames.** Each frame goes out as small packets with error correction and as many spare packets. In a simulation at 1 bad bit in 100, 98 % of chat lines arrived, against none as plain D-RATS frames. Only Aether DV stations read them; **D-RATS compatible mode** sends plain frames. *Simulated; weak-path bit errors measured on air.*
- **Delivery receipts for chat** ([ADR-0011](adr/0011-chat-receipts.md)). A line to one Aether DV station shows **Delivered** with the time. Without a receipt it is sent again (up to 3 sends), then shows **No receipt** with **Send again**. *On air.*
- **Receipts for messages and files** ([ADR-0012](adr/0012-message-and-file-receipts.md)). An ICS-213 message or a file sent to an Aether DV station shows **Delivered** once that station has stored it, with its call sign and the time. If the receipt is lost, the sender asks again, up to 3 times. A D-RATS station ignores the request. *Simulated.*
- **Store-and-forward relays with receipts** ([design note 13](13-resilient-servers-and-relays.md) §2.4). Send an ICS-213 through one or two relays with **Relay through**. A relay holds it until the addressee is heard, then sends it on. The relay operator sets the largest message and the number per hour on radio ports, and how long a message is held. The addressee's receipt comes back through the relays, so the sender sees **Delivered**; a D-RATS relay forwards the message but returns nothing. *Simulated.*
- **Honest delivery states.** A file or form to a D-RATS station shows **handed off** when every block was acknowledged, never "delivered". A line to everyone shows **Transmitted** once it is on the air.
- **Picks up after a crash.** The message store survives a crash. At the next start the engine resends chat lines queued less than an hour before, resends unfinished messages, and fails cut-off transfers so none stays stuck. *Simulated (restart and soak tests).*
- **Ratflector reconnects.** Reconnects with back-off and detects a dead connection with a keepalive. Queued chat goes out after the reconnect. *Simulated.*
- **A ratflector server that drops duplicates.** `aetherdv-rfd` drops repeated frames that the D-RATS ratflector forwards again. *Simulated.*

**Ease of use**
- **Profiles in the app.** **Station** makes, edits, copies and renames configuration profiles and starts the engine from one, so no one has to edit a text file. Comments in the file are kept. *Simulated (Chromium with the desktop commands stood in).*
- **Ratflectors in the app.** Add, edit, disable and remove ratflectors with no restart. A list of public ratflectors and a guide to running a private one are built in. *D-RATS's own ratflector.*
- **Offline maps.** Download the area on screen at a chosen detail; the size is shown first. The map then works with no internet.
- **Position from a phone.** Live position from a phone app such as GPS2IP over Wi-Fi, with each of its connection methods, as well as from a USB or serial GPS. Automatic position reports go out only after moving 200 m.
- **ICS-309 Communications Log.** **Log** lists a period's chat, status, messages and files from the station's own record, and saves them as a printable ICS-309 form and a CSV file. Blank lines on the last page take traffic written by hand. *Simulated.*
- **Conversation tabs.** A tab per radio port, an All traffic tab, and a tab per station, with unread counts. Keyboard shortcuts for sending, switching tabs, and clearing.
- **Installers and signed updates** for Windows, macOS (Apple silicon) and Linux (.deb, .rpm, AppImage). The app offers each update and checks its signature before installing it.

**More ways onto the air**
- **HF and FM data modems** ([design note 14](14-profiles-and-ports.md) §3). Messages, files and chat to one station through VARA HF, VARA FM, Mercury, Data2G or Aether HF, driven through RadioPost's modem interface (RPMI), with receipts end to end. *Simulated (RPMI's simulated channel).*
- **MT63 text with flmsg's ICS-213** (§4). Chat and ICS-213 messages as MT63 text that flmsg stations read, with no flmsg on the computer, through fldigi or an RPMI modem. Messages from flmsg stations arrive in the Inbox. *Simulated (fldigi stood in; flmsg's format from its source).*

**Safety and diagnostics**
- **Safer receiving.** Received file names are cleaned and never overwrite a file. Incoming transfers have size limits, and compressed data that expands without limit is refused. Remote file listing and pulling are not offered to other stations.
- **Radio test recorder.** Records every port's data, CI-V traffic and timing, with your own markers, and produces a summary with key-up delay and real air time per transmission.
- **Support bundle.** Collects the engine log and port state for a bug report. Message bodies, passwords and the API token are never included.
- **Wire capture and replay.** `.aecap` captures can be read back with `aetherdv-cap` and replayed in tests.
- **Scriptable.** The engine runs on its own with a local API. `aetherdv-cli` does everything the app does, and `aetherdv-bench` runs scripted interop tests with a JSON report.

### Planned

On the roadmap (phases D to F in [the roadmap](08-risks-and-roadmap.md)):
- **Fast Data chosen per station.** Use Fast Data toward stations whose path has been proven to carry it, and slow data toward the rest ([ADR-0005](adr/0005-fast-data-mode-policy.md)).
- **Measured speed-ups over D-RATS** from sender-side tuning alone, with no change for the D-RATS station, each kept only with a gain of 10 % or more.
- **A performance report**: goodput and delay on slow data and Fast Data, D-RATS against Aether DV.
- **Resumable transfers** between Aether DV stations, if the test data shows the need.
- **Screen-reader support**, checked view by view.
- **Release builds of `aetherdv-rfd`**, including the Raspberry Pi, and code-signed Windows and notarised macOS installers.
- **A protocol specification** and a ratflector server guide.

Proposed in design notes, awaiting a decision:
- **Relays that find the route themselves**, from reachability shared over the internet, with precedence order and an air-time budget on RF; and ratflector clusters across sites with automatic failover ([design note 13](13-resilient-servers-and-relays.md)).
- **Faster internet paths**: direct links between stations, a unicast relay, and AREDN or HamWAN networks ([design note 12](12-fast-ip-paths.md)).
- **MT63 in Aether HF**, so text ports need no fldigi ([design note 14](14-profiles-and-ports.md) §4.2).
- **Hosting a ratflector from the app.**

## What D-RATS has that Aether DV does not yet

- Forms other than ICS-213 (HICS-260, radiogram, memo, email), and a form designer.
- Static routes (`routes.txt`) and a default route for messages. Aether DV relays only along a route the sender writes.
- Sending its own station status.
- Remote file and form listing and pulling, and position requests.
- Scheduled broadcasts (QSTs), an email gateway, Winlink, and sockets over a session.
- AX.25 digipeater handling beyond a fixed path, and Bluetooth LE TNCs.
- Plugins, translations into German, Spanish, Italian and Dutch, and a spelling check.

Winlink, an APRS-IS gateway, the email gateway, socket forwarding, more forms, the form designer, and mobile apps are deferred until after the first full release.
