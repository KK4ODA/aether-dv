# Aether DV manual

This manual describes Aether DV 0.3.28.

Aether DV sends chat, files, ICS-213 messages, and position reports over D-STAR DV data and over ratflectors on the internet. It speaks the D-RATS protocol, so it works with D-RATS stations.

## Getting started

Aether DV has two parts. The engine, `aetherdv`, owns the radios and keeps traffic moving. The desktop app shows what the engine does and sends what you ask it to. The app talks to the engine on this computer only, at `127.0.0.1:7373` unless you choose another address.

### Install

The Windows `.exe` installer puts the app in `%LOCALAPPDATA%\Aether DV`. The `.msi` installer puts it in `Program Files\Aether DV`. Both include the engine and the command line tools.

On a Mac (Apple silicon), open the `.dmg` and drag **Aether DV** to **Applications**. The app is not notarised by Apple yet, so the first start is refused with "Apple could not verify Aether DV is free of malware". Click **Done**, open **System Settings**, then **Privacy & Security**, scroll down to the message about Aether DV and click **Open Anyway**. Confirm with your password, then start the app again and click **Open Anyway** in the box that appears. Updates from inside the app need no such step.

If the app still shows no window (one tester on macOS 26 Tahoe saw this), or macOS calls it "damaged" (versions up to 0.3.27 carry no signature), open **Terminal** and run this line once, then start the app as usual:

```
xattr -dr com.apple.quarantine "/Applications/Aether DV.app"
```

### Make a profile

The engine starts from a profile: one configuration file in TOML format that names your call sign, your database, and your ports. Make one in the app under **Station**:

1. Open **Station** in the section list. It works before any engine runs.
2. Under **New profile**, enter a **Profile name** and your **Call sign**, then click **New profile**.
3. Click **Add port**, choose the kind of port, and fill in its form. **Radio Setup** says which COM port and settings your radio needs.
4. Click **Save and start**.

See [Station](#station) for the rest. You can also write the file by hand, starting from an example in the `examples` folder of the source: `ic9700.toml`, `id52plus.toml`, or `tmd750.toml`. Each one explains its settings in comments.

The main settings in the file are:

- `callsign`: your call sign, with an SSID if you use one.
- `db`: the database file. Messages, chat history, and transfers are kept there.
- `files_dir`: where received files go, if not the [default folder](#files-and-folders).
- `[[port]]` with `kind = "serial"`: a radio, with its COM port in `path`, and `baud`, `profile`, and `mode` (`"slow"` or `"fast"`).
- `[port.civ]`: an optional CI-V connection, so the engine can read the radio's settings and route.
- `[port.route]`: optional repeater use. Without it, the port is direct (simplex).
- `[[port]]` with `kind = "ratflector"`: a ratflector, with `host` and `tcp_port`.

Relative paths are relative to the folder that holds the file. Set up the radio itself before the first start: **Radio Setup** has the menu settings for each radio.

### Start the engine

When the app opens without an engine, it shows the connect screen. The quickest way to start is **Start** beside a profile under **Station**. From the connect screen:

1. Enter the full path of your `.toml` file in **Configuration file**. Quotation marks around a pasted path are removed.
2. Click **Start the engine**. The button shows **Starting…** until the engine answers.
3. The app opens **Chat** with a plate for each port at the top.

The app remembers up to eight configuration files. Later, pick one from **Radio configuration**. **Remove from list** forgets the one shown.

The engine started by the app stops when you close the app. Nothing is sent or received while no engine runs.

### Connect to an engine you started yourself

Under "Or connect to an engine you started yourself", enter the **Token file** and the **Engine address**, then click **Connect**. The token file is named `aetherdv.token`. An engine you start yourself writes it next to its database. If the app says the installation has no bundled engine, start `aetherdv` yourself and connect this way.

## The main window

The window has a section list on the left, the port plates at the top, the open section in the middle, and a status line at the bottom.

Counts beside Chat and Messages show unread items, and the count beside Transfers shows transfers in progress. When your position is known, it appears at the foot of the section list.

Each port has a plate. A plate shows:

- the port name;
- the mode: **◇ Slow** (DV slow data), **◆ Fast** (DV fast data), or **⌁ Internet** (a ratflector);
- the state: **Starting**, **Connecting**, **Connected**, **Ready**, **Reconnecting**, **Radio not found**, **Connection lost**, or **Login refused**;
- how many stations were heard on it in the last hour;
- for a radio port, the route (**Direct**, or the repeater and its scope) and what the channel is doing.

A radio plate is a button. Click it to open [the port panel](#the-port-panel). Hover over a ratflector plate to see its address. With no ports, the strip says **No ports configured**.

The status line shows the latest event; hover over it for the full text. Drag the borders between panes to resize them, and double-click one to reset it.

## Keyboard shortcuts

Ctrl+1 to Ctrl+9 and Ctrl+L work in **Chat** while the app is connected. On a Mac, Cmd works in place of Ctrl.

| Keys | Where | Action |
| --- | --- | --- |
| Enter | Chat message field | Send the message |
| Ctrl+1 to Ctrl+9 | Chat | Open the first nine tabs |
| Ctrl+L | Chat | Clear the open tab |
| Escape | Any open menu | Close the menu |
| Up and Down arrows | Station menu | Move between items |
| Enter | Heard list | Open a conversation with the station |
| Menu key | Heard list | Open the station menu |
| Enter | Message list | Open the message |
| Left and Right arrows | Pane border | Move it 16 pixels |
| Shift with Left or Right | Pane border | Move it 64 pixels |
| Home and End | Pane border | Move it to its limit |
| Enter | Pane border | Reset it |
| Arrow keys | Map | Move the map |
| + or = | Map | Zoom in |
| - | Map | Zoom out |
| 0 | Map | Show every station |
| Up and Down arrows | Radio Setup list | Move between brands and radios |
| Right and Left arrows | Radio Setup list | Open or close a brand |
| Enter | Radio test fields | Start the test, or add the marker |

## Chat

Chat sends short lines to everyone on a port or to one station, and shows everything heard.

### Tabs

Each port has a tab. **All traffic** shows every port together. Opening a conversation adds a tab for that station, with its unread count. Click × on a station tab to close it.

**Clear** hides the lines in the open tab. The lines stay in the history. The tab then says when it was cleared, with **Show all** to bring the lines back.

### Sending a line

1. Choose the recipient in **To**. **Everyone (CQCQCQ)** comes first, then stations heard, then **Other call sign…**, which opens a field for any call sign up to eight characters.
2. Choose the port in **Send via**.
3. Type in the field marked "Type a message" and press Enter or click **Send**.

Below the field, a line estimates the time on air. When the port's route is not confirmed, it says messages wait, with **Review route** to open the port panel. **R2 is a gateway** appears when the radio's R2 would send data beyond the repeater.

### Line states

Each line you send shows its state at the right:

- **Queued**: waiting to go out. **Cancel** takes it back.
- **Waiting for receipt**: sent to one station, and no receipt yet. After a repeat it reads "Sent 2 times, waiting".
- **Delivered**: the station confirmed it.
- **No receipt**: every send went out and no receipt came back. The line may still have arrived. **Send again** sends it once more.
- **Transmitted**: sent with no receipt possible. Lines to everyone get no receipt, and D-RATS chat has no receipts.
- **Cancelled** or **Not sent**.

Receipts work only between Aether DV stations, with D-RATS compatible mode off. The port panel sets how many times a line is sent without one.

Other traffic is labelled: ping, ping reply (with the round trip time), echo, status, and position reports. A line about a received message has **Open**, and one about a received file has **Show file**.

### Heard stations

The **Heard** list shows up to 30 stations, newest first. Press Enter on one to open a conversation. Right-click a station for **Open conversation with**, **Ping**, **Get version of**, **Send file to**, and **Ping all stations**.

**Transfers in progress** shows each open transfer with its blocks acknowledged and its retries. **Cancel** stops one.

### Sending a file

Click **Send file…**, or drop a file anywhere on the chat. Files go to one station: choose it in **To** first, or open its tab. The **Send a file** dialog shows the **File**, **Size**, **To**, **Via**, and **Time on air**. Click **Send** to start or **Cancel** to stop.

The app sends files up to 4 MB. At DV slow data rates a large file takes hours, and the dialog warns about long transmissions. Other stations cannot use the channel while it is on air.

## Messages

Messages holds ICS-213 general messages, in the format D-RATS uses for forms.

The folders are Inbox, Outbox, Sent, and Drafts. Each row shows the station, the time, the subject, and the state. A message sent through a relay shows its addressee and relays, for example `W4DRS via W4DOC`. Select a row, or press Enter on it, to read the message.

### Writing a message

1. Click **New ICS-213**.
2. Enter **Send to station (callsign)**.
3. Leave **Send via** on **Where the station was last heard**, or choose a port.
4. To reach a station you cannot hear, enter one or two relay stations in **Relay through (optional)**, separated by spaces. See Relays below.
5. Fill in the ICS-213 boxes: Incident, To, Position, From, Position, Subject, and Message.
6. Click **Send**, or **Cancel** to stop.

A draft has **Send**. A failed message has **Retry**. A message that is **Queued** or **Sending** has **Cancel**, which stops it and marks it **Failed**.

### Delivery

The **Delivery** panel shows the message's state and a timeline of what happened, with the port and the evidence for each step. The states are **Draft**, **Queued**, **Sending**, **Handed off**, **Delivered**, **Unconfirmed**, **Failed**, **Expired**, and **Received**.

**Handed off** means the receiving station acknowledged every block. An Aether DV station that stores a message addressed to it then sends a receipt, and the message becomes **Delivered**. The timeline names the station that stored it and the time. D-RATS sends no receipt, so a message to a D-RATS station stops at **Handed off**. Aether DV never shows **Delivered** without a receipt.

A receipt is one short transmission. If none arrives within twice the receipt wait (90 seconds by default), the app asks the station again, up to three times, with the wait doubling each time. It asks only a station known to run Aether DV. A message that gets no answer stays **Handed off**. The asking stops when the engine restarts, but a receipt that arrives later still counts.

### Relays

A relay is a station that holds a message for a station out of reach and sends it on when it hears that station. Use one when the addressee cannot hear you but can hear a third station, such as a well-placed EOC or a hilltop station.

To send through a relay, enter its call sign in **Relay through (optional)**. Aether DV sends the message to the first relay. Each relay sends it to the next station on the route, and the last one sends it to the addressee. A route has at most three stations, counting the addressee. The message detail shows the whole route under **Route**.

When the addressee stores the message, its receipt travels back along the same stations, and the message becomes **Delivered** at your station. Until then it shows **Handed off**, which here means the first relay has it.

To relay for others, click **Relay** above the message list:

| Setting | What it does | Default |
|---|---|---|
| **Relay messages for other stations** | Turns relaying on. With it off, a message routed through this station stays in its Inbox. | Off |
| **Largest message on a radio port (bytes)** | Larger messages are relayed only over a ratflector. | 8192 |
| **Messages per hour on radio ports** | A limit on relayed messages sent on radio ports, to keep the channel free. | 10 |
| **Hold for (hours)** | A message that waits longer is marked **Expired**. | 24 |

Click **Save** to apply. The panel shows how many messages are waiting.

A message being relayed sits in the relay station's Outbox, marked **Relaying for** and the call sign of the station that wrote it. It stays **Queued** until its next station is heard on any port within the last hour, then goes on that port. The relay operator can **Cancel** it. A relay refuses a message that has already passed through it or has passed through four stations.

The route uses the same form as D-RATS, `RELAY;STATION`. A D-RATS station forwards a message routed through it when its "Automatically forward messages" setting is on, which is the D-RATS default. Aether DV relays a message from a D-RATS station in the same way. D-RATS sends no receipt, so a message that reaches or passes a D-RATS station stays **Handed off**.

## Transfers

Transfers lists every file sent and received. To send a file, use **Send file…** in Chat.

The table shows the file, the direction, the station, the port, the state, the progress, and the retries. A send shows **Handed off** when every block is acknowledged, and **Delivered** when the receiving station says it stored the file. Hover over **Delivered** to see the station and the time. Only Aether DV stations send this receipt. A receive ends at **Received**. A failed transfer shows the reason. While a port's channel is held, the state also names why, and the transfer's timers are paused.

A file over 256 blocks is marked "⚠ large". A D-RATS receiver can lose data in such a file without either side noticing.

**Cancel** stops a transfer. **Show file** opens the folder with a received file selected. **Open received files** opens the received files folder.

## Log

Log lists your station's traffic in a period and saves it as an ICS-309 Communications Log, the form a station keeps during an incident. It needs a connection to the engine.

The entries come from the engine's record of traffic: chat lines, station status, ICS-213 messages, and files, sent and received. Pings, version requests, and echo tests are left out. A message is listed from the time it was first sent, or when it was received. A draft that was never sent is not listed.

Choose the period under **Period**: **Today since midnight**, **Last 12 hours**, **Last 24 hours**, or **From and to** with a start and an end. **Port** shows one port's traffic, or **All ports**. **Include position reports** adds the position reports sent and received. In the first three periods, new traffic appears as it arrives. **Refresh** reads the list again.

Each row shows the time, who sent it (**From**), who it was for (**To**), the message number of an ICS-213 message (**Msg #**), the text, and the port. The text is the chat line, the message subject, or the file name and size. For a file sent or received the D-RATS way, the size is the compressed size. A message this station relayed for another has `Relayed:` before its subject, the writer under **From**, and the addressee and relays under **To**, such as `W4DRS via W4DOC`. A state follows the text when it is not the usual one, such as **Delivered**, **Handed off**, **Not sent yet**, or **Failed**.

The list holds the first 5000 entries of a period. With more, it says so; choose a shorter period.

### Saving an ICS-309

1. Choose the period and the port.
2. Fill in **Incident name**. **Radio operator name** and **Prepared by** (name and call sign) are optional. The app keeps all three on this computer.
3. Click **Save ICS-309**.

The engine writes two files to the Logs folder (see [Files and folders](#files-and-folders)), named after the incident and the time saved, such as `ICS-309 Flood drill 2026-12-09 1430.html`. Characters that a file name cannot hold become spaces. An earlier file of the same name is kept, and the new one gets a number. In the desktop app, **Show file** shows each file in its folder.

- The `.html` file is the form, black on white, to print from a web browser or save as PDF. It has the incident name, the operational period, the radio operator, the station ID, the log, who prepared it and when, and page numbers. Each page holds 25 lines. The last page is filled with blank lines for traffic written in by hand, such as voice traffic.
- The `.csv` file has the same entries for a spreadsheet, with the date, time, direction, kind, state, and port of each. A text that starts with `=`, `+`, `-`, or `@` gets an apostrophe in front, so a spreadsheet does not run it as a formula.

Your call sign is the station ID and follows the radio operator's name. Times in both files are in this computer's time zone at the time you save, and each page names the zone.

## The port panel

The port panel shows where a radio port's data goes and controls how it is sent. Click a radio port's plate to open it. Ratflector ports have no panel.

### Who receives your data

This part names who hears the port:

- **Direct (simplex)**: stations in range of this radio.
- **This repeater only**: stations in range of the repeater. The data stays local even when the repeater is linked to a reflector.
- **Linked reflector**: every repeater and hotspot linked to the reflector. That can change at any time.

After a repeater access check, it also shows when the repeater last acknowledged you.

### Route

On a repeater port, Aether DV holds sending until the radio's UR, R1, and R2 call signs match the route. The route state is one of:

- **Route OK**;
- **Checking the radio**;
- **Confirm the route**;
- **Radio set for another route**;
- blocked by the radio's UR setting.

With CI-V, the engine reads the call signs from the radio. A table compares the radio's values with the needed ones. Without CI-V, the panel lists what to set on the radio, and you confirm it with **The radio matches**. A port that sends to a linked reflector needs **Send to the reflector** first.

The other buttons are **Check the radio again**, **Set the radio for this route**, and **Radio setup help**. Setting the radio works only on tested models, and only when `allow_set = true` in `[port.civ]`. The panel warns when the radio's MY call differs from your call sign.

### Channel

This part shows the channel state and how many items are waiting. The states are:

- **Sending** and **Clear**;
- **Voice on the channel**, **Waiting after voice**, and **Repeater busy in another mode**;
- **Channel busy**, **Receiving**, and **Another station is still sending**;
- **Waiting for a turn**, **Leaving room for others**, and **Courtesy pause**;
- **Paused by you** and **Held until the route is OK**.

A meter shows the air time used in the last 10 minutes against the port's limit. **Pause sending** stops the port until **Resume sending**. **Pause for 30 minutes** stops it for that long.

### Repeater

Saved repeaters each have **Use** and **Remove**; the one in use shows **In use**. Choosing one changes where Aether DV expects the radio to be. Then tune the radio to the same repeater: sending waits until the route matches. To add one, fill in **Call sign and module** (such as "W4DOC B"), **Sends to**, and an optional **Name**, then click **Save repeater**.

### Sending settings

These settings are kept on this computer:

- **Bytes per transmission**: **180 bytes (tested)** always went out whole on the bench. **220 bytes (fewer transmissions, test first)** is unproven. If the radio drops bytes, blocks are resent and files are not damaged.
- **D-RATS compatible mode**: off, the port sends error-corrected frames. They get through a weak path, take about five times the air time, and only Aether DV stations read them. On, any D-RATS station reads them. Both kinds are always received.
- **Delivery check**: **Off**, **Receipt, 1 send**, **Receipt, up to 2 sends**, or **Receipt, up to 3 sends**, for chat lines to one station. Each receipt is a short transmission, so a busy net may want **Off**.

On a repeater port with CI-V, **Check access** sends one short check. The result shows the repeater's bit error rate and whether it is linked.

## Stations

Stations lists every station heard, newest first, with the time last heard, its software, its position, and its comment. With no stations it says **No stations heard yet.**

The top of the view shows your own position. Choose a port and click **Send my position** to send it once to everyone as D-PRS. It sends the live GPS fix if there is one, otherwise your fixed position. With neither, the button is disabled and **Set up my position** opens the setup.

## Map

Map shows stations that sent their position, and your own.

Drag to move the map. Use the mouse wheel, **+**, or **−** to zoom. Double-click zooms in on that point. **Fit** shows every station. The list beside the map gives each station's distance, bearing, and time heard. Choose **Miles** or **Kilometres** for distances.

### Offline maps

Street maps come from files stored on this computer, so the map works with no internet. Download each area once, while you have internet.

1. Move the map to the area you want.
2. Click **Offline maps**.
3. Under **Download the area on screen**, enter a **Name** and choose the **Detail**.
4. Click **Check size**, then **Download**. **Cancel** stops the download.

One area can hold at most 4 GB. In the list, **Show** moves the map to an area and **Delete** removes it. Outside every downloaded area, the map offers **Download this area**. Only the download uses the internet. The map data is OpenStreetMap, from the Protomaps daily build.

## My position

My position sets where your position comes from and how it is sent.

Under **Live position**, choose one source:

- **None**;
- **USB or serial GPS receiver**: choose the **Serial port** and the **Speed**. Most receivers use 4800 baud. **Refresh list** finds a GPS plugged in later.
- **Phone app (GPS2IP) over Wi-Fi, hotspot or Bluetooth**: choose the **GPS2IP connection method**, then the phone's address and port. Choose **Socket (recommended)** unless you need another. The view gives the matching GPS2IP settings for each method.

With a method that waits for the phone, Windows asks once whether `aetherdv` may accept connections. Allow it on public networks too, because Windows treats a phone hotspot as public.

Tick **Use a fixed position** to set a position for when the GPS has no fix. Enter latitude and longitude in decimal degrees (south and west are negative), or click **Use the current GPS fix**. Choose a **Symbol on maps** and a **Comment**.

**Send automatically** sends every 2, 5, 10, 15, 30, or 60 minutes, but only after moving 200 m. With more than one port, choose the port in **On port**.

Click **Save and use now** to apply the settings. They then replace `[gps]` and `[position]` in the configuration file, until you change those sections in the file. **Use the configuration file instead** removes the app's settings.

The serial and phone methods were tested with a simulated GPS on one computer. A real GPS2IP has not been tried yet.

## Station

**Station** lists the profiles in a folder and edits them. A profile is the configuration file the engine starts from. The app keeps any comments written in the file, and it refuses to save a profile the engine would refuse, with the engine's reason. Profiles are edited in the desktop app only.

### Profiles in a folder

Profiles are kept in `Documents\Aether DV\Profiles` unless you choose another folder: enter it in **Folder** and click **Show profiles**. **Show in folder** opens the folder.

Each row shows the profile, its call sign, and its number of ports, or why the engine would refuse it. The one the engine runs from says (running).

- **Edit** opens the profile.
- **Start** starts the engine from it. An engine started by the app from another profile stops first.
- **Duplicate** makes a copy under a new name, for example to try a change.
- **Rename** gives the profile a new name. Stop the engine before renaming the profile it runs from.

To delete a profile, delete its file in the folder. **New profile** makes an empty profile with a **Profile name** and a **Call sign**, and opens it.

### Editing a profile

The **Station** box holds the **Call sign**, the **Database file**, the **Received files folder**, the **Receipt wait (s)**, the **Largest incoming file (KiB)**, **Record captures at start**, the **Captures folder**, and the **Engine address**. A box left empty uses the default shown in it.

The **Ports** box lists the ports in order. **Edit** opens a port's form, **Up** moves it up the list, and **Remove** takes it out. To add one, choose its kind and click **Add port**. Close a port's form with **Done**.

| Kind | What it connects |
|---|---|
| **D-STAR radio** | An Icom or Kenwood D-STAR radio on a USB or serial port: **Data port**, **Radio**, **Data mode**, **Frame format**, and an optional **CI-V port** and **Route** |
| **Ratflector** | A D-RATS server on the internet: **Host**, **Port**, **Password**, and **Disabled** |
| **Packet modem** | An FM radio through a sound modem or TNC, in KISS or AGWPE: see Packet modems below |
| **HF or FM modem** | A data modem that connects to one station at a time: see HF and FM modems below |
| **MT63 text** | Chat and ICS-213 messages as MT63 text, read by stations that use flmsg: see MT63 text below |

Position and GPS are set under **My position**. The profile's own position settings are kept as written.

Click **Save** to write the file. For the profile the engine runs from, **Save and restart** saves and starts the engine again, because port changes take effect at the next start. With no engine running, **Save and start** saves and starts one. **Close** goes back to the list without saving.

### Packet modems

A packet modem port sends Aether DV traffic through any FM radio, using a sound modem on the computer or a TNC. The modem keys the radio; set it up first with its own instructions.

| Modem | **Protocol** | **Modem address** and **Modem port** |
|---|---|---|
| Direwolf | KISS | `127.0.0.1`, 8001 |
| UZ7HO Soundmodem | AGWPE | `127.0.0.1`, 8000 |
| A radio's built-in TNC, or a hardware TNC | KISS | Leave the address empty and enter the **Serial port** |

- Traffic goes as AX.25 UI frames from your call sign to `DRATS`. A D-RATS station on a KISS or AGWPE port reads them, and Aether DV reads what D-RATS sends, with or without an AX.25 header.
- AX.25 carries a call sign of at most six letters and digits, with an SSID of 0 to 15. The profile is refused if the station's call sign does not fit.
- **Modem speed** sets the timing only: 1200 baud passes through FM repeaters; 9600 baud needs a radio's data jack and simplex.
- **Frame format** works as on a D-STAR radio. Error-corrected frames also recover a packet the modem dropped.
- Tick **Through an FM repeater** to leave room for voice users, as on a D-STAR repeater.
- The timing assumes about 100 bytes a second at 1200 baud. That figure is an estimate until it is measured on the air.

### HF and FM modems

An HF or FM modem port carries Aether DV traffic through a data modem: Aether HF, VARA HF, VARA FM, Mercury, or Data2G. Aether DV drives the modem through RadioPost's modem interface (RPMI), the way RadioPost does. The station at the other end must run Aether DV and the same modem.

1. Start the modem program and set it up for your radio with its own instructions. Leave its host port at 8300 unless you need another.
2. Add a port of kind **HF or FM modem**, choose the **Modem**, and enter the **Modem address** if it is not `127.0.0.1:8300`.
3. Save and restart. The plate shows the modem's name when it is reached.

- The modem makes a connection to one station at a time. When something is waiting for a station, Aether DV calls it, sends, and hangs up after **Hang up after (s)** with nothing to send or receive (60 seconds by default). Traffic for another station waits until the link has been quiet for 2 seconds.
- A call that fails, because the station does not answer, fails what was waiting for it with the modem's reason. A message then shows **Failed** and can be retried or sent through a relay; a chat line shows **Not sent**.
- Chat to everyone needs a modem that carries broadcasts. Where it does not, the plate says one station at a time, and such a line shows **Not sent**.
- **Answer calls** lets other stations call this one. Clear it to call out only.
- **Aether HF** uses Aether HF's VARA-compatible port. To use Aether HF's own interface, with its broadcasts, run RadioPost's `radiopost-aether` adapter and choose **An RPMI adapter already running**.
- The modem corrects errors and resends, so frames go plain. Receipts for messages and files work as on any other port.

### MT63 text

An MT63 text port sends chat lines and ICS-213 messages as text in MT63, the mode many ARES and RACES groups use with flmsg on FM voice channels. Aether DV writes and reads flmsg's message format itself, so a station running flmsg reads a message from Aether DV, and Aether DV puts one from flmsg in its Inbox. No flmsg is needed on this computer.

The modem is fldigi, or a modem that carries broadcasts through RPMI:

1. In fldigi, leave XML-RPC on (port 7362 by default). Do not run flmsg against the same fldigi: both read the received text and each loses what the other takes.
2. Add a port of kind **MT63 text** and choose the **Mode**. MT63-2000 long interleave is the usual choice on FM; MT63-1000 short is common on HF.
3. Send a message with **Send via** set to this port. The other station must use the same mode.

- A chat line goes as `CQ DE KK4ODA: text`, or with the station's call sign in place of CQ. Received text appears in the port's chat tab, under the sending station when the line has that form.
- An ICS-213 goes in flmsg's format. MT63 acknowledges nothing, so the message ends **Unconfirmed** in Sent. Ask the other station to confirm by voice or by chat.
- MT63 carries plain characters only. Curly quotes and dashes are sent as plain ones, and other characters as `?`; the log says when that happened.
- Received flmsg messages are checked against their checksum. A damaged one is reported in the log and not stored. Forms other than ICS-213 are saved as files in the received forms folder.
- Files do not go over this port.
- Before sending, the port waits up to a minute while fldigi hears a signal above its squelch level.

Ratflectors added, changed, disabled or removed under **Ratflectors** are written to the running profile at once. Close the profile and open it again to see them in **Station**. Ratflectors that earlier versions kept apart from the file are moved into the profile at the first start.

## Ratflectors

A ratflector relays D-RATS traffic between stations over the internet. Every station connected to one hears every other, as on a shared channel. Nothing is stored for stations that are not connected.

Each ratflector has **Disable**, **Edit**, and **Remove**. Changes are written to the profile the engine runs from, so they last after a restart. An engine started with no file, such as one inside a test program, keeps them in its database instead, and shows ratflectors from its own configuration with **Edit in the file**.

**Disable** disconnects a ratflector and keeps its settings. Its plate and chat tab go away, and it is no longer offered in **Send via**. The list shows it as **Disabled**, with **Enable** to connect again. It stays disabled after a restart. Disabling cancels transfers in progress on it, and the app asks first when there are any. Chat lines waiting on it are marked as not sent.

### Adding a ratflector

1. Under **Add a ratflector**, pick one in **Fill in a public one**, or type the details.
2. Enter a **Name**. It labels the port's plate and chat tab.
3. Enter the **Host** without `http://` or a port. **This computer** fills in `127.0.0.1`.
4. Leave **Port** at 9000 unless told otherwise.
5. Enter a **Password** only if the operator gave you one. The user name sent is your call sign.
6. Click **Add and connect**.

Editing ends with **Save and reconnect**. Saving or removing cancels transfers in progress on that ratflector. A disabled ratflector is edited with **Save**, and it stays disabled.

The public list comes from the D-RATS project. It does not say which servers are up. Several belong to ARES groups that carry real traffic, so keep tests there to a few lines, a ping, and one small file.

### Running your own

On Windows, D-RATS includes a ratflector, `d-rats_repeater.py`. On Linux or a Raspberry Pi, run Aether DV's server, `aetherdv-rfd`. It is not in the installer yet. Build it from the source and start it:

```
cargo build --release -p aether-rfd
./target/release/aetherdv-rfd --listen 0.0.0.0:9000 --users users.txt
```

The users file holds one call sign and password per line. A ratflector reachable from the internet without a password relays anything anyone sends.

## Radio Setup

Radio Setup gives setup steps for each radio, by brand. It works without an engine.

Choose a radio in the list on the left. Its page shows DV slow data and fast data support, the connection, and the Aether profile name for the configuration file. Then come the setup steps, links, and field reports. Each radio has a confidence label:

- **Tested with Aether DV**;
- **Reported working**;
- **From manuals only**.

With no radio chosen, the page shows the steps that apply to every radio.

## Sounds

Sounds plays short tones for events, so you notice traffic while looking elsewhere. The tones go with what the screen shows and never replace it.

The events are:

- **Chat addressed to me**;
- **Chat to everyone (CQCQCQ)**;
- **Message (ICS-213) received**;
- **File received**;
- **Message or file handed off**;
- **Send or transfer failed**;
- **Port lost (radio or ratflector)**;
- **Port back up**;
- **Position report received**;
- **App update available**.

Tick or clear each event. **Play** plays its tone. **Play sounds** turns all of them on or off, and **Volume** sets the level. The settings stay on this computer.

## Diagnostics

Diagnostics shows the engine's event log and collects evidence when something goes wrong.

The log lists each event with its time, level, port, and text. Warnings and errors are marked.

The top line shows the app version and **Check for updates**. If the app started the engine, **Switch configuration…** stops it so you can choose another configuration file.

**Write support bundle** writes a `.tar` file with the log, transfer and message states, and captures. It holds no message text, passwords, or token. **Send to the developer** opens the upload page and shows the file.

### Radio test

A radio test records everything on every port: data, CI-V, and timing.

1. Describe the test in the field, such as "simplex, IC-9700 to ID-52 PLUS".
2. Click **Start test**.
3. Mark what you do as you go: **Keyed voice**, **Voice ended**, **Changed a radio setting**, or **Something went wrong**. Type any other note and click **Add marker**.
4. Click **Finish test**.
5. Click **Copy summary** and paste the summary where you report the test. Use **Send to the developer** only when asked for the full recording.

**Start another test** clears the card.

### About

The foot of the view credits D-RATS, which Aether DV builds on. Aether DV is free software under the GPL-3.0-or-later licence.

## Updates

The app updates itself from signed releases.

About 8 seconds after it opens, the app checks for a new version. **Check for updates** in Diagnostics checks at once and shows **Checking…**. If the server does not answer within 30 seconds, the app says so. A build without a release key cannot update itself, and Diagnostics says so.

When a version is available, a card shows it with its release notes. **Install and restart** downloads it, checks its signature, and installs it. **Later** hides the card.

Install between transfers. The engine started by the app stops during the update and does not restart by itself. If you run `aetherdv` from this installation yourself, stop it first.

## Working with D-RATS stations

Aether DV speaks the D-RATS protocol. With D-RATS stations it does chat, ping, version requests, status, file transfers, ICS-213 forms, and position reports.

On a radio port, turn on **D-RATS compatible mode** in the port panel to reach D-RATS stations. With it off, D-RATS stations cannot read what you send, though you still receive theirs. Ratflector ports have no frame setting.

Some things differ from D-RATS:

- D-RATS chat has no receipts. Lines to a D-RATS station show **Transmitted**.
- A message or file to a D-RATS station ends at **Handed off**, because D-RATS sends no delivery receipt.
- An ICS-213 message from Aether DV asks for a receipt with one extra element in the form's path. D-RATS reads the path by element name and ignores it.
- Aether DV accepts incoming files up to `max_incoming_kib`, 4096 KiB by default, and eight at a time. A larger offer is refused, and D-RATS reports it as interrupted.
- Received file names are made safe. An existing file is never overwritten: a second copy gets a number, such as `report (1).txt`.
- Aether DV never asks a sender to resume. It honours a resume that D-RATS asks of it.
- Block sizes are 256 bytes on DV slow data, 512 bytes on fast data, and 1024 bytes on ratflectors. All are within D-RATS limits.

Through a D-RATS ratflector, 250 scripted exchanges with an unmodified D-RATS station all passed: ping, version request, 1 KB file, 10 KB file, and ICS-213 form. The direct serial path to D-RATS and D-RATS over the air have not been tested yet.

## Command line

The engine, `aetherdv-cli`, and `aetherdv-bench` also run from a terminal. The installer puts them in the program folder.

Start the engine:

```
aetherdv --config ic9700.toml
```

`--token-file PATH` and `--api-listen ADDR` override the file's token path and address. `--version` prints the version. Ctrl+C stops the engine.

`aetherdv-cli` talks to a running engine:

```
aetherdv-cli --api 127.0.0.1:7373 --token-file PATH COMMAND
```

Its commands include `ports`, `stations`, `send PORT DST TEXT`, `ping PORT CALL`, `send-file PORT CALL PATH`, `transfers`, `route PORT`, `ics213 CALL SUBJECT MESSAGE`, `msg-send ID`, `msg-cancel ID`, `link PORT drats|ecc`, `relay [on|off]`, `bundle`, and `tail`. `relay` with no argument shows the relay settings; `relay on perHourRf=5` turns relaying on and sets a limit. Run `aetherdv-cli` with no command for the full list.

`aetherdv-bench` runs scripted tests against one station through a running engine. Two more tools are built from the source and are not in the installer: `aetherdv-cap show FILE` decodes a capture file, and `aetherdv-rfd` is the ratflector server.

## Files and folders

| What | Where |
| --- | --- |
| Received files | `Documents\Aether DV\Received\CALL`, unless `files_dir` is set |
| Database | The `db` path in the configuration file |
| Token, engine started by the app | `%APPDATA%\org.aetherdv.desktop\aetherdv.token` |
| Token, engine started by you | `aetherdv.token` next to the database, unless set otherwise |
| Engine console log | `aetherdv-console.log` in `%APPDATA%\org.aetherdv.desktop` |
| Previous run's console log | `aetherdv-console.prev.log` in the same folder |
| Offline maps | The `maps` folder in `%APPDATA%\org.aetherdv.desktop` |
| ICS-309 logs | `Documents\Aether DV\Logs\CALL`. With `files_dir` set, a `Logs` folder beside it |
| Captures and bundles | The path is shown when they are written |

On macOS the app data folder is `~/Library/Application Support/org.aetherdv.desktop`. On Linux it is `~/.local/share/org.aetherdv.desktop`.

Settings made in the app for one port, such as the frame format, are kept on this computer. Ratflectors added in the app, saved repeaters, and position settings are kept by the engine.

## Troubleshooting

**Radio not found** on a plate: the COM port in the configuration file is wrong, or another program has it open.

No answer from the radio over CI-V on an IC-9700: the two COM ports are swapped. Swap `path` in `[port]` and `[port.civ]`, then start the engine again.

**Reconnecting** on a ratflector plate: the host or port is wrong, the server is down, or a firewall blocks port 9000. The app keeps trying, waiting longer each time.

**Login refused**: the password is wrong or missing, or your call sign is not in the server's user list. Edit the ratflector and enter the password.

Connected to a ratflector but no stations heard: nobody else is connected, or they use another ratflector. Check that both stations use the same host and port.

A D-RATS station cannot read your traffic: turn on **D-RATS compatible mode** for that port.

Messages wait on a repeater port: the route is not confirmed. Click the plate and follow the **Route** section.

Transfers show many retries: the radio may drop data at the chosen transmission size. Set **Bytes per transmission** to **180 bytes (tested)**.

A USB GPS shows no data: try the other speed. A phone GPS shows no fix: check the address and port against the hints in **My position**, and allow `aetherdv` through Windows Firewall.

The engine closed on its own: the previous run's console log holds the error. Write a support bundle in **Diagnostics** and send it with a description of what happened.
