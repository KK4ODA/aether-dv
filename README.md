# Aether DV

An open-source D-STAR data communications application for amateur radio. It works alongside [D-RATS](https://github.com/ham-radio-software/D-Rats): it speaks the D-RATS protocol, so it can exchange chat, files and forms with D-RATS stations and use the same ratflectors. It adds Icom DV Fast Data and repeater-aware operation to conventional DV slow data.

Aether DV exists because of D-RATS and the people who built and maintain it; see [Acknowledgements](#acknowledgements).

> **Status: early releases (0.3.x).** Tested on the bench and on the air through two D-STAR repeaters (WX4GPB C and W4DOC C) with an IC-9700, an ID-52 PLUS and a TM-D750, on DV slow data and Fast Data. Against an unmodified D-RATS station through its own ratflector, 250 of 250 scripted exchanges passed (ping, version, 1 KB and 10 KB files, ICS-213 forms). Not yet tested against D-RATS over the air. Results so far: [docs/bench-results.md](docs/bench-results.md).

![Chat on the IC-9700: a conversation tab for KK4ODA-1, two files waiting to send with their progress, and the station heard in the side panel](docs/screens/chat.png)

## Why try it

Aether DV does what a D-RATS station does: chat, ping, files, ICS-213 messages, positions, ratflectors, and packet radio through a TNC or sound modem. A D-RATS station at the other end needs no change. On top of that it has:

- **Repeater awareness.** It reads your radio's UR, R1 and R2 over CI-V and holds data until they send it where you meant: the repeater only, or its linked reflector. It never resends a gateway link command.
- **It waits for voice users.** On the IC-9700 it hears voice on the channel within half a second and holds data until it ends.
- **Error-corrected frames** for weak paths. In simulation at 1 bad bit in 100, 98 % of chat lines got through, against none as plain D-RATS frames.
- **Delivery receipts.** A chat line, ICS-213 message or file sent to another Aether DV station shows **Delivered** once that station has it, with the time.
- **Store-and-forward relays.** Send an ICS-213 through a well-placed station to one you cannot reach. The relay holds it until the addressee is heard, with limits that protect the radio channel, and the receipt comes back to you.
- **More ways onto the air.** HF and FM data modems (VARA HF, VARA FM, Mercury, Aether HF) through RadioPost's modem interface, and MT63 text that flmsg stations read, with no flmsg needed.
- **Setup in the app.** **Station** makes and edits the station's profile, its ports included, so no one edits a configuration file.
- **Honest status.** Nothing is called delivered unless the other station said so.
- **It picks up after a crash.** Queued chat, messages and transfers are resumed or clearly failed at the next start.
- **An ICS-309 Communications Log** from the station's own record of chat, messages and files, to print or open in a spreadsheet.
- **Ratflectors in the app**, which you can disable without removing, with public ones listed, automatic reconnects, and a guide to running your own.
- **Offline maps**, and live position from a USB GPS or a phone over Wi-Fi.
- **Setup guides** for each tested radio, a radio test recorder, and a support bundle that never includes your messages or passwords.
- **Installers and signed updates** for Windows, macOS and Linux.

The full comparison, including what D-RATS has that Aether DV does not yet, and what is planned: [docs/features.md](docs/features.md). How to use the app: the [manual](app/ui/manual.md), also under **Manual** in the app.

## Download

Installers for Windows, macOS (Apple silicon) and Linux (.deb, .rpm, AppImage) are on the [releases page](https://github.com/KK4ODA/aether-dv-releases/releases). The app checks for updates when it starts and offers to install them.

To connect a radio, see [Part A of the bench test guide](docs/bench-tests.md#part-a--preparation-once) and the example configurations for the [IC-9700](examples/ic9700.toml), [ID-52 PLUS](examples/id52plus.toml) and [TM-D750](examples/tmd750.toml) (see also [its bench tests](docs/bench-tests-tmd750.md)). The app's **Radio Setup** view has step-by-step settings for each supported radio.

## What it does

**Chat**
- One tab per radio port, an All traffic tab, and a tab for each station you talk to directly.
- Send to **Everyone (CQCQCQ)** or to one station. Your own call sign is shown in red italics so your lines stand out.
- Queued lines can be cancelled before they go out. **Clear** hides a tab's history without deleting it.
- **Delivery receipts** between Aether DV stations: a line to one station shows **Waiting for receipt**, then **Delivered** with the time. Without a receipt it is sent again (the port's **Chat delivery check**: off, or up to 3 sends) and then shows **No receipt** with a **Send again** button. Lines to everyone show **Transmitted** once they are on the air.
- Right-click a station in **Heard** to ping it, ask its version, send it a file or open a conversation, or to **Ping all stations**.
- Keyboard: Enter sends, Ctrl+1 to Ctrl+9 switch tabs, Ctrl+L clears.

**Files**
- **Send file…** in Chat, or drop a file on the chat. Progress shows in blocks acknowledged by the other station.
- Transfers can be cancelled. Received files go to *Documents/Aether DV/Received*, with a **Show file** button for each.

**Messages**
- ICS-213 general messages, compatible with D-RATS forms, with inbox, outbox, sent and drafts, and a delivery timeline for each message.

**Radio and channel**
- **DV slow data** tuned on real radios: Aether DV honours the radio's XON/XOFF flow control and writes no more than one transmission's worth of data at a time. The size is set per port in the port panel or with `piece_bytes` in the configuration (180 bytes by default on slow data).
- **Error-corrected frames** on radio ports ([ADR-0010](docs/adr/0010-error-correcting-link.md)): each frame goes out as small packets with error correction and as many spare packets, so a chat line survives a few bad bits or a lost transmission. They take more air time, and only Aether DV reads them: **D-RATS compatible mode** in the port panel (or `link = "drats"`) sends plain D-RATS frames instead.
- **CI-V** (Icom): Aether DV reads the radio's UR, R1, R2 and duplex settings and detects voice on the channel, so data waits for voice users.
- **Repeater-aware.** A port can be set up for direct (simplex), a repeater only, or a repeater's linked reflector. Aether DV checks that the radio's call signs match before it sends, and checks again before transmitting after a quiet spell. It holds sending if they don't match and blocks UR routing commands to the gateway. The panel behind each port plate in the top bar explains what's wrong and how to fix it.
- **Saved repeaters.** The port panel's **Repeater** section keeps a list of repeaters: **Use** switches the port to one (you tune the radio), **Add a repeater** and **Remove** edit the list. The command line has the same as `aetherdv-cli repeaters`.
- **Repeater timing.** Through a repeater, Aether DV leaves a gap between its overs for the repeater's reply, waits for the other station's remaining overs before answering, and gives file transfers 60 s to answer. The defaults come from on-air tests; the gaps and hold-offs can be changed under `[port.route]`.
- **Pause sending**, indefinitely or for 30 minutes, and air-time limits on repeaters.
- **DV Fast Data**, tested on the air between the IC-9700 (Fast Data on) and the TM-D750 (Data mode).
- Ratflector ports (Internet) and position reports (NMEA and D-PRS).

**Diagnostics**
- **Radio test** records everything on every port (data, CI-V and timing) with your markers, and produces a summary to share.
- **Write support bundle** collects the engine log and the state of each port for a bug report. Message bodies, passwords and the API token are never included; recordings of the traffic only if you choose.

## Screenshots

| | |
|---|---|
| ![Transfers: two files sending with progress bars and Cancel, a received CSV file with Show file, an ICS-213 form received](docs/screens/transfers.png) | ![Messages: an ICS-213 General Message from KK4ODA-1 with its fields and a delivery timeline](docs/screens/messages.png) |
| **Transfers**: progress, Cancel, and Show file for received files. | **Messages**: ICS-213 with a delivery timeline. |
| ![Port panel for the IC-9700: who receives your data, channel state with Pause sending, and transmission size](docs/screens/port.png) | |
| **Port panel**: route, channel and transmission size. Click a port plate in the top bar to open it. | |

The screenshots show the desktop app connected to two Aether DV engines over a simulated simplex link, with a simulated IC-9700 CI-V port.

## Tested so far

Details for each test are in the [bench results](docs/bench-results.md).

On the air through WX4GPB C and W4DOC C (2026-12), IC-9700 at home, ID-52 PLUS or TM-D750 portable:
- **Chat with receipts**, both ways, on slow data and Fast Data.
- **A file transfer** from the TM-D750 to the IC-9700 on Fast Data through W4DOC C.
- **Route check:** with the radio set to the linked reflector instead of the repeater, Aether DV held a chat until the route was put back.
- **Key-up:** since 0.3.15 the IC-9700 keys 0.04 to 0.30 s after Aether DV hands it data. Before, Windows held the writes for seconds to minutes.
- **Weak paths:** an ID-52 PLUS at 5 W a mile from the repeater delivered frames with bit errors, which error-corrected frames were added for.

On the bench, IC-9700 to ID-52 PLUS on 2 m simplex:
- **Chat and ping**, both ways.
- **Files:** 5 kB arrived intact, confirmed by SHA-256, at about 20 bytes per second on DV slow data, with pauses of 1–18 s before transmissions (probably the Windows write delay fixed in 0.3.15).
- **Voice:** the ID-52 PLUS and the IC-9700 both hold data by themselves while they receive voice. On the IC-9700, Aether DV also sees voice over CI-V within 0.2–0.4 s and holds data until it ends.
- **CI-V:** the IC-9700's UR, R1, R2 and duplex are read correctly in VFO, memory and DR mode.

## Goals, in priority order

1. Reliable RF data communication over DV Slow Data and DV Fast Data
2. Interoperability with existing D-RATS stations and ratflectors
3. A polished, accessible, keyboard-first desktop UI
4. Robust operation over intermittent RF and Internet links
5. First-class ratflector support, including a standalone server
6. Cross-platform, offline-capable, easy to install and maintain

## Documents

| Document | What it covers |
|---|---|
| [app/ui/manual.md](app/ui/manual.md) | The user manual, also under **Manual** in the app |
| [docs/features.md](docs/features.md) | Features compared with D-RATS: shared, Aether DV only, planned |
| [docs/README.md](docs/README.md) | Phase A summary, answers to the ten investigation questions, compatibility matrix, open decisions |
| [docs/02-legacy-protocol-analysis.md](docs/02-legacy-protocol-analysis.md) | D-RATS DDT2 wire protocol, with source references and a defect register |
| [docs/03-dstar-rf-transport.md](docs/03-dstar-rf-transport.md) | Slow Data vs Fast Data, radio compatibility matrix, CI-V control |
| [docs/05-architecture.md](docs/05-architecture.md) | Proposed architecture |
| [docs/adr/](docs/adr/) | Architecture Decision Records (all *Proposed*) |
| [docs/07-test-and-validation-plan.md](docs/07-test-and-validation-plan.md) | Validation levels and first hardware tests |
| [docs/08-risks-and-roadmap.md](docs/08-risks-and-roadmap.md) | Risks and phased roadmap with acceptance criteria |
| [docs/phase-c/README.md](docs/phase-c/README.md) | Phase C status, and how to run the engine and app from source |
| [docs/bench-tests.md](docs/bench-tests.md) | Setting up two radios, and the bench tests step by step |
| [docs/bench-tests-tmd750.md](docs/bench-tests-tmd750.md) | Bench tests for the Kenwood TM-D750 |
| [docs/bench-results.md](docs/bench-results.md) | What the bench and on-air tests found, release by release |
| [docs/10-repeater-operation.md](docs/10-repeater-operation.md) | Operating through repeaters and reflectors: routes, checks and timing |
| [docs/releases/](docs/releases/) | Release notes |

## Validation levels

Every feature claim in this project carries one of these levels:
- **Simulated**: passes in the software simulator
- **Interoperability**: verified against unmodified D-RATS or a legacy ratflector
- **Hardware**: verified with an identified radio and firmware
- **Over the air**: verified between real stations over RF

Passing through a virtual serial port is never described as RF-tested.

## Repository layout

```
crates/aether-ddt2    D-RATS DDT2 codec (frames, yEnc, envelopes, sessions), golden vectors
crates/aether-fec     error-correcting frames for radio ports (ADR-0010)
crates/aether-link    ARQ-1 (legacy-compatible reliability) and the half-duplex channel scheduler
crates/aether-rfl     ratflector client (sans-I/O)
crates/aether-rfd     ratflector server (aetherdv-rfd)
crates/aether-store   SQLite storage with forward-only migrations
crates/aether-forms   D-RATS form documents (ICS-213)
crates/aether-geo     position reports (NMEA style, DPRS)
crates/aether-civ     Icom CI-V codec, Fast Data commands
crates/aetherdv        the engine (aetherdv) plus aetherdv-cli, aetherdv-bench, aetherdv-cap
app/                  desktop app (Tauri 2 shell + UI on the engine API)
spec/                 machine-checked specs: storage schema, API (OpenRPC), ARQ model
design/               mockups and design tooling
docs/                 investigation, architecture, ADRs, plans, phase reports
examples/             engine configurations for the IC-9700, ID-52 PLUS and TM-D750
```


## Licence

Code: [GPL-3.0-or-later](LICENSE). Protocol specification documents: CC-BY-4.0. See [ADR-0008](docs/adr/0008-licence.md).

## Acknowledgements

Aether DV is built on what D-RATS established: the DDT2 protocol, the ratflector, and many years of operating experience on D-STAR. Its compatibility, and much of what it knows about radios, come from the D-RATS code and its issue history. Thank you to:

- **Dan Smith, KK7DS**, who created [D-RATS](https://github.com/ham-radio-software/D-Rats) (2008–2012): DDT2 framing, the yEnc encoding, stateful sessions, file and form transfer, and the ratflector.
- **Maurizio Andreotti, IZ2LXI**, who revived D-RATS in 2015–2020 and kept it running for a new generation of operators.
- **John Malmberg, WB8TYW**, who ported D-RATS to Python 3 and GTK 3 and maintains it. His analysis of serial flow control (D-Rats#253, #262, #268) shaped how Aether DV talks to radios.
- **F4HOF (dscp46)**, who found that the bytes `E7 84 76` in slow data are read by receiving radios as packet loss (JARL STD6 §6.2; D-Rats#305, PR #302). Aether DV escapes them the same way.
- The [ham-radio-software](https://github.com/ham-radio-software) community, for [D-RATS](https://github.com/ham-radio-software/D-Rats), [drats2](https://github.com/ham-radio-software/drats2) and [ratflectors](https://github.com/ham-radio-software/ratflectors), and everyone who reported issues there.
- [MacRats](https://github.com/w9fyi/macrats), another independent D-RATS-compatible client.
- **Jonathan Naylor, G4KLX**, whose [ircDDBGateway](https://github.com/g4klx/ircDDBGateway) and [MMDVMHost](https://github.com/g4klx/MMDVMHost) document how D-STAR gateways and repeaters behave.

No code from these projects is included in this repository. Aether DV is a separate implementation written from reading their source and documents. Test vectors include a few sample position sentences from D-RATS's source, and the ICS-213 template uses D-RATS's form and field identifiers so the two interoperate. D-RATS is GPL-3.0-or-later, like Aether DV.
