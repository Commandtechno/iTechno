//! Spotify, through librespot.

mod batch;
mod collection;
mod creators;
mod download;
mod library;
mod login;
mod lyrics;
mod metadata;
mod podcasts;
mod recordings;

pub use batch::is_refusal;
pub use download::{Unavailable, download};
pub use library::{Details, details, library};
pub use librespot_core::Session;
pub use login::{connect, has_login, log_in};
pub use lyrics::lyrics;
pub use metadata::{Contents, Cover, Track, artwork, contents, cover, track};
pub use recordings::recordings;
