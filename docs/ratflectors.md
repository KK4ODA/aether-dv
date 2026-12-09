# Ratflectors

A ratflector is a D-RATS relay on the internet. Every station connected to it receives every frame any other station sends, the same as stations sharing a radio channel. Aether DV and D-RATS connect to one over TCP, usually on port 9000. A ratflector stores nothing: a station that is not connected when a frame passes never gets it.

## Adding one in the app

Open **Ratflectors** in the left rail and fill in **Add a ratflector**:

- **Name**: what the app calls the port, for example `sewx` or `club`. Letters, digits, spaces, dots, dashes and underscores, up to 24 characters. It appears on the port plate and in chat.
- **Host**: the server's host name or IP address, without `http://` and without the port (for example `sewx.ratflector.com` or `192.168.1.20`).
- **Port**: the TCP port, nearly always `9000`.
- **Password**: only if the ratflector's operator gave you one. The user name sent is your call sign.

Click **Add and connect**. The port connects at once and its plate appears at the top of the window; no restart is needed. The app writes the ratflector into the profile the engine runs from (its configuration file) and connects to it each time the engine starts.

**Edit** changes the host, port or password and reconnects. **Remove** disconnects and forgets it. **Disable** disconnects it and keeps its settings, through restarts, until **Enable** connects it again; editing a disabled one leaves it disabled. Remove, Disable and an edit that reconnects all cancel the port's transfers in progress, and chat lines still waiting on it are marked failed.

Every ratflector in the profile (`[[port]]` with `kind = "ratflector"`) can be changed, disabled and removed in the app, which writes the change into the file and keeps its comments (design note 14 §1.3). A disabled one has `disabled = true`. Versions 0.3.21 to 0.3.25 kept ratflectors added in the app in the database; the first start of a later version moves them into the profile. A new ratflector cannot take the name of another port.

## Public ratflectors

A public ratflector is open to any licensed station. Everything sent through it reaches everyone connected, and anyone can connect, so do not send anything you would not say on the air.

The D-RATS project keeps a list of public ratflectors in [`ratflectors.yml`](https://github.com/ham-radio-software/ratflectors/blob/main/ratflectors.yml). On 2026-12-09 it listed seven, all on port 9000:

| Name | Host | Group |
|---|---|---|
| ae5he | `ae5he.ham-radio-op.net` | El Paso, Texas |
| k3pdr | `k3pdr.dstargateway.org` | Philadelphia Digital Radio Association |
| sewx | `sewx.ratflector.com` | Southeastern Weather Net |
| StTammany | `sttammany.ratflector.com` | St Tammany, Louisiana |
| pldares | `pldares.ratflector.com` | Paulding County ARES, West Metro Atlanta |
| gaares | `gaares.ratflector.com` | Georgia ARES |
| gwinnettares | `gwinnettares.ratflector.com` | Gwinnett County ARES, NE Metro Atlanta |

The list says nothing about which servers are up today, and `ae5he.ham-radio-op.net` did not resolve when it was checked. Several belong to ARES groups that use them for real traffic. Keep test traffic on them short: a few chat lines, a ping, one small file. Run long or repeated tests, such as the 50-round interop run, on a private ratflector.

## Private ratflectors

A private ratflector is one you run. Only the stations you tell about it connect, and you can require a password. Use one for testing, for a club or group net, and for stations on the same network.

Where the stations are decides the host to enter:

| Stations | Host | What else |
|---|---|---|
| All on the computer running the ratflector | `127.0.0.1` | Nothing |
| On the same home or club network | The computer's local IP address, for example `192.168.1.20` (in Windows: `ipconfig`, the IPv4 Address line) | Allow the ratflector through the computer's firewall on private networks |
| Anywhere on the internet | Your public IP address or a dynamic DNS name | Forward TCP port 9000 on your router to that computer, and turn on passwords |

A ratflector reachable from the internet without a password relays anything anyone sends, under your connection.

### With D-RATS on Windows

D-RATS includes its own ratflector, `d-rats_repeater.py`. This is the legacy ratflector D-RATS stations use, so it is also the one for interop tests. With D-RATS installed under MSYS2 (UCRT64), start it from the D-Rats folder:

```bash
cd ~/D-Rats && ./d-rats_repeater.py
```

In its window, on the **Settings** tab:

1. Tick **Accept incoming connections** and leave **Port** at `9000`.
2. For a ratflector others reach over the internet, tick **Require Authentication**, then **Edit Users** and add one line per station: the call sign, a space, and its password (for example `KK4ODA s3cret`). **Trust localhost** lets stations on the same computer in without a password.
3. Click **On**.

The first time, Windows asks whether to let Python accept connections: allow it on private networks. The settings and the user list are kept in `%APPDATA%\D-RATS-EV` (`repeater.config` and `users.txt`).

D-RATS itself then needs a port that points at this ratflector. In D-RATS **Preferences**, under **Radio**, edit or add a port of type **Network** with host `127.0.0.1` (or the ratflector computer's address) and port `9000`. A fresh D-RATS install has a network port pointing at `ref.d-rats.com`, which does not resolve. Its log then repeats `did not connect: Unable to connect ([Errno 11002] getaddrinfo failed)`, and Aether stations never appear in D-RATS.

To start both without opening a terminal, save these as `.bat` files (Notepad, **Save as type** **All files**). Start the ratflector first:

```bat
@echo off
set MSYSTEM=UCRT64
set CHERE_INVOKING=1
"C:\msys64\usr\bin\bash.exe" -lc "cd ~/D-Rats && ./d-rats_repeater.py"
if errorlevel 1 pause
```

```bat
@echo off
set MSYSTEM=UCRT64
set CHERE_INVOKING=1
"C:\msys64\usr\bin\bash.exe" -lc "cd ~/D-Rats && ./d-rats.py"
if errorlevel 1 pause
```

### With Aether's server on Linux or a Raspberry Pi

`aetherdv-rfd` is Aether's ratflector. It speaks the same protocol as `d-rats_repeater.py`, and drops duplicate frames that the legacy one forwards again. It is not yet part of the Windows release; build it from the source:

```bash
cargo build --release -p aether-rfd
```

```bash
./target/release/aetherdv-rfd --listen 0.0.0.0:9000 --users users.txt
```

`users.txt` has the same format as D-RATS's: one `CALLSIGN password` per line. Leave out `--users` to accept every station. `--legacy` makes it forward exactly as `d-rats_repeater.py` does, duplicates included.

## When a ratflector does not connect

The port plate shows the state, and Diagnostics has the full log.

- **Reconnecting** with "connect timed out" or "connection refused": the host or port is wrong, the server is down, or a firewall blocks port 9000. The app keeps retrying, waiting longer each time.
- **Login refused**: the server requires a password and the one entered is wrong or missing, or your call sign is not in its user list. Edit the ratflector and enter the password the operator gave you.
- Connected, but no stations heard: nobody else is connected, or they are on a different ratflector. Check that both stations use the same host and port. A D-RATS station must also have its own network port connected: look for `did not connect` in the D-RATS log.
