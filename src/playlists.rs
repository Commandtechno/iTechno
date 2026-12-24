//! The playlists to sync.

use librespot_core::SpotifyUri;

use crate::Res;

/// Accepts https://open.spotify.com/playlist/ID?si=... and spotify:playlist:ID.
pub fn parse(link: &str) -> Res<SpotifyUri> {
  let uri = || {
    let (_, rest) = link.split_once("playlist/").or_else(|| link.split_once("playlist:"))?;
    let id = rest.split(|c: char| !c.is_ascii_alphanumeric()).next()?;
    SpotifyUri::from_uri(&format!("spotify:playlist:{id}")).ok()
  };
  uri().ok_or_else(|| format!("Not a playlist link: {link}").into())
}

#[cfg(test)]
mod tests {
  use super::parse;

  #[test]
  fn links() {
    let uri = "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M";
    let url = "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=0123abcd";
    for playlist in [uri, url].map(|link| parse(link).unwrap()) {
      assert_eq!(playlist.to_uri().unwrap(), uri);
    }
    assert!(parse("https://open.spotify.com/album/37i9dQZF1DXcBWIGoYBM5M").is_err());
    assert!(parse("spotify:playlist:").is_err());
  }
}
