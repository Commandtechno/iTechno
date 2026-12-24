//! Spotify, through librespot.

mod collection;
mod download;
mod login;
mod lyrics;
mod metadata;
mod recordings;

pub use download::{Unavailable, download};
pub use login::{connect, has_login, log_in};
pub use lyrics::lyrics;
pub use metadata::{Contents, Cover, Track, artwork, contents, cover, track};
pub use recordings::recordings;
