# fldigi, flmsg and FLAMP: source findings for a text-mode port

Compiled 2026-12-09 for design note 14 §4. Everything here is read from source; nothing was built, run or tried on the air. Lines marked **Derived** are computed from constants in the code.

| Repo | Remote | Commit | Version |
|---|---|---|---|
| fldigi | https://git.code.sf.net/p/fldigi/fldigi | `e7c3ab3709ad` | 4.2.13 (2026-07-29) |
| flmsg | https://git.code.sf.net/p/fldigi/flmsg | `5111dc278047` | 4.0.24 (2025-06-23) |
| flamp | https://git.code.sf.net/p/fldigi/flamp | `9d61ffe91404` | 2.2.14 (2024-09-16) |

Short names: F = fldigi, M = flmsg, A = flamp at those commits. The GitHub mirrors (github.com/w1hkj) stop in 2022 and match on every point spot-checked.

## 1. Driving fldigi

Use XML-RPC, `http://127.0.0.1:7362/RPC2`, HTTP POST (F:src/include/data_io.h:42-43). It is the only interface that both selects the mode and gives a byte-exact text path each way. The server binds every interface whatever its address setting (F:src/network/xmlrpc.cxx:183-188; F:src/xmlrpcpp/XmlRpcSocket.cpp:149).

| Step | Call | Notes |
|---|---|---|
| Mode | `modem.set_by_name("MT63-2KL")` or `("MT63-1KS")` | Exact, case-sensitive; an unknown name returns the string `No such modem`, not a fault (xmlrpc.cxx:667-694). MT63-2KL is 2000 Hz, interleave 64; MT63-1KS is 1000 Hz, interleave 32 (F:src/globals/globals.cxx:122, :125; F:src/mt63/mt63.cxx:359-374). |
| Send | `text.add_tx_queu(<text>)`, then `main.tx` | Raw bytes: no `^` codes, no CR added, no charset conversion; TX ends by itself when the queue is empty (xmlrpc.cxx:3595-3621, 1703-1722; F:src/dialogs/fl_digi.cxx:9808-9812). flmsg uses this path (M:src/utils/xml_io.cxx:121-135). |
| Done | poll `main.get_trx_state` until `RX` | `TX`, `RX` or `OTHER` (xmlrpc.cxx:2108-2130). |
| Receive | poll `rx.get_data` every 0.25 to 1 s | Base64 bytes since the last call by any client: destructive, no per-client cursor (xmlrpc.cxx:3721-3752). |
| Busy | `modem.get_quality` > `main.get_squelch_level` | MT63 quality is its FEC SNR, 0 to 99.9 (xmlrpc.cxx:944-958, 1390-1425). |
| Stop | `main.abort` | Ends TX at once; `main.rx` flushes the interleaver first (F:src/waterfall/waterfall.cxx:1674-1720). |

Traps:
- `rx.get_data` uses a 4096-byte buffer that is silently cleared when full (fl_digi.cxx:9284, :9335-9338): about 205 s at 20 characters a second (**Derived**). The copy is `strcpy`, so a 0x00 byte ends a read (:9317-9327).
- flmsg 4.0.24 polls `rx.get_data` once a second from launch (M:src/arq/arq.cxx:884-899). flmsg and another client on one fldigi take each other's bytes. The port must say so.
- `text.get_rx` returns the display widget's text, word-wrapped with inserted newlines (F:src/widgets/FTextRXTX.cxx:378-411). Not usable for flmsg.
- Do not call `main.flmsg_*` or `flmsg.*`: each marks flmsg online for 5 s and diverts fldigi's own extraction (xmlrpc.cxx:1837-1848).
- KISS (TCP 7342) carries MT63, but as fldigi's own binary frame, not text an flmsg station reads (F:src/misc/kiss_io.cxx:2390-2453). The ARQ socket (TCP 7322) sends received data to only the first of two clients (F:src/misc/arq_io.cxx:648-653) [inferred].

## 2. MT63 character set and timing

- MT63 carries 7-bit codes (F:src/mt63/mt63base.cxx:389). With "8-bit extended characters" on (the default, F:src/include/configuration.h:888-890), a byte at 0x80 or above goes as two symbols; 0x7F and 0x00-0x07 cannot be sent. Off, every byte above 0x7F becomes `.` (mt63.cxx:133-148).
- A port should send only LF and 0x20-0x7E.
- **Derived:** MT63-2K sends 20 characters a second, MT63-1K 10. Each over adds about 10.4 s: a 4 s start tone, the interleave filling and flushing, and a jam symbol (mt63.cxx:74-130; configuration.h:894-902). A 449-byte ICS-213 takes about 33 s on MT63-2KL and 55 s on MT63-1KS.

## 3. flmsg's ICS-213 on the air

### Form text

`header("<ics213>")` then one `lineout(tag, value)` per non-empty field (M:src/ics/ics213.cxx:262-270):

```
<flmsg>4.0.24
:hdr_fm:22 \nN0CALL 20260912153000
:hdr_ed:22 \nN0CALL 20260912152500
<ics213>
:inc:12 WINTER STORM
...
```

`lineout` writes the tag, the value's byte length in decimal, one space, the value, and LF; an empty value writes nothing (M:src/flmsg.cxx:227-236). `hdr_fm` and `hdr_ed` are `"\n" + call + " " + YYYYDDMMhhmmss` in UTC, day before month (flmsg.cxx:273-330, 464-495).

| Tag | ICS-213 box | Meaning |
|---|---|---|
| `:inc:` | 1 | Incident name |
| `:to:` | 2 | To |
| `:p1:` | 2 | Position of the addressee |
| `:fm:` | 3 | From |
| `:p2:` | 3 | Position of the originator |
| `:d1:` | 5 | Date |
| `:t1:` | 6 | Time |
| `:sb:` | 4 | Subject |
| `:s1:` | 8 | Approved by |
| `:p3:` | 8 | Approver's position |
| `:s2:` | 10 | Replied by |
| `:p4:` | 10 | Responder's position |
| `:d2:` | 10 | Reply date |
| `:t2:` | 10 | Reply time |
| `:mg:` | 7 | Message |
| `:rp:` | 9 | Reply |

Order and meanings: ics213.cxx:112-149; M:src/ics/ics213_tab.cxx. The reader takes the first occurrence of each tag, so a message containing `:rp:` text can confuse flmsg (flmsg.cxx:333-346).

### Wrap envelope

`xfr_via_socket()` (M:src/utils/wrap.cxx:675-699):

1. CRLF becomes LF.
2. `payload = "[WRAP:fn " + filename + "]" + form text`.
3. `check = CRC-16` of `payload`, as 4 upper-case hex digits.
4. Sent: `"\n\n\n... start\n[WRAP:beg][WRAP:lf]" + payload + "[WRAP:chksum " + check + "][WRAP:end]\n... end\n\n\n"`.

The file name is `CALL-YYYYMMDD-HHMMSSL-N.213` by default (flmsg.cxx:563-611).

The CRC (M:src/include/crc16.h:27-64) starts at 0xFFFF; per byte, XOR it in, then eight times shift right, XORing 0xA001 when bit 0 was set; no final XOR. That is CRC-16/MODBUS (check value `4B37` for `123456789`) for bytes below 0x80. For bytes at 0x80 and above, flmsg on x86 (signed `char`) gives a different value from flmsg on ARM, so a receiver should accept either; a sender should keep to ASCII.

A complete example, built from the source by the research, not captured (449 bytes, checksum `7414`):

```
\n\n\n... start\n[WRAP:beg][WRAP:lf][WRAP:fn N0CALL-20261209-153000L-1.213]<flmsg>4.0.24\n:hdr_fm:22 \nN0CALL 20260912153000\n:hdr_ed:22 \nN0CALL 20260912152500\n<ics213>\n:inc:12 WINTER STORM\n:to:15 SHELTER MANAGER\n:p1:18 LINCOLN HS SHELTER\n:fm:13 EOC LOGISTICS\n:p2:15 LOGISTICS CHIEF\n:d1:10 2026-12-09\n:t1:5 1530L\n:sb:17 COTS AND BLANKETS\n:mg:69 20 cots and 40 blankets leave EOC at 1600L.\nConfirm receipt by radio.\n[WRAP:chksum 7414][WRAP:end]\n... end\n\n\n
```

### Receiving

flmsg's `unwrapfile()` (wrap.cxx:442-594) is the reference: find `[WRAP:beg]`, then `[WRAP:lf]` or `[WRAP:crlf]`; take the text up to `[WRAP:chksum `; read four hex digits to `]`; require `[WRAP:end]`; verify, retrying with CRLF collapsed; check the `[WRAP:fn ...]` name (no `/`, `\`, `:`, `..`); then `<flmsg>`, `<ics213>` and the fields. A body may be compressed (`[b64:start]`, LZMA), which is off by default (M:src/utils/status.cxx:72). fldigi itself only finds the envelope and hands it to flmsg; it checks nothing (F:src/logger/rx_extract.cxx:322-399).

## 4. FLAMP

Plain text lines `<TAG len crc>{HASH}...` for PROG, FILE, ID, SIZE, DESC, DATA and CNTL, base64 blocks of 64 bytes by default, CRC-16/MODBUS masked to bytes (A:src/utils/amp.cxx:452-532; A:src/include/amp.h:160-171). Sent with `text.add_tx` and `main.tx`; received from the ARQ socket. Not used by Aether DV yet.

## 5. Not verified

Nothing was run. The rates and over times are derived. That flmsg's literal `^r` after `text.add_tx_queu` is harmless, and the ARQ socket's second-client defect, are readings of the code. HICS-213 and flmsg releases before 4.0.20 were not examined.
