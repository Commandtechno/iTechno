# iTechno

Keeps your Spotify music in the Mac's Music library, in the background: playlists, Liked Songs, albums, tracks, artists
and podcasts. Finder syncs that library to an iPod.
One Rust program; needs macOS, `cargo` and Spotify Premium.

```
cargo install --locked --path .        # --locked matters: librespot does not build with the newest dependencies
itechno                                # the interface: setup the first time, then what you sync
```

The setup goes through the Spotify login, the permission to use Music, something to sync, the optional hourly sync and
the iPod, and lets you pick one of the colors of the 2012 iPod nano. Skip what you like. After that: `a` opens your
Spotify library to add from, `x` removes something, `s` syncs and `q` quits, which also ends a sync that runs in the
interface. `g` opens the setup again, to change the color or turn the hourly sync on or off. Its steps are numbered, and
`1` to `6` go straight to one, except from the library, where numbers are part of what you look for.

The library has your playlists, also those in folders, Liked Songs, saved albums, followed artists and podcasts. Type to
narrow it down, and pick with the arrow keys: `enter` adds something, or removes it if it has a `✓`. `←` and `→` go
through the kinds, and `ctrl o` through the orders that Spotify has: Recents, Recently added, Alphabetical and Creator.
What you pinned is always at the top. If Spotify does not say what you played last, there are no Recents. A playlist
says how many tracks would be synced once you select it, without the podcasts and local files on it. A pasted link works
too, there and on the main screen, also for what is not in your library.

Next to the list is the cover of what is selected, or of the track being downloaded: a picture in terminals that can
show one, like Ghostty, kitty and iTerm2, and colored blocks in most others.

The same without the interface, for scripts and the hourly sync itself:

```
itechno add LINK...                    # choose what to sync; also: itechno remove LINK..., itechno list
itechno sync                           # sync all of it now; or only some: itechno sync LINK...
itechno install                        # optional: sync it every hour too, in the background
itechno uninstall                      # stop that; what was added stays
```

- **Links**: from Share in Spotify, or `spotify:` addresses. Liked Songs are `https://open.spotify.com/collection/tracks`.
  Audiobooks do not work, as Spotify does not hand them out.
- **Login**: the setup, or else the first `sync` or `install`, shows up as the device "iTechno" in Spotify's device
  picker (same network). Select it once.
- **Permission**: macOS asks to let your terminal control Music, and itechno itself once the hourly sync runs. It can
  ask again after a rebuild.
- **What it does**: downloads missing tracks as 256k AAC with tags, artwork and lyrics, and makes a Music playlist
  match each Spotify one and Liked Songs. Albums, tracks and artists get none: Music already groups them. Whatever is
  taken off a playlist or removed with `remove` stays in the library, and what several things share is downloaded once.
- **Artists**: their albums, singles and EPs, and new ones as they come out. Compilations and releases of others are left
  out. A recording that is on several of these, going by its ISRC, comes once: from the album, else from the EP, else
  from the single, and from the earlier release of two alike. One that was synced from a single stays when the album
  comes out. itechno says how many tracks that is before it adds them. Albums and tracks that you add yourself are
  always complete.
- **Podcasts**: a show becomes a playlist with its newest five episodes, and a single episode only goes into the library.
  They come as 128k AAC, with the show as artist and album and the genre Podcast, remember where you stopped, and are
  left out of shuffle. An episode that is off the playlist stays in the library, and can be deleted in Music for good.
  Some podcasts are hosted elsewhere and Spotify does not have their audio: itechno says so, and skips single episodes
  like that.
- **Hourly sync**: always syncs what was added by then, so `add` and `remove` need no new `install`. Only one sync
  runs at a time: one that starts during another stops right away, and leaves its work to the next.
- **Lyrics**: plain text from Spotify, in the file itself, where Music and iPods show them. A track without any, or
  whose lyrics cannot be looked up, is added without. Only new downloads get them.
- **No database**: a track's comment (`spotify:track:ID`) and a playlist's description (`spotify:playlist:ID`) in Music
  record what is synced. Editing them makes itechno sync the item again. What to sync are links in a text file, one a
  line, which can be edited too: `playlists.txt`, named so from when there were only playlists.
- **Speed**: Spotify allows about 25 tracks at once, then about 120 an hour. An interrupted sync picks up where it was.
- **Log**: `~/Library/Logs/iTechno.log`. The login, the list, the covers and the interface's settings are in
  `~/Library/Application Support/iTechno`.

## iPod

Plug it in, select it in Finder, and under Music choose the playlists, artists and albums to sync. The setup leads
through this, but only Finder ever syncs the iPod.
**The first time, Finder erases the music already on an iPod that was not synced with this Mac's library.**

Version 1, which wrote to the iPod directly, is on the `main` branch.
