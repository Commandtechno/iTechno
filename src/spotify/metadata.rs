use librespot_core::{FileId, Session, SpotifyUri};
use librespot_metadata::{Artist, Metadata};

use crate::Res;

pub struct Playlist {
  pub name: String,
  pub tracks: Vec<SpotifyUri>,
}

pub struct Track {
  pub uri: String,
  pub title: String,
  pub artist: String,
  pub album: String,
  pub album_artist: String,
  pub year: i32,
  pub number: i32,
  pub disc_number: i32,
  cover: Option<FileId>,
}

/// A playlist and the tracks on it, without anything else that can be on one, such as podcast episodes.
pub async fn playlist(session: &Session, uri: &SpotifyUri) -> Res<Playlist> {
  let playlist = librespot_metadata::Playlist::get(session, uri).await?;
  let tracks = playlist.tracks().filter(|track| matches!(track, SpotifyUri::Track { .. })).cloned().collect();
  Ok(Playlist { name: playlist.name().to_owned(), tracks })
}

pub async fn track(session: &Session, uri: &SpotifyUri) -> Res<Track> {
  let track = librespot_metadata::Track::get(session, uri).await?;
  let names = |artists: &[Artist]| artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(", ");
  Ok(Track {
    uri: uri.to_uri()?,
    artist: names(&track.artists),
    album_artist: names(&track.album.artists),
    year: track.album.date.as_utc().year(),
    number: track.number,
    disc_number: track.disc_number,
    cover: track.album.covers.iter().max_by_key(|image| image.width).map(|image| image.id),
    title: track.name,
    album: track.album.name,
  })
}

/// The album cover, as a JPEG.
pub async fn cover(session: &Session, track: &Track) -> Res<Vec<u8>> {
  let id = track.cover.ok_or("no cover")?;
  Ok(session.spclient().get_image(&id).await?.to_vec())
}
