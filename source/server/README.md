# Tivicraft management server

One web page, served from a container on your own server, that every Tivicraft TV can be tied to. It keeps a
settings document per TV and keeps it in step both ways: a change on the TV shows on the page, and a change on
the page reaches the TV within seconds (the TV holds a long-poll open).

```bash
cd server
CHANNELBOARD_ADMIN_USER=admin CHANNELBOARD_ADMIN_PASSWORD='choose-a-password' docker compose up -d --build
```

Open `http://<server>:8787`, log in with that username and password, and read the **join code** at the top. On
the TV: Settings > Remote administration, enter the server address and the code.

## The page

- **Households.** Add a household, then open a TV and choose it under Household. TVs are listed by household;
  removing a household leaves its TVs ungrouped.
- **Names.** Each TV can be given a name on this page. The TV's own name stays as it is and shows underneath.
- **Settings.** Each TV opens to its settings, folded the way the TV's Settings menu is: General, Playlists, EPG
  (with its guide sources), Appearance and its sub-pages, Playback, Parental controls, Other, VOD
  (with its add-ons), Watch sync (the scrob server's address, its API key as "set", and the recommendations
  switch), Sports.
- **Playlists.** Under Playlists > Add a playlist, choose the type: M3U, Xtream Codes, Stalker Portal or
  Dispatcharr (a username and password, or an API key with the username left empty). Each type's details can be
  changed later in the same place.
- **Address.** The address each TV connects from. A TV on the server's own network shows the address its last
  internet speed test reported, since the server only sees its local address.
- **Speed test.** Asks a TV to measure its internet connection (Cloudflare's public speed test, the one
  speed.cloudflare.com uses; Cloudflare sees only the TV's address), its link to this server, or both. Each TV
  or a whole household at once. It takes about 15 seconds and playback may pause meanwhile. Needs the app from
  2026-11-19 or later; older apps are never asked.

## Updating the app on the TVs

1. Build the app on your computer (`android/build_apk.sh`). Every build gets a higher version number.
2. Give the server the app, either way:
   - Publish it as `tivicraft.apk` in a release of the public releases repository
     with a `version.json` beside it (`{"version_code": …, "version_name": "…"}`, from the APK)
     (`gh release create vYYYY.MM.DD tivicraft.apk version.json -R dansmits/tivicraft-releases --latest`). Log in as an
     administrator, and under **Tivicraft app** press **Download from GitHub**.
   - Or upload `android/build/outputs/apk/debug/channelboard-tv-debug.apk` under **Tivicraft app**.

   The server only accepts Tivicraft itself, either way.
3. Press **Send update** on a TV, **Update all** on a household, or **Update all TVs**.
4. On the TV, Android asks to install it. Its screen starts on **Cancel**: press Right to choose **Install**, then
   OK. If it's cancelled the page says so; after 10 minutes the button turns into **Send again**.

**Automatic updates.** With **Update TVs automatically** on (under **Tivicraft app**, administrators only), a TV
older than the app this server holds is sent it by itself at its next sync, without pressing Send. The TV downloads
it at once and installs it when Tivicraft is left (Home, another app, the TV going to sleep) or after 5 minutes with
nothing playing, nothing recording and no key pressed, so it never cuts into a programme. A TV that doesn't install
it is sent it again after 12 hours. Android 12 and later install it without asking once Tivicraft has updated itself
once (not after an `adb install`); Android 11 and older (the Shield) can't show Android's Install screen while the
app is in the background, so it appears the next time Tivicraft is opened: press Right, then OK. Only TVs with this
version of the app (`auto_update` in their features) are updated this way.

A TV can also look for itself: Settings > About > **Check for updates**. A TV joined to this server takes the app
this server holds (`/api/v1/app/info`, then `/api/v1/app/apk`), so you decide which version managed TVs get; a TV
that isn't joined, or whose server holds no app, takes GitHub's latest release. Either way the TV checks the file's
size and SHA-256 before Android installs it.

**Releases on GitHub.** The server looks up the repository's latest release when it starts and every 6 hours after
(only its details: the name, date, size and checksum), and **Check now** looks straight away. The page shows that
release beside the app the server holds, and says when they're the same file. Nothing is downloaded until the
administrator presses **Download from GitHub**; the server then downloads `tivicraft.apk` from the release, checks
it against GitHub's checksum, and treats it exactly as an upload. If the release is an older version than the app
the server holds (say, a build you uploaded by hand), the page asks before replacing it; the same version changes
nothing. GitHub's public API is used without a token, which allows 60 requests an hour from one address.

The TV must have Tivicraft open. It downloads the app from this server, checks it against what the server
announced, and hands it to Android's installer, which asks for **Install** on the TV (press it with the remote).
On Android 12 and later, once Tivicraft has updated itself once, later updates can install without asking.
Android only installs an update signed with the same key as the app already there, so only builds from your
computer are accepted.

Each TV must allow Tivicraft to install apps, once. If it isn't allowed, the TV opens that setting instead of
downloading (Settings > Apps > Security & restrictions > Unknown sources on a Shield; some TVs show the whole list of
apps, so pick Tivicraft), and the page shows the problem under that TV. Turn it on, then send the update again. A
TV whose Settings app has run since before the rename may still list Tivicraft as "Channelboard" until it restarts.

Android doesn't let an app reopen itself after an update, so the TV goes to its home screen; open Tivicraft again
there. The page shows the new version once it's open.

A TV has to get this version of the app by hand once (`android/build_apk.sh install`); until then the page says it
can't update itself. Build with both 32-bit and 64-bit ARM (the default), since the Onn boxes need 32-bit.

## Moving the server to a new address

A TV keeps the address it joined with. When the server moves (another computer, another port, or a new
address for TVs outside the home), tell the TVs before turning the old one off, or they stop syncing:

1. Stop the old server, copy its data folder (the database) to the new place, and start both again. The new one
   knows every TV, since a TV is known by its token, whose hash is in the database.
2. On the old server's page, as an administrator: **Move** in a TV's details, or **Move all** on a household (home
   TVs usually take the home network address, TVs elsewhere the HTTPS one). Type the new address.
3. Each TV asks the new address who it is (`/api/v1/hello`) and moves only if that server knows it under the same
   id. Otherwise it stays on the old server and the reason shows in its details. An `http://` address is refused
   unless the new server is on that TV's own network. Once moved, a TV appears on the new server's page.
4. Changes made on the old page after the copy aren't carried over; the TV's own settings are, at its next sync.

A TV whose old server is already gone can be moved on the TV: Settings > Remote administration > Server address,
then **Use this address**. It makes the same check, keeps its device id and token, and needs no join code. Only
TVs with this version of the app can be moved either way; older ones show "needs the latest app".

## Accounts

The administrator named in `CHANNELBOARD_ADMIN_USER` can add accounts under **Users**, each one of:

| Role | Can |
|---|---|
| Administrator | Everything, including accounts |
| Manager | Everything with TVs, households and settings, but not accounts |
| Viewer | Look only. No join code, no changes |

Everyone can change their own password. The password in `CHANNELBOARD_ADMIN_PASSWORD` sets the administrator's
again at every start, which is the way back in if it's forgotten. There is always at least one administrator.
A database from before accounts keeps its password as the administrator's.

## What it stores, and what it never does

- Every setting, the playlists (including their passwords), guide sources, add-ons, and the debrid and sports
  keys. This is your own server, so it holds them; the web page never shows a password or key back, only
  "set", and a box to replace it.
- Not stored: favourites, history, what was watched, recordings, the parental PIN. The page can clear a TV's PIN
  but never read it.
- It cannot run commands on a TV, read its files, see its screen or see what is being watched. The only actions
  are: reload playlists, refresh the guide, show a message, clear the PIN, run a speed test, install an app
  update (only Tivicraft, and only signed with the same key, as above), and move to a new server address (only
  administrators, and the TV checks the new server knows it first).
- Device tokens are kept as SHA-256 hashes; account passwords as argon2 hashes. Ten wrong join codes pause
  joining for a minute; five wrong logins pause login for a minute.

## HTTPS

The container speaks plain HTTP. Put it behind your reverse proxy for HTTPS if you reach it from outside your
home network. A TV refuses an `http://` address unless it is on the local network.

Behind a proxy on the server's own network, the page shows each TV's address from the proxy's `X-Forwarded-For`
(or `X-Real-IP`) header. That header is only believed when the connection comes from a private address.

## Environment

| Name | Meaning |
|---|---|
| `CHANNELBOARD_ADMIN_USER` | The administrator's username. Default `admin` |
| `CHANNELBOARD_ADMIN_PASSWORD` | Required the first time. Sets the administrator's password at every start |
| `CHANNELBOARD_ORG_NAME` | Shown on the page and on the TV as "Managed by" |
| `CHANNELBOARD_BIND` | Default `0.0.0.0:8787` |
| `CHANNELBOARD_DB` | Default `/data/channelboard.db` |
| `CHANNELBOARD_RELEASE_REPO` | The public GitHub repository (`owner/name`) whose latest release holds `tivicraft.apk`. Default `dansmits/tivicraft-releases`; empty turns the check off |

Licence: GPL-3.0, like the rest of Tivicraft.
