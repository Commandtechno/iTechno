//! Spotify, through librespot.

mod collection;
mod download;
mod library;
mod login;
mod lyrics;
mod metadata;

pub use download::download;
pub use library::{entry_cover, library};
pub use librespot_core::Session;
pub use login::{connect, has_login, log_in};
pub use lyrics::lyrics;
pub use metadata::{Cover, Track, artwork, contents, cover, track};
