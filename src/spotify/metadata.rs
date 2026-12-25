use std::collections::HashSet;

use librespot_core::{FileId, Session, SpotifyUri};
use librespot_metadata::image::Images;
use librespot_metadata::{Album, Artist, Metadata, Playlist};

use super::batch::batch;
use super::recordings::Release;
use super::{collection, podcasts};
use crate::Res;
use crate::link::{Kind, Link};

pub const LIKED_SONGS: &str = "Liked Songs";

/// What a link leads to.
pub struct Contents {
  pub name: String,
  pub tracks: Vec<SpotifyUri>,
  pub cover: Cover,
  /// What the tracks are on, if this is an artist.
  pub releases: Vec<Release>,
}

/// What a cover is made from. While this stays the same, so does the cover.
#[derive(Clone, Debug, Hash, PartialEq)]
pub enum Cover {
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
  /// The date and time that an episode came out, as files have it.
  pub released: Option<String>,
  pub cover: Option<FileId>,
}

pub async fn contents(session: &Session, link: &Link) -> Res<Contents> {
  match link.kind {
    Kind::Playlist => playlist(session, &link.uri()?).await,
    Kind::LikedSongs => liked_songs(session).await,
    Kind::Album => {
      let album = Album::get(session, &link.uri()?).await?;
      let tracks: Vec<_> = album.tracks().cloned().collect();
      let cover = picture(&album.covers).unwrap_or_else(|| first(&tracks));
      Ok(Contents { name: by(&album.name, &album.artists), tracks, cover, releases: vec![] })
    }
    Kind::Track => {
      let uri = link.uri()?;
      let track = librespot_metadata::Track::get(session, &uri).await?;
      let cover = picture(&track.album.covers).unwrap_or(Cover::Tracks(vec![]));
      Ok(Contents { name: by(&track.name, &track.artists), tracks: vec![uri], cover, releases: vec![] })
    }
    Kind::Artist => artist(session, &link.uri()?).await,
    Kind::Show => podcasts::show(session, &link.uri()?).await,
    Kind::Episode => podcasts::episode(session, &link.uri()?).await,
  }
}

/// A playlist and the tracks on it, without anything else that can be on one, such as podcast episodes.
async fn playlist(session: &Session, uri: &SpotifyUri) -> Res<Contents> {
  let playlist = Playlist::get(session, uri).await?;
  let tracks: Vec<_> = playlist.tracks().filter(|track| matches!(track, SpotifyUri::Track { .. })).cloned().collect();
  let attributes = &playlist.attributes;
  let size = attributes.picture_sizes.first().map(|size| size.url.as_str());
  let cover = playlist_picture(size, &attributes.picture).unwrap_or_else(|| first(&tracks));
  Ok(Contents { name: playlist.name().to_owned(), tracks, cover, releases: vec![] })
}

/// The picture of a playlist that has one, by its address or its ID.
pub fn playlist_picture(url: Option<&str>, id: &[u8]) -> Option<Cover> {
  match url {
    Some(url) => Some(Cover::Picture(url.to_owned())),
    None if !id.is_empty() => Some(Cover::Picture(image_url(FileId::from_raw(id)))),
    None => None,
  }
}

/// The last one liked is the first, as in Spotify.
async fn liked_songs(session: &Session) -> Res<Contents> {
  let mut saved = collection::saved(session, "collection").await?;
  saved.retain(|saved| saved.uri.starts_with("spotify:track:"));
  saved.sort_by_key(|saved| std::cmp::Reverse(saved.at));
  let tracks = saved.iter().map(|saved| SpotifyUri::from_uri(&saved.uri)).collect::<Result<_, _>>()?;
  Ok(Contents { name: LIKED_SONGS.into(), tracks, cover: liked_songs_cover(), releases: vec![] })
}

pub fn liked_songs_cover() -> Cover {
  Cover::Picture("https://misc.scdn.co/liked-songs/liked-songs-300.jpg".into())
}

/// An artist's own albums, singles and EPs. Compilations and releases of others are left out.
async fn artist(session: &Session, uri: &SpotifyUri) -> Res<Contents> {
  let artist = Artist::get(session, uri).await?;
  let releases: Vec<SpotifyUri> = artist.albums_current().chain(artist.singles_current()).cloned().collect();
  let albums: Vec<Album> = batch(session, &releases).await?.into_iter().flatten().collect();
  let mut seen = HashSet::new();
  let tracks: Vec<_> = albums.iter().flat_map(Album::tracks).filter(|track| seen.insert(*track)).cloned().collect();
  let cover = portrait(&artist).unwrap_or_else(|| first(&tracks));
  let releases = albums.iter().map(Release::new).collect::<Res<_>>()?;
  Ok(Contents { name: artist.name, tracks, cover, releases })
}

/// The name of a release or track with its main artist, as names alone say little in a list.
fn by(name: &str, artists: &[Artist]) -> String {
  artists.first().map_or(name.to_owned(), |artist| format!("{name} – {}", artist.name))
}

fn names(artists: &[Artist]) -> String {
  artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(", ")
}

pub fn largest(images: &Images) -> Option<FileId> {
  images.iter().max_by_key(|image| image.width).map(|image| image.id)
}

pub fn picture(images: &Images) -> Option<Cover> {
  largest(images).map(|image| Cover::Picture(image_url(image)))
}

pub fn portrait(artist: &Artist) -> Option<Cover> {
  picture(if artist.portraits.is_empty() { &artist.portrait_group } else { &artist.portraits })
}

fn first(tracks: &[SpotifyUri]) -> Cover {
  Cover::Tracks(tracks.iter().take(20).cloned().collect())
}

fn image_url(id: FileId) -> String {
  format!("https://i.scdn.co/image/{id}")
}

/// The cover as a JPEG. Spotify's own apps too put four albums on that of a playlist, or one if there are fewer.
pub async fn cover(session: &Session, cover: &Cover) -> Res<Vec<u8>> {
  let url = match cover {
    Cover::Picture(url) => url.clone(),
    Cover::Tracks(tracks) => {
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
  if let SpotifyUri::Episode { .. } = uri {
    return podcasts::track(session, uri).await;
  }
  let track = librespot_metadata::Track::get(session, uri).await?;
  Ok(Track {
    uri: uri.to_uri()?,
    artist: names(&track.artists),
    album_artist: names(&track.album.artists),
    year: track.album.date.as_utc().year(),
    number: track.number,
    disc_number: track.disc_number,
    released: None,
    cover: largest(&track.album.covers),
    title: track.name,
    album: track.album.name,
  })
}

/// The cover of the album or episode, as a JPEG, if there is one.
pub async fn artwork(session: &Session, track: &Track) -> Res<Option<Vec<u8>>> {
  let Some(id) = track.cover else { return Ok(None) };
  Ok(Some(session.spclient().get_image(&id).await?.to_vec()))
}

#[cfg(test)]
mod tests {
  use librespot_core::SessionConfig;

  use super::*;

  #[tokio::test]
  async fn a_track_without_a_cover_is_no_error() {
    // not connected, as there is nothing to ask for
    let session = Session::new(SessionConfig::default(), None);
    let none = String::new;
    let track = Track {
      uri: none(),
      title: none(),
      artist: none(),
      album: none(),
      album_artist: none(),
      year: 2026,
      number: 1,
      disc_number: 1,
      released: None,
      cover: None,
    };
    assert_eq!(artwork(&session, &track).await.unwrap(), None);
  }
}
