//! The Music app.

use std::collections::HashMap;
use std::ffi::c_void;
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

/// Whether macOS lets this program control Music. That goes by the terminal it runs in, so the hourly job is asked about
/// separately.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Permission {
  Granted,
  Denied,
  NotAsked,
  /// macOS only says when Music is open.
  Unknown,
}

/// With `ask`, macOS asks the user if it has not yet, and this waits for the answer.
pub fn permission(ask: bool) -> Permission {
  // from AppleEvents.h and AEDataModel.h
  #[repr(C, packed(2))]
  struct Desc {
    kind: u32,
    data: *mut c_void,
  }
  #[link(name = "CoreServices", kind = "framework")]
  unsafe extern "C" {
    fn AECreateDesc(kind: u32, data: *const u8, size: isize, desc: *mut Desc) -> i16;
    fn AEDisposeDesc(desc: *mut Desc) -> i16;
    fn AEDeterminePermissionToAutomateTarget(target: *const Desc, class: u32, id: u32, ask: u8) -> i32;
  }
  let [bundle_id, any] = [*b"bund", *b"****"].map(u32::from_be_bytes);
  let music = b"com.apple.Music";
  let mut target = Desc { kind: 0, data: std::ptr::null_mut() };
  // SAFETY: `music` is as long as said and copied, and `target` is only used if it was made, until it is disposed of
  let status = unsafe {
    if AECreateDesc(bundle_id, music.as_ptr(), music.len() as isize, &mut target) != 0 {
      return Permission::Unknown;
    }
    let status = AEDeterminePermissionToAutomateTarget(&target, any, any, ask.into());
    AEDisposeDesc(&mut target);
    status
  };
  match status {
    0 => Permission::Granted,
    -1743 => Permission::Denied,
    -1744 => Permission::NotAsked,
    _ => Permission::Unknown,
  }
}

/// Opens Music and has macOS ask for the permission, if it is not settled yet.
pub fn ask_permission() -> Res<Permission> {
  open()?;
  // Music takes a moment to be there
  for _ in 0..50 {
    match permission(true) {
      Permission::Unknown => std::thread::sleep(std::time::Duration::from_millis(200)),
      known => return Ok(known),
    }
  }
  Err("Music did not open".into())
}

/// Opens the page of System Settings where a denied permission can be granted.
pub fn open_permission_settings() -> Res<()> {
  run(Command::new("open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Automation"))?;
  Ok(())
}

/// The Spotify URI of each synced track, with its persistent ID in Music.
pub fn library() -> Res<HashMap<String, String>> {
  let listing = script(&["library"])?;
  let lines: Vec<&str> = listing.lines().collect();
  let (ids, uris) = lines.split_at(lines.len() / 2);
  Ok(uris.iter().map(|uri| uri.to_string()).zip(ids.iter().map(|id| id.to_string())).collect())
}

/// Adds a track, with its cover if it has one. Returns its persistent ID and where its file ended up.
pub fn add(track: &Track, audio: &Path, cover: Option<&Path>) -> Res<(String, String)> {
  let path = |path: &Path| path.to_str().map(str::to_owned).ok_or("path is not UTF-8");
  let added = script(&[
    "add",
    &track.uri,
    &path(audio)?,
    &cover.map_or(Ok(String::new()), path)?,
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
