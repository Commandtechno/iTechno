//! Spotify, through librespot.

mod download;
mod login;
mod lyrics;
mod metadata;

pub use download::download;
pub use login::{connect, has_login, log_in};
pub use lyrics::lyrics;
pub use metadata::{PlaylistCover, Track, cover, playlist, playlist_cover, track};
