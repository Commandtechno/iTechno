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
const AUDIOBOOK: &str = "This is an audiobook. Those cannot be synced, as Spotify does not hand them out";
const NOT_THERE: Unavailable = Unavailable { why: "Spotify does not have this, or not in your country", about: None };

/// A show, with its newest episodes that Spotify has the audio of, the newest first.
pub async fn show(session: &Session, uri: &SpotifyUri) -> Res<Contents> {
  let show: Show = get(session, uri).await?;
  let episodes = if show.is_audiobook { vec![] } else { batch(session, &ends(&show.episodes)).await? };
  Ok(show_contents(show, episodes.into_iter().flatten().collect())?)
}

fn show_contents(show: Show, episodes: Vec<Episode>) -> Result<Contents, Unavailable> {
  let tracks = newest(episodes);
  let cover = picture(&show.covers).unwrap_or(Cover::Tracks(vec![]));
  let why = if show.is_audiobook {
    AUDIOBOOK
  } else if tracks.is_empty() && !show.episodes.is_empty() {
    "This podcast is hosted outside of Spotify, which does not have its audio"
  } else {
    return Ok(Contents { name: show.name, tracks, cover, releases: vec![] });
  };
  Err(Unavailable { why, about: Some((show.name, cover)) })
}

pub async fn episode(session: &Session, uri: &SpotifyUri) -> Res<Contents> {
  Ok(episode_contents(uri, get(session, uri).await?)?)
}

fn episode_contents(uri: &SpotifyUri, episode: Episode) -> Result<Contents, Unavailable> {
  let name = format!("{} – {}", episode.name, episode.show_name);
  let cover = picture(&episode.covers).unwrap_or(Cover::Tracks(vec![]));
  let why = if episode.is_audiobook_chapter {
    AUDIOBOOK
  } else if ogg(&episode.audio).is_none() {
    "This episode is hosted outside of Spotify, which does not have its audio"
  } else {
    return Ok(Contents { name, tracks: vec![uri.clone()], cover, releases: vec![] });
  };
  Err(Unavailable { why, about: Some((name, cover)) })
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

  /// Made up too, with this many episodes.
  fn show(is_audiobook: bool, episodes: u8) -> Show {
    let mut show = proto::Show::new();
    show.set_gid(vec![1; 16]);
    show.set_name("Tide Tables".into());
    show.set_is_audiobook(is_audiobook);
    let mut image = proto::Image::new();
    image.set_file_id(vec![7; 20]);
    show.cover_image.mut_or_insert_default().image.push(image);
    for id in 0..episodes {
      let mut episode = proto::Episode::new();
      episode.set_gid(vec![id; 16]);
      show.episode.push(episode);
    }
    Show::try_from(&show).unwrap()
  }

  #[test]
  fn keeps_the_name_and_cover_of_what_cannot_be_synced() {
    let cover = Cover::Picture(format!("https://i.scdn.co/image/{}", "07".repeat(20)));
    let refused = |contents: Result<Contents, Unavailable>| {
      let e = contents.err().unwrap();
      (e.why, e.about.unwrap())
    };
    let elsewhere = refused(show_contents(show(false, 1), vec![episode(1, 1, false)]));
    assert!(elsewhere.0.starts_with("This podcast is hosted outside of Spotify"));
    assert_eq!(elsewhere.1, ("Tide Tables".into(), cover.clone()));
    assert_eq!(refused(show_contents(show(true, 1), vec![])), (AUDIOBOOK, ("Tide Tables".into(), cover)));
    // that is only empty
    assert!(show_contents(show(false, 0), vec![]).unwrap_or_else(|e| panic!("{e}")).tracks.is_empty());

    let uri = episode(1, 1, true).id;
    let elsewhere = refused(episode_contents(&uri, episode(1, 1, false)));
    assert!(elsewhere.0.starts_with("This episode is hosted outside of Spotify"));
    assert_eq!(elsewhere.1.0, "Day 1 – Tide Tables");
    assert_eq!(episode_contents(&uri, episode(1, 1, true)).unwrap_or_else(|e| panic!("{e}")).tracks, [uri]);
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
