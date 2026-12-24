//! Spotify, through librespot.

mod download;
mod login;
mod metadata;

pub use download::download;
pub use login::{connect, has_login, log_in};
pub use metadata::{Track, cover, playlist, track};
