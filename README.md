# iTechno

Keeps Spotify playlists in the Mac's Music library, in the background. Finder syncs that library to an iPod.
One Rust program; needs macOS, `cargo` and Spotify Premium.

```
cargo install --locked --path .        # --locked matters: librespot does not build with the newest dependencies
itechno                                # the interface: setup the first time, then your playlists
```

The setup goes through the Spotify login, the permission to use Music, a first playlist, the optional hourly sync and
the iPod, and lets you pick one of the colors of the 2012 iPod nano. Skip what you like. After that: `a` or pasting a
link adds a playlist, `x` removes one, `s` syncs and `q` quits, which also ends a sync that runs in the interface. `g`
opens the setup again, to change the color or turn the hourly sync on or off. Its steps are numbered, and `1` to `6` go
straight to one. Next to the list is the cover of the selected playlist, or of the track being downloaded: a picture in
terminals that can show one, like Ghostty, kitty and iTerm2, and colored blocks in most others.

The same without the interface, for scripts and the hourly sync itself:

```
itechno add PLAYLIST_LINK...           # choose what to sync; also: itechno remove PLAYLIST_LINK..., itechno list
itechno sync                           # sync all added playlists now; or only some: itechno sync PLAYLIST_LINK...
itechno install                        # optional: sync them every hour too, in the background
itechno uninstall                      # stop that; the playlists stay added
```

- **Login**: the setup, or else the first `sync` or `install`, shows up as the device "iTechno" in Spotify's device
  picker (same network). Select it once.
- **Permission**: macOS asks to let your terminal control Music, and itechno itself once the hourly sync runs. It can
  ask again after a rebuild.
- **What it does**: downloads missing tracks as 256k AAC with tags, artwork and lyrics, and makes each Music playlist
  match the Spotify one. Tracks taken off a playlist stay in the library, and so does a playlist after `remove`.
- **Hourly sync**: always syncs the playlists added by then, so `add` and `remove` need no new `install`. Only one sync
  runs at a time: one that starts during another stops right away, and leaves its work to the next.
- **Lyrics**: plain text from Spotify, in the file itself, where Music and iPods show them. A track without any, or
  whose lyrics cannot be looked up, is added without. Only new downloads get them.
- **No database**: a track's comment (`spotify:track:ID`) and a playlist's description (`spotify:playlist:ID`) in Music
  record what is synced. Editing them makes itechno sync the item again. The playlists to sync are lines in a text file,
  `playlists.txt`, which can be edited too.
- **Speed**: Spotify allows about 25 tracks at once, then about 120 an hour. An interrupted sync picks up where it was.
- **Log**: `~/Library/Logs/iTechno.log`. The login, the list, the covers and the interface's settings are in
  `~/Library/Application Support/iTechno`.

## iPod

Plug it in, select it in Finder, and under Music choose the playlists to sync. The setup leads through this, but only
Finder ever syncs the iPod.
**The first time, Finder erases the music already on an iPod that was not synced with this Mac's library.**

Version 1, which wrote to the iPod directly, is on the `main` branch.
