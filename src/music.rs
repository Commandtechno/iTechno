//! The Music app.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use crate::spotify::Track;
use crate::{Res, run};

fn script(args: &[&str]) -> Res<String> {
  run(Command::new("osascript").args(["-e", include_str!("music.applescript")]).args(args))
}

/// Starts Music hidden, or the script would bring its window up every hour.
pub fn open() -> Res<()> {
  run(Command::new("open").args(["-gja", "Music"]))?;
  Ok(())
}

/// The Spotify URI of each synced track, with its persistent ID in Music.
pub fn library() -> Res<HashMap<String, String>> {
  let listing = script(&["library"])?;
  let lines: Vec<&str> = listing.lines().collect();
  let (ids, uris) = lines.split_at(lines.len() / 2);
  Ok(uris.iter().map(|uri| uri.to_string()).zip(ids.iter().map(|id| id.to_string())).collect())
}

/// Adds a track, returning its persistent ID and where its file ended up.
pub fn add(track: &Track, audio: &Path, cover: &Path) -> Res<(String, String)> {
  let path = |path: &Path| path.to_str().map(str::to_owned).ok_or("path is not UTF-8");
  let added = script(&[
    "add",
    &track.uri,
    &path(audio)?,
    &path(cover)?,
    &track.title,
    &track.artist,
    &track.album,
    &track.album_artist,
    &track.year.to_string(),
    &track.number.to_string(),
    &track.disc_number.to_string(),
  ])?;
  let (id, location) = added.split_once('\n').ok_or("unexpected reply from Music")?;
  Ok((id.to_owned(), location.to_owned()))
}

/// Makes a playlist hold exactly the tracks with these persistent IDs.
pub fn mirror(uri: &str, name: &str, tracks: &[String]) -> Res<()> {
  let mut args = vec!["mirror", uri, name];
  args.extend(tracks.iter().map(String::as_str));
  script(&args)?;
  Ok(())
}
