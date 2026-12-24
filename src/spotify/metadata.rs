use librespot_core::{FileId, Session, SpotifyUri};
use librespot_metadata::{Artist, Metadata};

use crate::Res;

pub struct Playlist {
  pub name: String,
  pub tracks: Vec<SpotifyUri>,
  pub cover: PlaylistCover,
}

/// What the cover of a playlist is made from. While this stays the same, so does the cover.
#[derive(Clone, Hash)]
pub enum PlaylistCover {
  /// The address of a picture.
  Picture(String),
  /// Without a picture of its own, the covers of the first few albums on it.
  Tracks(Vec<SpotifyUri>),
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
  let tracks: Vec<_> = playlist.tracks().filter(|track| matches!(track, SpotifyUri::Track { .. })).cloned().collect();
  let attributes = &playlist.attributes;
  let cover = if let Some(picture) = attributes.picture_sizes.first() {
    PlaylistCover::Picture(picture.url.clone())
  } else if !attributes.picture.is_empty() {
    PlaylistCover::Picture(image_url(FileId::from_raw(&attributes.picture)))
  } else {
    PlaylistCover::Tracks(tracks.iter().take(20).cloned().collect())
  };
  Ok(Playlist { name: playlist.name().to_owned(), tracks, cover })
}

fn image_url(id: FileId) -> String {
  format!("https://i.scdn.co/image/{id}")
}

/// The cover of a playlist, as a JPEG. Spotify's own apps too put four albums on it, or one if there are fewer.
pub async fn playlist_cover(session: &Session, cover: &PlaylistCover) -> Res<Vec<u8>> {
  let url = match cover {
    PlaylistCover::Picture(url) => url.clone(),
    PlaylistCover::Tracks(tracks) => {
      let mut covers = Vec::new();
      for uri in tracks {
        covers.extend(track(session, uri).await?.cover.filter(|cover| !covers.contains(cover)));
        if covers.len() == 4 {
          break;
        }
      }
      match covers[..] {
        [a, b, c, d] => format!("https://mosaic.scdn.co/300/{a}{b}{c}{d}"),
        [first, ..] => image_url(first),
        [] => return Err("no cover".into()),
      }
    }
  };
  Ok(session.spclient().request_url(&url).await?.to_vec())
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
