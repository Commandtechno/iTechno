# iTechno

Keeps Spotify playlists in the Mac's Music library, in the background. Finder syncs that library to an iPod.
One Rust program; needs macOS, `cargo` and Spotify Premium.

```
cargo install --locked --path .        # --locked matters: librespot does not build with the newest dependencies
itechno add PLAYLIST_LINK...           # choose what to sync; also: itechno remove PLAYLIST_LINK..., itechno list
itechno sync                           # sync all added playlists now; or only some: itechno sync PLAYLIST_LINK...
itechno install                        # optional: sync them every hour too, in the background
itechno uninstall                      # stop that; the playlists stay added
```

- **Login**: the first `sync` or `install` shows up as the device "iTechno" in Spotify's device picker (same network).
  Select it once.
- **Permission**: macOS may ask to let itechno control Music. It can ask again after a rebuild.
- **What it does**: downloads missing tracks as 256k AAC with tags, artwork and lyrics, and makes each Music playlist
  match the Spotify one. Tracks taken off a playlist stay in the library, and so does a playlist after `remove`.
- **Hourly sync**: always syncs the playlists added by then, so `add` and `remove` need no new `install`. Only one sync
  runs at a time: one that starts during another stops right away, and leaves its work to the next.
- **Lyrics**: plain text from Spotify, in the file itself, where Music and iPods show them. A track without any, or whose
  lyrics cannot be looked up, is added without. Only new downloads get them.
- **No database**: a track's comment (`spotify:track:ID`) and a playlist's description (`spotify:playlist:ID`) in Music
  record what is synced. Editing them makes itechno sync the item again. The playlists to sync are lines in a text file,
  `playlists.txt`, which can be edited too.
- **Speed**: Spotify allows about 25 tracks at once, then about 120 an hour. An interrupted sync picks up where it was.
- **Log**: `~/Library/Logs/iTechno.log`. The login and the list are in `~/Library/Application Support/iTechno`.

## iPod

Plug it in, select it in Finder, and under Music choose the playlists to sync.
**The first time, Finder erases the music already on an iPod that was not synced with this Mac's library.**

Version 1, which wrote to the iPod directly, is on the `main` branch.
