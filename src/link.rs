//! Links to what can be synced.

use std::fmt;

use librespot_core::SpotifyUri;

use crate::Res;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
  Playlist,
  LikedSongs,
  Album,
  Track,
  Artist,
  /// A podcast.
  Show,
  Episode,
}

impl Kind {
  /// As Spotify calls it in links.
  pub fn name(self) -> &'static str {
    match self {
      Kind::Playlist => "playlist",
      Kind::LikedSongs => "collection",
      Kind::Album => "album",
      Kind::Track => "track",
      Kind::Artist => "artist",
      Kind::Show => "show",
      Kind::Episode => "episode",
    }
  }

  /// Whether Music gets a playlist of it, which for a show has its newest episodes. Everything else is already grouped
  /// by album and artist there, and on iPods too.
  pub fn is_list(self) -> bool {
    matches!(self, Kind::Playlist | Kind::LikedSongs | Kind::Show)
  }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Link {
  pub kind: Kind,
  id: String,
}

impl Link {
  pub fn liked_songs() -> Link {
    Link { kind: Kind::LikedSongs, id: "tracks".into() }
  }

  /// Takes links to Spotify's website and spotify: addresses.
  pub fn parse(text: &str) -> Res<Link> {
    // what follows can name something else, such as a track on the album
    let address = text.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = address.split(['/', ':']).filter(|part| !part.is_empty()).collect();
    if parts.ends_with(&["collection"]) || parts.ends_with(&["collection", "tracks"]) {
      return Ok(Link::liked_songs());
    }
    for pair in parts.windows(2) {
      let kinds = [Kind::Playlist, Kind::Album, Kind::Track, Kind::Artist, Kind::Show, Kind::Episode];
      if let Some(kind) = kinds.into_iter().find(|kind| kind.name() == pair[0]) {
        let id = pair[1].split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default();
        let link = Link { kind, id: id.into() };
        if link.uri().is_ok() {
          return Ok(link);
        }
      }
    }
    const WORKS: &str = "Playlists, albums, tracks, artists, podcasts and Liked Songs work.";
    Err(
      if parts.iter().any(|part| ["audiobook", "chapter"].contains(part)) {
        format!("Audiobooks cannot be synced, as Spotify does not hand them out: {text}. {WORKS}")
      } else if parts.iter().any(|part| part.ends_with("spotify.link") || part.ends_with("app.link")) {
        format!("Short links do not say what they lead to: {text}. Open it, and copy the link from there.")
      } else {
        format!("Not a link that can be synced: {text}. {WORKS}")
      }
      .into(),
    )
  }

  pub fn id(&self) -> &str {
    &self.id
  }

  /// What librespot knows it by, which does not work for Liked Songs.
  pub fn uri(&self) -> Res<SpotifyUri> {
    Ok(SpotifyUri::from_uri(&self.to_string())?)
  }

  pub fn url(&self) -> String {
    format!("https://open.spotify.com/{}/{}", self.kind.name(), self.id)
  }
}

/// The spotify: address.
impl fmt::Display for Link {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "spotify:{}:{}", self.kind.name(), self.id)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const ID: &str = "37i9dQZF1DXcBWIGoYBM5M";

  #[test]
  fn takes_links_and_addresses() {
    for kind in ["playlist", "album", "track", "artist", "show", "episode"] {
      let links = [
        format!("https://open.spotify.com/{kind}/{ID}"),
        format!("https://open.spotify.com/intl-de/{kind}/{ID}?si=0123abcd"),
        format!("open.spotify.com/{kind}/{ID}?highlight=spotify:track:{ID}"),
        format!("spotify:{kind}:{ID}"),
        format!("spotify:user:someone:{kind}:{ID}"),
      ];
      for link in links {
        let parsed = Link::parse(&link).unwrap();
        assert_eq!(parsed.to_string(), format!("spotify:{kind}:{ID}"), "{link}");
        assert_eq!(parsed.url(), format!("https://open.spotify.com/{kind}/{ID}"));
        assert_eq!(Link::parse(&parsed.url()).unwrap(), parsed);
      }
    }
    let liked = ["https://open.spotify.com/collection/tracks", "spotify:collection", "spotify:user:someone:collection"];
    for link in liked {
      assert_eq!(Link::parse(link).unwrap(), Link::liked_songs());
    }
    assert_eq!(Link::parse(&Link::liked_songs().to_string()).unwrap(), Link::liked_songs());
  }

  #[test]
  fn says_what_works_instead() {
    let error = |link: &str| Link::parse(link).unwrap_err().to_string();
    for kind in ["audiobook", "chapter"] {
      assert!(error(&format!("https://open.spotify.com/{kind}/{ID}")).starts_with("Audiobooks cannot be synced"));
    }
    assert!(error("https://spotify.link/abcdef").contains("copy the link from there"));
    for link in ["nonsense", "spotify:playlist:", "spotify:album:short", "https://open.spotify.com/collection/albums"] {
      assert_eq!(
        error(link),
        format!(
          "Not a link that can be synced: {link}. Playlists, albums, tracks, artists, podcasts and Liked Songs work."
        )
      );
    }
  }
}
