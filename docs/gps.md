# Live position from a GPS or a phone

Aether DV can send this station's position from a live GPS fix. The fix comes from a USB or serial GPS, or from a phone app that shares the phone's GPS over the network. GPS2IP on the iPhone is the app described here.

Set it up in the app under **My position** (since 0.3.20): choose the source, fill in the port or the phone's address, and click **Save and use now**. The view shows what to set in GPS2IP. Settings saved there replace `[gps]` and `[position]` in the configuration file until those sections change in the file. The rest of this page gives the same settings as configuration file lines, and explains the networks behind them.

The **Map** view shows this station and every station that has sent a position.

**Send my position** sends a fix that is less than 2 minutes old. Without one, it sends `[position]` if you have one. With `beacon_min = N`, the position also goes out by itself every N minutes, but only after the station has moved 200 m. The first goes out at the first fix.

## A USB or serial GPS

```toml
[gps]
serial = "COM9"      # Windows: the COM port in Device Manager
baud = 4800          # 4800 (the default) or 9600, as the receiver sends
```

If the Stations view says "no data for 10 s", the baud rate is usually wrong.

## GPS2IP on an iPhone

GPS2IP's **Connection Method** decides who connects to whom. Each method has its own line in `[gps]`. Use only one.

| GPS2IP Connection Method | In `[gps]` | Who connects |
|---|---|---|
| **Socket** | `tcp = "PHONE-ADDRESS:11123"` | The computer connects to the phone. |
| **TCP Client** | `listen = 11123` | The phone connects to the computer. |
| **UDP Client** | `udp = 11123` | The phone sends datagrams to the computer. |
| **UDP Push - Multicast** | `udp = PORT` and `group = "GROUP-ADDRESS"` | The phone sends to a multicast group; the computer joins it. |
| **TAIP UDP Server** | `udp = PORT` | The phone sends TAIP reports to the computer. |
| **WebSocket** | `websocket = 11124` | The phone connects to `ws://COMPUTER-ADDRESS:11124/`. |

Use **Socket** where you can. The phone's address stays the same, and Windows doesn't have to let a connection in. With the other methods, the phone needs the computer's address. The Stations view shows it under this station's row while there is no fix, for example "In GPS2IP choose TCP Client, address 172.20.10.3, port 11123."

The port in `[gps]` must match the port set in GPS2IP. The gear icon next to a method opens its settings. 11123 is GPS2IP's usual port.

In GPS2IP's message settings, turn on GGA and RMC. GGA carries the altitude, and RMC carries the course and speed. Aether DV also reads NMEA inside other text, TAIP `>RPV` reports (which have no altitude), and JSON with `lat` and `lon`. If data arrives but none of it is a position, the Stations view says so and quotes the start of the data.

GPS2IP must keep running while the phone's screen is off. If the fix stops when the phone locks, check GPS2IP's setting for running in the background.

### On the iPhone's hotspot

This is the usual setup in a vehicle or in the field, with no other network.

1. On the iPhone, open **Settings** > **Personal Hotspot** and turn on **Allow Others to Join**.
2. Join the laptop to the iPhone's hotspot by Wi-Fi, USB cable or Bluetooth.
3. In GPS2IP **Settings**, choose **Socket** under **Connection Method** and **Hotspot** under **Network selection**. Then turn GPS2IP on.
4. In the configuration file:

   ```toml
   [gps]
   tcp = "172.20.10.1:11123"
   ```

An iPhone is always 172.20.10.1 on its own hotspot. The laptop gets an address from 172.20.10.2 to 172.20.10.14, which can change each time it joins. So with **TCP Client**, **UDP Client** or **WebSocket**, check the address in the Stations view after each join.

Over Bluetooth, Windows must join the phone's network: pair the iPhone, then in **Control Panel** > **Devices and Printers**, right-click the iPhone, choose **Connect using** > **Access point**. The phone is then 172.20.10.1, as on Wi-Fi.

### On a shared Wi-Fi network

With the phone and the computer on the same Wi-Fi (at home, or an EOC network), choose **Wifi IP** under **Network selection**. With **Socket**, put the address GPS2IP shows into `tcp`. That address can change when the phone rejoins the network. A reserved address (a DHCP reservation in the router) keeps it fixed.

Some guest and public networks stop devices from reaching each other. Then no method works, and the phone's hotspot is the way round it.

### Cellular IP

**Cellular IP** is the phone's address on the mobile network. Mobile carriers don't let connections in to a phone, and the computer isn't on that network. It doesn't work with Aether DV.

### Windows Firewall

With **Socket** (`tcp`), the computer connects out and Windows has nothing to allow.

With `listen`, `udp` or `websocket`, Windows asks the first time whether aetherdv may accept connections. The question can open behind the Aether DV window. Windows usually treats a phone's hotspot as a **Public** network, so allow aetherdv on public networks. Alternatively, make the hotspot a private network: **Settings** > **Network & internet** > **Wi-Fi** > the hotspot's name > **Network profile type** > **Private network**. If you answered no earlier, allow aetherdv under **Windows Security** > **Firewall & network protection** > **Allow an app through firewall**.

## Testing status

The serial, Socket, TCP Client, UDP and WebSocket paths have been tested on one computer with a simulated GPS. A real GPS2IP has not been tried yet. GPS2IP's online manual couldn't be read for this guide, so three things are unconfirmed: the default multicast group, the format of the WebSocket messages, and which TAIP reports the app sends. If one of these methods doesn't give a fix, the line the Stations view quotes shows what the app sent.
