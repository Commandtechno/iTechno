//! Podcasts. Spotify has the audio of many, and of the others only the address where it is.

use librespot_core::date::Date;
use librespot_core::{Session, SpotifyUri};
use librespot_metadata::{Episode, Metadata, Show};

use super::batch::{batch, is_nothing};
use super::download::{Unavailable, ogg};
use super::metadata::{Contents, Cover, Track, largest, picture};
use crate::Res;

/// How many episodes of a show are synced, as many have hundreds.
const NEWEST: usize = 5;
const AUDIOBOOK: Unavailable =
  Unavailable("This is an audiobook. Those cannot be synced, as Spotify does not hand them out");
const NOT_THERE: Unavailable = Unavailable("Spotify does not have this, or not in your country");

/// A show, with its newest episodes that Spotify has the audio of, the newest first.
pub async fn show(session: &Session, uri: &SpotifyUri) -> Res<Contents> {
  let show: Show = get(session, uri).await?;
  if show.is_audiobook {
    return Err(AUDIOBOOK.into());
  }
  let episodes = batch::<Episode>(session, &ends(&show.episodes)).await?.into_iter().flatten().collect();
  let tracks = newest(episodes);
  if tracks.is_empty() && !show.episodes.is_empty() {
    return Err(Unavailable("This podcast is hosted outside of Spotify, which does not have its audio").into());
  }
  let cover = picture(&show.covers).unwrap_or(Cover::Tracks(vec![]));
  Ok(Contents { name: show.name, tracks, cover, releases: vec![] })
}

pub async fn episode(session: &Session, uri: &SpotifyUri) -> Res<Contents> {
  let episode: Episode = get(session, uri).await?;
  if episode.is_audiobook_chapter {
    return Err(AUDIOBOOK.into());
  }
  if ogg(&episode.audio).is_none() {
    return Err(Unavailable("This episode is hosted outside of Spotify, which does not have its audio").into());
  }
  let cover = picture(&episode.covers).unwrap_or(Cover::Tracks(vec![]));
  let name = format!("{} – {}", episode.name, episode.show_name);
  Ok(Contents { name, tracks: vec![uri.clone()], cover, releases: vec![] })
}

/// An episode as Music gets it, where the show takes the place of the artist and the album.
pub async fn track(session: &Session, uri: &SpotifyUri) -> Res<Track> {
  let episode = Episode::get(session, uri).await?;
  Ok(Track {
    uri: uri.to_uri()?,
    title: episode.name,
    artist: episode.show_name.clone(),
    album: episode.show_name.clone(),
    album_artist: episode.show_name,
    year: episode.publish_time.as_utc().year(),
    number: 0,
    disc_number: 0,
    released: Some(time(episode.publish_time)),
    cover: largest(&episode.covers),
  })
}

/// As the files that Apple sells have it.
fn time(date: Date) -> String {
  let date = date.as_utc();
  format!("{}T{:02}:{:02}:00Z", date.date(), date.hour(), date.minute())
}

async fn get<M: Metadata>(session: &Session, uri: &SpotifyUri) -> Res<M> {
  M::get(session, uri).await.map_err(|e| if is_nothing(e.kind) { NOT_THERE.into() } else { e.into() })
}

/// The episodes at both ends of a show, as many as one request takes. Every list seen so far goes from new to old, but
/// nothing says that all do.
fn ends(episodes: &[SpotifyUri]) -> Vec<SpotifyUri> {
  match episodes.len() {
    0..=50 => episodes.to_vec(),
    len => [&episodes[..25], &episodes[len - 25..]].concat(),
  }
}

fn newest(mut episodes: Vec<Episode>) -> Vec<SpotifyUri> {
  episodes.retain(|episode| ogg(&episode.audio).is_some());
  episodes.sort_by_key(|episode| std::cmp::Reverse(episode.publish_time));
  episodes.into_iter().take(NEWEST).map(|episode| episode.id).collect()
}

#[cfg(test)]
pub mod tests {
  use librespot_protocol::metadata as proto;

  use super::*;

  /// Made up, from this day of January.
  pub fn episode(id: u8, day: i32, hosted: bool) -> Episode {
    let mut episode = proto::Episode::new();
    episode.set_gid(vec![id; 16]);
    episode.set_name(format!("Day {day}"));
    episode.show.mut_or_insert_default().set_name("Tide Tables".into());
    let date = episode.publish_time.mut_or_insert_default();
    date.set_year(2026);
    date.set_month(1);
    date.set_day(day);
    let mut file = proto::AudioFile::new();
    file.set_file_id(vec![id; 20]);
    // that one is there for those hosted elsewhere too at times, and cannot be read
    file.set_format(if hosted { proto::audio_file::Format::OGG_VORBIS_96 } else { proto::audio_file::Format::AAC_24 });
    episode.audio.push(file);
    Episode::try_from(&episode).unwrap()
  }

  #[test]
  fn takes_the_newest_that_are_there() {
    let days = [9, 8, 3, 7, 6, 5, 4];
    let episodes = days.map(|day| episode(day as u8, day, day != 8)).to_vec();
    let ids = |days: &[u8]| days.iter().map(|day| episode(*day, 1, true).id).collect::<Vec<_>>();
    assert_eq!(newest(episodes), ids(&[9, 7, 6, 5, 4]));
    assert_eq!(newest(vec![episode(2, 2, true), episode(3, 3, true)]), ids(&[3, 2]));
    assert!(newest(vec![episode(1, 1, false)]).is_empty());
  }

  #[test]
  fn writes_the_date_in_full() {
    assert_eq!(time(episode(1, 9, true).publish_time), "2026-01-09T00:00:00Z");
    assert_eq!(time(Date::from_timestamp_ms(1_767_323_045_678).unwrap()), "2026-01-02T03:04:00Z");
  }

  #[test]
  fn looks_at_both_ends_of_a_long_show() {
    let all: Vec<SpotifyUri> = (0..=255).map(|id| episode(id, 1, true).id).collect();
    assert_eq!(ends(&all[..50]), all[..50]);
    let ends = ends(&all);
    assert_eq!((&ends[..25], &ends[25..]), (&all[..25], &all[231..]));
  }
}
