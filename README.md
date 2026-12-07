# Tivicraft

**A TV guide and player for Android TV, made for the remote.** Tivicraft brings your own live TV playlists, a full
program guide, movies and shows, and a live sports hub together in one dark, fast, lean-back app. A small
management server lets you look after every TV in the family from one web page.

Tivicraft doesn't come with any channels or content. You add your own playlists and sources.

![The TV guide](screenshots/tv-guide.png)

## Install

**Downloader code: `4018306`**

1. On the TV, install **Downloader** from the Play Store or Amazon Appstore.
2. In Android's settings, allow Downloader to install unknown apps.
3. Open Downloader, enter `4018306`, and choose Install.

Or open this link on the TV, which always gives the newest version:

```
https://github.com/dansmits/tivicraft-releases/releases/latest/download/tivicraft.apk
```

- Runs on Android TV and Google TV boxes with 64-bit or 32-bit ARM processors: Nvidia Shield, onn. 4K and 4K Pro,
  Chromecast with Google TV and similar. One file covers both, and Android picks the right one.
- Android may warn that the app didn't come from a store. Choose to install anyway.
- To update, install a newer release over the old one. Your playlists and settings stay.

## What it does

### Live TV and the guide

- **Playlists:** M3U, Xtream Codes, Stalker portals and Dispatcharr servers, several at once.
- **Program guide:** a full-screen guide from XMLTV sources, with a preview picture of the channel you're on and
  the current program's details beside it. It follows the clock, and you can scroll a week ahead or back into the
  past.
- **Catch-up:** channels with replay are marked, and OK on a past program plays it from the start.
- **Channel groups** in a list beside the guide, with favourites, hidden and locked groups, and sorting by
  playlist order, name or your own order.
- **While watching:** a channel card with what's on now and next and a progress bar, playback controls, and a
  bar of player buttons (audio, subtitles, video tracks, display mode, sleep timer and more). Up and Down change
  channel.
- **Multiview:** up to four channels on screen at once, as many as your TV can decode.
- **History, recent channels, reminders and recordings.** A reminder pops up over whatever you're watching.
- **Parental controls:** a PIN for locked groups and channels.
- Program titles and group names show colour emoji, as Android draws them.

![The side menu open over the guide](screenshots/side-menu.png)

### VOD: movies and shows

- **One library:** your provider's movies and series and your Stremio add-ons' catalogs, side by side. A film
  your provider also has is matched to its add-on page, and the provider's copy is listed first.
- **Title pages** with artwork, description, rating, seasons and episodes.
- **Sources:** every copy found, from your provider and each add-on, with its quality. Debrid links work with your
  own debrid account.
- **Continue watching:** resume where you stopped. A finished episode is replaced by the next one.
- **My list,** watched ticks, and "mark season as watched".
- **Subtitles** from inside the video or from OpenSubtitles, with size, colour, outline, position and delay
  settings.
- **Next episode** with one press, or by itself at the end.

![VOD home](screenshots/vod.png)

### Sports hub

- Live and upcoming games with scores, refreshed every 30 seconds while games are live.
- For each game, the channels in your own playlists that are showing it, found from the guide.
- If the right channel isn't found, link it to that game yourself.
- Play a game's channel in the preview picture, then go full screen. Up and Down move through that game's
  channels.

![The sports hub](screenshots/sports.png)

### Search

- One search box for channels, programs in the guide, movies and shows.
- Channels show what's on now; programs are grouped by channel; titles show their posters.
- Voice search through the TV's microphone, on TVs that support it.

### Watch sync

- Optional sync with a self-hosted [scrob](https://github.com/ellite/scrob) server: what you watch and where
  you stopped, your watchlist as My list, and recommendation rows on VOD.
- Sign in with a code shown on the TV.

### Settings

- Settings pages for General, Playlists, EPG, Appearance, Playback, Parental controls, Other, Movies and shows,
  Watch sync and Sports.
- 18 colour themes, adjustable panel transparency and timeouts, and a choice of which player buttons to show.
- Longer text, like playlist addresses, can be typed on your phone: scan the QR code on the TV.

![Settings](screenshots/settings.png)

## Look and feel

- **Built for the remote.** The arrow keys, OK and Back do everything. Holding OK (or Menu) opens a menu for
  whatever is selected. Back always steps one level out, and asks before leaving the app.
- **Dark and quiet.** Dark panels, one accent colour, large clear type in the TV's own Roboto font. Lists wrap
  around, and the selected row stays in view.
- **The side menu previews.** Moving through TV, Sports, Recordings and My list shows each screen beside the
  menu before you go in.
- **Fast with big playlists.** Thousands of channels and a week of guide data load in the background, so the
  screen keeps moving while it updates.

## Management server

An optional web page, run in Docker on your own server. Each TV can be tied to it, and from there you can look
after them all.

![The management server's device list](screenshots/management-server.png)

- **Every TV in one place,** grouped by household. Each shows whether it's online, how many playlists it has, the
  address it connects from and its latest speed test.
- **Every setting of every TV,** laid out in the same order as the TV's own Settings pages. Changes reach the TV
  within seconds, and changes made on the TV show on the page. Copy one TV's setup to another.
- **Playlists, guide sources, add-ons and keys** can be set from the page. Passwords and keys are write-only: the
  page shows "set", never the value.
- **Actions:** reload playlists, refresh the guide, show a message on screen, clear the PIN, run a speed test,
  and send an app update. Android still asks on the TV before installing.
- **Accounts with roles:** administrator, manager, or viewer (look only).
- **Joining is opt-in.** A TV joins with the server's address and a join code, shows that it's managed, and can
  leave at any time while keeping its settings.
- **Never shared with the server:** favourites, history, watched titles, recordings or what's on screen.

### Running it

The image is public at `ghcr.io/dansmits/tivicraft-server`:

```yaml
services:
  tivicraft-server:
    image: ghcr.io/dansmits/tivicraft-server:latest
    container_name: tivicraft-server
    restart: unless-stopped
    ports:
      - "8787:8787"
    volumes:
      - ./data:/data
    environment:
      CHANNELBOARD_ADMIN_USER: admin
      CHANNELBOARD_ADMIN_PASSWORD: choose-a-password   # needed the first time; resets the password at each start
      CHANNELBOARD_ORG_NAME: Tivicraft
```

- The `data` folder must be writable by user 10001 inside the container: `sudo chown 10001:10001 data`.
- Open `http://<server>:8787`, log in, and read the join code at the top. On a TV: Settings > Remote
  administration, then enter the server's address and the code.
- The container speaks plain HTTP. A TV only accepts `http://` on its own local network, so for TVs elsewhere put
  the server behind a reverse proxy with HTTPS.
- If the proxy asks for a login, let these paths through without one, since TVs use their own device token:
  `/api/v1/enroll`, `/api/v1/sync`, `/api/v1/wait`, `/api/v1/schema`, `/api/v1/leave`, `/api/v1/speedtest*`
  and `/api/v1/app/apk`.

## Privacy

- No account, sign-up, ads or tracking.
- What you watch stays on the TV, unless you turn on Watch sync with your own scrob server.
- Add-ons, guide sources and playlists are only contacted when you add them. For subtitles and title details,
  only the title's public id is sent.

## Licence

Tivicraft is free software under the [GNU General Public License v3.0](https://www.gnu.org/licenses/gpl-3.0.html).
The source code is in [`source/`](source/): the Android TV app, the management server, and the shared types
between them. `source/android/build_apk.sh` builds the app.

## Screenshots

The screenshots show the app's built-in sample channels and made-up TVs, which is why logos and posters show as
initials. With your own playlists and add-ons you'll see real logos, posters and artwork.
