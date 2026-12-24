//! The sync itself: finds out what is missing, fetches it, hands it to Music and matches the playlists.

use std::collections::HashMap;
use std::fs::{self, File};
use std::path::Path;

use librespot_core::{Session, SpotifyUri};

use crate::{Res, audio, music, spotify};

/// What a sync tells its caller along the way.
pub enum Event {
  Playlist { name: String, tracks: usize },
  /// Downloading it now.
  Track { artist: String, title: String },
  TrackFailed { uri: String, error: String },
  PlaylistFailed { uri: String, error: String },
}

pub async fn sync(playlists: &[SpotifyUri], data: &Path, report: &impl Fn(Event)) -> Res<()> {
  let lock = File::create(data.join("lock"))?;
  lock.try_lock().map_err(|e| format!("Another sync is running ({e})"))?;

  let session = spotify::connect(data).await?;
  music::open()?;
  let mut library = music::library()?;

  let mut failures = 0;
  for uri in playlists {
    if let Err(e) = sync_playlist(&session, uri, &mut library, data, &mut failures, report).await {
      report(Event::PlaylistFailed { uri: uri.to_uri()?, error: e.to_string() });
      failures += 1;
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
  report: &impl Fn(Event),
) -> Res<()> {
  let playlist = spotify::playlist(session, uri).await?;
  report(Event::Playlist { name: playlist.name.clone(), tracks: playlist.tracks.len() });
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
async fn add_track(session: &Session, uri: &SpotifyUri, data: &Path, report: &impl Fn(Event)) -> Res<String> {
  let track = spotify::track(session, uri).await?;
  report(Event::Track { artist: track.artist.clone(), title: track.title.clone() });

  let base = data.join(uri.to_id()?);
  let [ogg, m4a, jpg] = ["ogg", "m4a", "jpg"].map(|extension| base.with_extension(extension));
  fs::write(&jpg, spotify::cover(session, &track).await?)?;
  fs::write(&ogg, spotify::download(session, uri).await?)?;
  audio::convert(&ogg, &m4a)?;

  let (id, location) = music::add(&track, &m4a, &jpg)?;
  fs::remove_file(&ogg)?;
  fs::remove_file(&jpg)?;
  // Music copies files into its own folder, unless its settings say to use them where they are
  if Path::new(&location) != m4a {
    fs::remove_file(&m4a)?;
  }
  Ok(id)
}
