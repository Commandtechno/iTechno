# iTechno

Keeps Spotify playlists in the Mac's Music library, in the background. Finder syncs that library to an iPod.
One Rust program; needs macOS, `cargo` and Spotify Premium.

```
cargo install --locked --path .        # --locked matters: librespot does not build with the newest dependencies
itechno sync PLAYLIST_LINK...          # sync these playlists now
itechno install PLAYLIST_LINK...       # ... and every hour, in the background; run again to change the list
itechno uninstall
```

- **Login**: the first run shows up as the device "iTechno" in Spotify's device picker (same network). Select it once.
- **Permission**: macOS may ask to let itechno control Music. It can ask again after a rebuild.
- **What it does**: downloads missing tracks as 256k AAC with tags and artwork, and makes each Music playlist match
  the Spotify one. Tracks taken off a playlist stay in the library.
- **No database**: a track's comment (`spotify:track:ID`) and a playlist's description (`spotify:playlist:ID`) in Music
  record what is synced. Editing them makes itechno sync the item again.
- **Speed**: Spotify allows about 25 tracks at once, then about 120 an hour. An interrupted sync picks up where it was.
- **Log**: `~/Library/Logs/iTechno.log`. The login is in `~/Library/Application Support/iTechno`.

## iPod

Plug it in, select it in Finder, and under Music choose the playlists to sync.
**The first time, Finder erases the music already on an iPod that was not synced with this Mac's library.**

Version 1, which wrote to the iPod directly, is on the `main` branch.
