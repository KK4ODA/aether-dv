# 14 — Configuration profiles and more port types: design note

Date: 2026-12-09 · Status: **adopted by the owner (2026-12-09); P1 to P4 built 2026-12-09, Simulated; bench plan `docs/bench-tests-ports.md`**

Evidence tags as in `03`. Builds on:
- `11` (analog FM through a TNC: D-RATS's packet framing, modems, transports)
- `13` §2.4 (relays, which these ports extend to HF and FM)
- ADR-0010 (error-corrected frames), ADR-0011 and ADR-0012 (receipts)

Sources read:
- D-Rats `d0e7a39`: `comm.py`, `agw.py` (through `11` §1)
- Direwolf `eda1383`: `src/server.c` (AGWPE raw frames)
- RadioPost `8fc125b`: `spec/rp-0004-modem-interface.md`, `core/rpmi`, `adapters/{mercury,vara,aether,packet}`
- Aether HF `master` 2026-12-09: `docs/spec/host-interfaces.md`, `docs/research/aether-fm/00-proposal.md`

## 0. Summary

Two changes, for operators who do not edit text files:
1. **Profiles in the app.** Everything in the configuration file can be set in the app: the station, every port, position and GPS, folders and limits. A profile is the same `.toml` file the engine reads today, so the command line and headless engines keep working.
2. **Three more port kinds**, each a different way for traffic to reach Aether DV:

| Port kind | Reaches | Chat to everyone | Reliability | Talks to |
|---|---|---|---|---|
| `serial`, `ratflector` (today) | Everyone on the channel | Yes | Aether DV's ARQ | D-RATS and Aether DV |
| `packet` | Everyone on an FM channel, through a sound modem or TNC (KISS or AGWPE) | Yes | Aether DV's ARQ over AX.25 UI frames | D-RATS and Aether DV |
| `rpmi` | One connected station at a time, through an HF or FM data modem | Only where the modem carries broadcasts | The modem's ARQ | Aether DV |
| `text` | Everyone listening, in MT63 through fldigi or an RPMI modem | Text lines | None (one-way) | flmsg stations |

## 1. Profiles

### 1.1 What a profile is

- A profile is a configuration file (`.toml`), as described in the manual's Getting started section. The app reads and writes it; the engine starts from it.
- Profiles live in `Documents/Aether DV/Profiles/` unless the operator opens one elsewhere. The app remembers the last profile opened and offers the others in that folder.
- Operations: **New**, **Open**, **Save**, **Save as**, **Rename**, **Duplicate**, and **Show in folder**. Delete is left to the file manager: a profile holds a station's radios and passwords, and the app should not lose one by a misclick.
- Saving keeps the file's comments and layout: the app edits it with `toml_edit` (already in the build through `toml`, so no new crate). A field the operator never touched stays as written.
- Before saving, the app parses the result with the engine's own parser (`aetherdv::config::Config::parse`) and refuses a profile the engine would refuse, with the engine's message.

### 1.2 Where the editor runs

- **With no engine running** (the connect screen), the desktop app reads and writes profiles itself through Tauri commands that call `aetherdv::profile`. This is the first-run path.
- **With an engine running from a profile**, the **Station** section edits that profile. A change to the station or a port takes effect when the engine restarts; the app offers **Save and restart**. Ratflectors keep their live add, edit and disable.
- The engine started from the browser or the command line has no profile editor: it shows the file's path.

### 1.3 Ratflectors move into the profile

Ratflectors added in the app are kept in the database today (0.3.21 to 0.3.25), apart from the file. With profiles, one file should hold the whole station:
- The engine knows the file it started from. A ratflector added, changed, disabled or removed in the app is written to that file as a `[[port]]` with `kind = "ratflector"` (and `disabled = true` where disabled).
- At the first start of this version, ratflectors stored in the database are written into the profile once, and the database list is cleared.
- An engine started without a file (tests, `Config::parse` from text) keeps the database list as before.

### 1.4 First run

The connect screen gains **New profile**: call sign, then the first port (a radio from **Radio Setup**'s list, a ratflector from the public list, a packet modem, an HF or FM modem, or a text modem), then **Save and start**. The rest can be added later.

## 2. Packet port (`kind = "packet"`)

`11` §3 is the design; this section records what is built and where it differs.

```toml
[[port]]
kind = "packet"
name = "FM"
protocol = "kiss"        # kiss | agwpe
host = "127.0.0.1"       # KISS over TCP (Direwolf 8001, Soundmodem 8100) or AGWPE (8000)
tcp_port = 8001
# serial = "COM7"        # KISS over a serial port instead of TCP (a radio's TNC, a hardware TNC)
# baud = 9600
agw_port = 0             # AGWPE: the modem's radio port, 0 for the first
modem = "afsk1200"       # afsk1200 | g3ruh9600: timing only
digipeaters = []         # e.g. ["N4ABC-1"]
txdelay_ms = 300         # KISS only, sent at connect; omit to leave the TNC's own
link = "ecc"             # ecc | drats, as on D-STAR ports
repeater = false         # true: the FM repeater courtesy preset
```

- **Sending.** Each scheduler item becomes AX.25 UI frames from our call sign to `DRATS`, control `03`, PID `F0`, at most 256 bytes of information each (AX.25's N1). With `link = "ecc"` each error-corrected packet group fits a frame; a lost frame is then one erasure the spare packets cover. Over KISS each UI frame is one KISS data frame on TNC port 0; over AGWPE one `K` raw frame whose data is the port byte (`port << 4`) then the AX.25 frame without its FCS (Direwolf `server.c:1799-1830`, `:809-824`) [SRC].
- **Receiving.** Every UI frame's information field goes to a decoder kept **per source call sign**, so two stations' frames cannot interleave into garbage. A KISS frame that is not AX.25 (D-RATS's plain TNC port writes the D-RATS stream with no header, `11` §1) goes to a decoder of its own. Over AGWPE the port asks for raw frames with `k` once per connection (a toggle, `server.c:1713`).
- **Keying** is the modem's. Aether DV never keys the radio on this port.
- **Scheduler.** The same SM-2 scheduler as D-STAR ports, with an `afsk1200` profile: 100 bytes/s of payload, 400 ms key-up, overs of at most 2 KB. `g3ruh9600`: 800 bytes/s. Placeholders until measured.
- **Paths.** `path_kind` is `rf_packet`; transfers use 200-byte blocks and a 15 s first RTO.
- **Not built:** Bluetooth LE, starting the sound modem with the port, the frequency guard (`11` §3), and squelch sensing over CAT.

## 3. RPMI port (`kind = "rpmi"`)

### 3.1 Why RPMI

RadioPost's Modem Interface (RP-4) is one language for every modem a RadioPost program drives: a link is a reliable byte stream to one station, with optional broadcasts. Aether HF's control API carries it one to one (RP-4 §9.1), and RadioPost has adapters for VARA HF, VARA FM, Mercury and Data2G (one bridge, RP-4 §9.2, §9.6, §9.7), AX.25 connected mode and ARDOP. Aether FM's plan reaches RadioPost through RPMI too (Aether HF `docs/research/aether-fm/00-proposal.md`). One RPMI port in Aether DV therefore reaches all of them, and every adapter RadioPost gains later.

### 3.2 Configuration

```toml
[[port]]
kind = "rpmi"
name = "HF"
modem = "aether"         # aether | vara-hf | vara-fm | mercury | data2g | adapter
address = "ws://127.0.0.1:8515/v1"   # aether: its control API
# address = "127.0.0.1:8300"         # vara-hf, vara-fm, mercury, data2g: the command port
# address = "127.0.0.1:8600"         # adapter: any RPMI adapter already running
bandwidth = 2300         # optional, where the modem offers a choice
idle_s = 60              # hang up after this long with nothing to send or receive
listen = true            # answer calls to this station
```

- For `vara-hf`, `vara-fm`, `mercury` and `data2g` the engine runs RadioPost's VARA-style bridge in-process on a loopback port of its own (`radiopost_mercury::serve::listen_speaking`), then connects to it as an RPMI host. For `adapter` it connects to `address` directly. One code path, the host's, does the rest.
- `aether` uses the same bridge, in VARA HF's dialect, against Aether HF's VARA-compatible port (8300), which answers `CHAT OFF`, `MYCALL` and the bandwidth commands (Aether HF `core/aetherd/src/host/vara.rs:294-384`). RadioPost's own Aether adapter (`radiopost-aether`, over Aether HF's control API, with broadcasts) is not built in: its tungstenite 0.30 brings `chacha20`, `const-oid` and `hybrid-array`, and the project adds no new crates. An operator who wants it runs RadioPost's `radiopost-aether` program and chooses `adapter`.
- The crates come from RadioPost by git, pinned to commit `8fc125b`: `rpmi` (serde, serde_json) and `radiopost-mercury` (rpmi). Nothing else is added to the build. RadioPost is edition 2024, so Aether DV's minimum Rust becomes 1.85. `rpmi` turns on serde_json's `preserve_order`, and Cargo turns a feature on for the whole build, so every JSON object Aether DV writes now keeps its keys in insertion order instead of alphabetical order. JSON readers do not depend on key order; one test compared text and now does not.

### 3.3 Behaviour

- **Opening.** `hello` with `app = "Aether DV <version>"`, `callsigns` with the station's call sign, `listen` as configured. The port is **up** once these are answered; `no-modem` and a closed connection put it in **backoff** with the reason, and it tries again with the ratflector's back-off.
- **Sending to one station.** A frame for station X with no link up starts `connect` to X (with `bandwidth` if set). Frames for X wait for `connected`, then go as `send` on the link. Frames for another station wait until the link has been idle 2 s, then the link is closed and the next call starts. A call that `failed` fails the frames waiting for it with the modem's reason, so a message transfer fails honestly and can be retried or relayed.
- **Chat to everyone** goes as a `broadcast` where the adapter offers one (`caps.broadcast`, Aether HF). Elsewhere it is refused at once with "this port reaches one station at a time", and the Chat view says so for this port.
- **Receiving.** Bytes on a link go to a decoder for that link's remote station; a broadcast's bytes to one for its sender. A call answered (`incoming`, then `connected` in) works the same.
- **Hanging up.** After `idle_s` with nothing sent or received, the port sends `disconnect`.
- **Frames.** Always plain D-RATS frames (`link = "drats"`): the modem corrects errors and retries. ARQ runs above it unchanged, with 1024-byte blocks and an RTO that starts at 60 s, since an HF over can take that long. `path_kind` is `rf_link`, which counts as radio for the relay limits (`13` §2.4).
- **Delivered.** RPMI's `delivered` (the modem's own acknowledgement) is not used as a receipt: only Aether DV's receipt from the station that stored a message counts (ADR-0012).
- **Not built:** `dial`, `scan`, `tone`, `beacon`, `stations` and `quality`. The modem's own program does these.

### 3.4 Who it talks to

Only another Aether DV station: D-RATS has no HF modem port. A VARA station can be reached only through a VARA modem at both ends, and an Aether HF station only through Aether HF at both ends; the air interfaces do not meet (Aether HF `docs/spec/host-interfaces.md` §1).

## 4. Text port (`kind = "text"`): MT63 and flmsg

### 4.1 Purpose

ARES and RACES groups send ICS-213 forms with flmsg over MT63, mostly MT63-2000 long interleave (MT63-2KL) on FM voice channels, and files with FLAMP. Aether DV's binary frames over MT63 would be slow and have no ARQ. The value is reaching the flmsg stations already on the air, so this port exchanges **text**: chat lines and ICS-213 messages in flmsg's format.

### 4.2 Independent of fldigi and flmsg

The owner asked (2026-12-09) that the port not depend on fldigi or flmsg, which are old and little maintained. Two parts make that so:
- **The flmsg format is text, and Aether DV writes and reads it itself** (`docs/research-notes/fldigi-flmsg.md` §3): the `[WRAP:beg]` envelope, the length-prefixed ICS-213 fields and the CRC-16. Stations running flmsg read Aether DV's messages and the reverse; no flmsg runs here.
- **The modem is a backend of the port.** `modem = "fldigi"` drives fldigi over XML-RPC, for stations that have it. `modem = "rpmi"` sends the same text as RPMI broadcasts, the path for an MT63 modem in Aether HF, which already has the sound card, keying and the licence checks. An MT63 modem built into Aether DV would need an audio crate and would repeat Aether HF's work. fldigi's MT63 code is GPL and Aether HF is MIT or Apache-2.0, so Aether HF's MT63 must be written from the published description of the mode and tested against fldigi on the air; that is work in the aether-hf repository.

### 4.3 Configuration

```toml
[[port]]
kind = "text"
name = "MT63"
modem = "fldigi"         # fldigi | rpmi
address = "127.0.0.1:7362"   # fldigi's XML-RPC; for rpmi, as in §3.2
mode = "MT63-2KL"        # MT63-2KL | MT63-1KS (fldigi's names)
```

### 4.4 Behaviour

- **Sending.** A chat line goes as `DE <call>: <text>` and a line feed. An ICS-213 goes as flmsg 4.0.24 would send it (`fldigi-flmsg.md` §3), with Aether DV's message id in the file name. Text is limited to line feeds and printable ASCII, because MT63 cannot carry the rest reliably and flmsg's checksum differs between computers for bytes above 0x7F; other characters are replaced and the operator is told. With fldigi: `modem.set_by_name`, `text.add_tx_queu`, `main.tx`, then `main.get_trx_state` until `RX`. The port refuses to start a transmission while `modem.get_quality` is above the squelch level.
- **Receiving.** `rx.get_data` is read every half second into a buffer capped at 64 KB. A complete, checked `[WRAP:...]` envelope with `<ics213>` becomes a message in the Inbox, from the call sign in `hdr_fm` or its file name, with a message id made from the envelope so a repeat is stored once; one that fails its checksum is logged and not stored; another flmsg form is saved as a file. Other text appears in the port's chat tab, line by line, under the sender when the line reads `TO DE FROM: text`.
- **No ARQ, no receipts.** MT63 is one-way: a sent message ends **Unconfirmed**, never handed off or delivered. A received one sends nothing back. Files are refused on this port.
- **One program per fldigi.** fldigi's `rx.get_data` gives each byte to one reader; with flmsg running against the same fldigi, both lose text. The manual says so; the port cannot tell.

## 5. Plan

| Step | Content | Test |
|---|---|---|
| P1 | `aetherdv::profile`: list, read, write with comments kept, rename, duplicate; Tauri commands; **Station** section and first-run flow; ratflectors written to the profile | Unit tests on round trips that keep comments; a UI check in Chromium |
| P2 | Packet port: KISS over TCP and serial, AGWPE over TCP; AX.25 UI; per-source decoders | A simulated KISS TNC and AGWPE server joining two engines; D-RATS's headerless KISS form received |
| P3 | RPMI port with the in-process adapters | Two engines through RadioPost's simulated RPMI channel (`rpmi::channel`); a VARA adapter against a scripted VARA command port |
| P4 | Text port: flmsg ICS-213 and chat out and in, through fldigi or RPMI broadcasts | A simulated fldigi XML-RPC server; flmsg vectors built from its source (`fldigi-flmsg.md` §3) |

Each step updates the manual, `docs/features.md` and a bench plan, and is tested in simulation first.

## 6. Validation register

| ID | Question |
|---|---|
| PP-1 | Packet: D-RATS 0.4.2 on a KISS port decodes Aether DV's AX.25 UI frames, and Aether DV decodes D-RATS's headerless KISS frames, on Direwolf and on Soundmodem |
| PP-2 | Packet: real payload rate and key-up at 1200 baud through an FM repeater, against the placeholders |
| PP-3 | RPMI: a message, a file and a receipt between two Aether DV stations through Aether HF on HF |
| PP-4 | RPMI: the same through VARA FM, and through Aether FM when it exists |
| PP-5 | Text: an ICS-213 sent by Aether DV opens in flmsg, and one sent by flmsg arrives in Aether DV's Inbox, over MT63-2KL on FM |
| PP-6 | Text: the same through Aether HF's MT63, once it exists |
