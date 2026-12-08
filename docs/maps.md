# Offline maps

The **Map** view draws streets, water, parks and place names from maps stored on this computer, so it works with no internet. You download each area once, while you have internet. The data is OpenStreetMap, from the [Protomaps](https://protomaps.com) daily build of the whole world.

## Download an area

1. Open **Map** and move the map to the area you want. The area downloaded is exactly the area on screen.
2. Click **Offline maps**.
3. Type a name, or leave it blank to use the largest place name on screen.
4. Choose the **Detail**:

   | Detail | Zoom | Shows |
   |---|---|---|
   | Highways and towns | 10 | Motorways, main highways, towns, rivers and lakes |
   | Main roads | 12 | Plus main roads and smaller places |
   | Every street and building | 14 | Every street, path and building, and neighbourhood names |
   | Most detail | 15 | The same, drawn more precisely; about twice the size of zoom 14 |

5. Click **Check size**. The app reads the build's index and gives the size before anything is downloaded.
6. Click **Download**. **Cancel** stops it; a cancelled download leaves nothing behind.

Sizes measured on the build of 8 December 2026:

| Area | Detail | Size |
|---|---|---|
| Georgia, the whole state (about 440 × 520 km) | Main roads (12) | 81 MB |
| Georgia, the whole state | Every street and building (14) | 335 MB |
| Atlanta metro (about 75 × 78 km) | Main roads (12) | 7.8 MB |
| Atlanta metro | Every street and building (14) | 41 MB |
| Downtown Atlanta (about 14 × 13 km) | Most detail (15) | 10 MB |
| 5.5 × 5.5 km of downtown Atlanta | Every street and building (14) | 2.8 MB |

Rural areas are much smaller than cities at the same detail. Every download also includes the world at low zoom, so the whole world shows coarsely once any map is downloaded.

The largest download is 250,000 map tiles or 4 GB. Georgia at zoom 14 is 74,000 tiles, so a state of that size fits in one download; for a larger region, download several areas.

## Using the maps

- Where several downloaded maps overlap, the newest is shown.
- Outside every downloaded area, the map shows the coarser detail it has and says **No detailed offline map here**, with **Download this area**.
- Beyond a map's detail (zoom in further than it was downloaded), the map enlarges what it has.
- With the **Offline maps** panel open, each downloaded area is outlined on the map. **Show** moves the map to it; **Delete** removes it.

The browser preview of the UI (without the desktop app) shows grid squares and stations only.

## Where the files are

Each map is one PMTiles file in the `maps` folder of the app's data folder:

- Windows: `%APPDATA%\org.aetherdv.desktop\maps`
- macOS: `~/Library/Application Support/org.aetherdv.desktop/maps`
- Linux: `~/.local/share/org.aetherdv.desktop/maps`

Copy a file to another computer's `maps` folder to use it there without downloading again. Any PMTiles file of Protomaps basemap vector tiles works the same way, so a map made with the `pmtiles extract` command can be placed there too.

## What is sent over the internet

Only the download talks to the internet. It reads the list of builds from `build-metadata.protomaps.dev` and then the parts of the build it needs from `build.protomaps.com`, so that service learns the area downloaded. Looking at a map, moving it and zooming send nothing.

The map data is © OpenStreetMap contributors, available under the [Open Database License](https://www.openstreetmap.org/copyright).
