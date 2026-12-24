//! Which tracks are the same recording. Singles often end up on an album too, and an artist would bring both.

use std::collections::{HashMap, HashSet};

use futures_util::{StreamExt, TryStreamExt, stream};
use librespot_core::date::Date;
use librespot_core::error::ErrorKind;
use librespot_core::{Session, SpotifyUri};
use librespot_metadata::album::AlbumType;
use librespot_metadata::external_id::ExternalId;
use librespot_metadata::{Album, Metadata, Track};

use super::Contents;
use crate::Res;

/// One of an artist's own.
pub struct Release {
  id: String,
  kind: AlbumType,
  date: Date,
  tracks: Vec<SpotifyUri>,
}

impl Release {
  pub fn new(album: &Album) -> Res<Release> {
    Ok(Release {
      id: album.id.to_uri()?,
      kind: album.album_type,
      date: album.date,
      tracks: album.tracks().cloned().collect(),
    })
  }

  /// The lowest one is the one to take a recording from. The ID settles what is left, the same way every time.
  fn rank(&self) -> (u8, Date, &str) {
    let kind = match self.kind {
      AlbumType::ALBUM => 0,
      AlbumType::EP => 1,
      AlbumType::SINGLE => 2,
      _ => 3,
    };
    (kind, self.date, &self.id)
  }
}

/// What to sync, each with all versions that would do, the best one first. Only artists have more than one: anything
/// else is complete as it is.
pub async fn recordings(session: &Session, contents: &Contents) -> Res<Vec<Vec<SpotifyUri>>> {
  if contents.releases.is_empty() {
    return Ok(contents.tracks.iter().map(|track| vec![track.clone()]).collect());
  }
  let look_up = |track: SpotifyUri| async move {
    let isrc = match Track::get(session, &track).await {
      Ok(track) => isrc(&track.external_ids),
      // Spotify has nothing on it, so nothing says that it is the same as another
      Err(e) if matches!(e.kind, ErrorKind::NotFound | ErrorKind::FailedPrecondition) => None,
      // taking it for another recording now could bring it in twice, so this waits for the next sync
      Err(e) => return Err(e),
    };
    Ok(isrc.map(|isrc| (track, isrc)))
  };
  let isrcs: Vec<_> = stream::iter(contents.tracks.clone()).map(look_up).buffer_unordered(8).try_collect().await?;
  Ok(group(&contents.releases, &isrcs.into_iter().flatten().collect()))
}

/// The number that a recording keeps wherever it is released. Labels write it with and without dashes.
fn isrc(ids: &[ExternalId]) -> Option<String> {
  let id = ids.iter().find(|id| id.external_type.eq_ignore_ascii_case("isrc"))?;
  let isrc: String = id.id.chars().filter(char::is_ascii_alphanumeric).collect();
  Some(isrc.to_ascii_uppercase()).filter(|isrc| !isrc.is_empty())
}

/// Puts the tracks with the same ISRC together. Those without one stay alone.
fn group(releases: &[Release], isrcs: &HashMap<SpotifyUri, String>) -> Vec<Vec<SpotifyUri>> {
  let mut preferred: Vec<&Release> = releases.iter().collect();
  preferred.sort_by_key(|release| release.rank());
  let mut versions: HashMap<&str, Vec<SpotifyUri>> = HashMap::new();
  for track in preferred.iter().flat_map(|release| &release.tracks) {
    if let Some(isrc) = isrcs.get(track) {
      let versions = versions.entry(isrc).or_default();
      if !versions.contains(track) {
        versions.push(track.clone());
      }
    }
  }
  // in Spotify's order, at the place of the best one
  let mut seen = HashSet::new();
  let tracks = releases.iter().flat_map(|release| &release.tracks).filter(|track| seen.insert(*track));
  let group = |track: &SpotifyUri| match isrcs.get(track) {
    None => Some(vec![track.clone()]),
    Some(isrc) => versions.get(isrc.as_str()).filter(|versions| versions[0] == *track).cloned(),
  };
  tracks.filter_map(group).collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  /// The same letter is always the same track.
  fn track(letter: char) -> SpotifyUri {
    SpotifyUri::from_uri(&format!("spotify:track:37i9dQZF1DXcBWIGoYBM5{letter}")).unwrap()
  }

  fn release(id: &str, kind: AlbumType, date: &str, tracks: &str) -> Release {
    let date = Date::from_iso8601(&format!("{date}T00:00:00Z")).unwrap();
    Release { id: id.into(), kind, date, tracks: tracks.chars().map(track).collect() }
  }

  /// `same` has the tracks of one recording in each word.
  fn grouped(releases: &[Release], same: &str) -> Vec<String> {
    let isrcs = same.split(' ').flat_map(|word| word.chars().map(move |letter| (track(letter), word.to_owned())));
    let groups = group(releases, &isrcs.collect());
    let letter = |track: &SpotifyUri| track.to_uri().unwrap().pop().unwrap();
    groups.iter().map(|group| group.iter().map(letter).collect()).collect()
  }

  #[test]
  fn prefers_albums_then_eps_then_singles() {
    let single = || release("1", AlbumType::SINGLE, "2001-01-01", "ab");
    let ep = || release("2", AlbumType::EP, "2002-01-01", "cd");
    let album = || release("3", AlbumType::ALBUM, "2003-01-01", "ef");
    // a, c and e are one recording, b is another, and d has no ISRC
    assert_eq!(grouped(&[single(), ep(), album()], "ace b f"), ["b", "d", "eca", "f"]);
    assert_eq!(grouped(&[album(), single(), ep()], "ace b f"), ["eca", "f", "b", "d"]);
    assert_eq!(grouped(&[single(), ep()], "ac b"), ["b", "ca", "d"]);
    assert_eq!(grouped(&[single()], "a b"), ["a", "b"]);
  }

  #[test]
  fn prefers_the_earlier_of_the_same_kind() {
    let late = || release("1", AlbumType::ALBUM, "2010-05-02", "a");
    let early = || release("2", AlbumType::ALBUM, "2010-05-01", "b");
    let same_day = || release("0", AlbumType::ALBUM, "2010-05-01", "c");
    for releases in [[late(), early(), same_day()], [same_day(), late(), early()], [early(), same_day(), late()]] {
      assert_eq!(grouped(&releases, "abc"), ["cba"]);
    }
  }

  #[test]
  fn keeps_what_has_no_isrc() {
    let releases =
      [release("1", AlbumType::ALBUM, "2010-05-01", "ab"), release("2", AlbumType::SINGLE, "2010-04-01", "bc")];
    // the same track on both is still only one
    assert_eq!(grouped(&releases, ""), ["a", "b", "c"]);
    assert_eq!(grouped(&releases, "b"), ["a", "b", "c"]);
  }

  #[test]
  fn reads_isrcs() {
    let id = |kind: &str, id: &str| ExternalId { external_type: kind.into(), id: id.into() };
    assert_eq!(isrc(&[id("upc", "1"), id("isrc", "qz-abc-12-00001")]).as_deref(), Some("QZABC1200001"));
    assert_eq!(isrc(&[id("ISRC", "QZABC1200001")]).as_deref(), Some("QZABC1200001"));
    assert_eq!(isrc(&[id("isrc", " ")]), None);
    assert_eq!(isrc(&[id("upc", "1")]), None);
  }
}
