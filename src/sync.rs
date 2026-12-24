//! The sync itself: finds out what is missing, fetches it, hands it to Music and matches the playlists.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};

use librespot_core::{Session, SpotifyUri};

use crate::{Res, audio, music, playlists, spotify};

/// What a sync tells its caller along the way.
pub enum Event {
  /// Starting on it. `missing` of its tracks are not in Music yet.
  Playlist { uri: String, name: String, tracks: usize, missing: usize },
  /// Downloading it now.
  Track { artist: String, title: String },
  /// Its lyrics could not be looked up, so it goes without.
  NoLyrics { uri: String, error: String },
  TrackFailed { uri: String, error: String },
  /// Music has the playlist now, with all tracks that did not fail.
  PlaylistSynced { uri: String },
  PlaylistFailed { uri: String, error: String },
}

/// Holds off every other sync, in this program or another, for as long as it is kept.
fn lock(data: &Path) -> Res<File> {
  let lock = File::create(data.join("lock"))?;
  match lock.try_lock() {
    Err(TryLockError::WouldBlock) => Err("Another sync is running, try again when it is done".into()),
    locked => locked.map(|()| lock).map_err(Into::into),
  }
}

/// Looks up the names of added playlists that no sync has seen yet, which also shows whether Spotify has them.
pub async fn look_up_names(data: &Path) -> Res<()> {
  // a running sync looks up the names of what it syncs, and the next one does the rest
  let Ok(_lock) = lock(data) else { return Ok(()) };
  let session = spotify::connect(data).await?;
  for playlist in playlists::load(data)?.iter().filter(|playlist| playlist.name.is_none()) {
    let name = spotify::playlist(&session, &playlist.uri).await?.name;
    playlists::set_name(data, &playlist.uri, &name)?;
  }
  Ok(())
}

pub async fn sync(playlists: &[SpotifyUri], data: &Path, report: &(impl Fn(Event) + Sync)) -> Res<()> {
  let _lock = lock(data)?;
  let session = spotify::connect(data).await?;
  music::open()?;
  let mut library = music::library()?;

  let mut failures = 0;
  for uri in playlists {
    match sync_playlist(&session, uri, &mut library, data, &mut failures, report).await {
      Ok(()) => report(Event::PlaylistSynced { uri: uri.to_uri()? }),
      Err(e) => {
        report(Event::PlaylistFailed { uri: uri.to_uri()?, error: e.to_string() });
        failures += 1;
      }
    }
  }
  if failures > 0 {
    return Err(format!("{failures} failed, the next sync tries again").into());
  }
  Ok(())
}

/// `library` maps the Spotify URI of each synced track to its persistent ID in Music.
async fn sync_playlist(
  session: &Session,
  uri: &SpotifyUri,
  library: &mut HashMap<String, String>,
  data: &Path,
  failures: &mut usize,
  report: &(impl Fn(Event) + Sync),
) -> Res<()> {
  let playlist = spotify::playlist(session, uri).await?;
  let mut missing = HashSet::new();
  for track in &playlist.tracks {
    missing.insert(track.to_uri()?);
  }
  missing.retain(|track| !library.contains_key(track));
  report(Event::Playlist {
    uri: uri.to_uri()?,
    name: playlist.name.clone(),
    tracks: playlist.tracks.len(),
    missing: missing.len(),
  });
  // only for show, so no reason to fail
  let _ = playlists::set_name(data, uri, &playlist.name);
  let mut wanted = Vec::new();
  for track in &playlist.tracks {
    let track_uri = track.to_uri()?;
    if !library.contains_key(&track_uri) && !session.is_invalid() {
      match add_track(session, track, data, report).await {
        Ok(id) => {
          library.insert(track_uri.clone(), id);
        }
        Err(e) => {
          report(Event::TrackFailed { uri: track_uri.clone(), error: e.to_string() });
          *failures += 1;
        }
      }
    }
    wanted.extend(library.get(&track_uri).cloned());
  }
  music::mirror(&uri.to_uri()?, &playlist.name, &wanted)?;
  if session.is_invalid() {
    return Err("lost the connection to Spotify".into());
  }
  Ok(())
}

/// Downloads a track into the Music library, returning its persistent ID there.
async fn add_track(session: &Session, uri: &SpotifyUri, data: &Path, report: &(impl Fn(Event) + Sync)) -> Res<String> {
  let track = spotify::track(session, uri).await?;
  report(Event::Track { artist: track.artist.clone(), title: track.title.clone() });
  let (m4a, jpg) = download(session, uri, &track, data, report).await?;
  let (id, location) = music::add(&track, &m4a, &jpg)?;
  fs::remove_file(&jpg)?;
  // Music copies files into its own folder, unless its settings say to use them where they are
  if Path::new(&location) != m4a {
    fs::remove_file(&m4a)?;
  }
  Ok(id)
}

/// Downloads a track into `folder` as an AAC file that has its lyrics in it, and its cover.
async fn download(
  session: &Session,
  uri: &SpotifyUri,
  track: &spotify::Track,
  folder: &Path,
  report: &(impl Fn(Event) + Sync),
) -> Res<(PathBuf, PathBuf)> {
  let base = folder.join(uri.to_id()?);
  let [ogg, m4a, jpg] = ["ogg", "m4a", "jpg"].map(|extension| base.with_extension(extension));
  fs::write(&jpg, spotify::cover(session, track).await?)?;
  fs::write(&ogg, spotify::download(session, uri).await?)?;
  let lyrics = spotify::lyrics(session, uri).await.unwrap_or_else(|e| {
    report(Event::NoLyrics { uri: track.uri.clone(), error: e.to_string() });
    None
  });
  audio::convert(&ogg, &m4a)?;
  if let Some(lyrics) = lyrics {
    audio::add_lyrics(&m4a, lyrics)?;
  }
  fs::remove_file(&ogg)?;
  Ok((m4a, jpg))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::paths::Paths;
  use crate::test_folder;

  /// Goes as far as Music would take over: ITECHNO_TRACK=spotify:track:ID cargo test --locked -- --ignored --nocapture
  #[tokio::test(flavor = "multi_thread")]
  #[ignore = "downloads the track in ITECHNO_TRACK with the saved Spotify login"]
  async fn downloads_a_track_with_lyrics() {
    let paths = Paths::new(Path::new(&std::env::var("HOME").unwrap()));
    let folder = test_folder("downloads_a_track_with_lyrics");
    // connecting writes the login back, so this only lets it have a copy
    let login = folder.join("credentials.json");
    fs::copy(paths.data.join("credentials.json"), &login).unwrap();
    let session = spotify::connect(&folder).await;
    fs::remove_file(&login).unwrap();
    let session = session.unwrap();
    let uri = SpotifyUri::from_uri(&std::env::var("ITECHNO_TRACK").unwrap()).unwrap();
    let track = spotify::track(&session, &uri).await.unwrap();
    let report = |event| {
      if let Event::NoLyrics { error, .. } = event {
        panic!("{error}");
      }
    };
    let (m4a, _) = download(&session, &uri, &track, &folder, &report).await.unwrap();
    let tag = mp4ameta::Tag::read_from_path(&m4a).unwrap();
    println!("{} - {}: {}", track.artist, track.title, m4a.display());
    assert!(tag.lyrics().is_some_and(|lyrics| lyrics.lines().count() > 1));
  }
}
