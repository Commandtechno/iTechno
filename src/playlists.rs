//! The playlists to keep synced: a text file with one link a line, each followed by the playlist's name once a sync has
//! seen it. It says what the user wants, not what is synced, and can be edited by hand.

use std::fmt;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use librespot_core::SpotifyUri;

use crate::Res;

const FILE: &str = "playlists.txt";
const COVERS: &str = "covers";

pub struct Playlist {
  pub uri: SpotifyUri,
  pub name: Option<String>,
}

impl fmt::Display for Playlist {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    let id = self.uri.to_id().map_err(|_| fmt::Error)?;
    write!(f, "https://open.spotify.com/playlist/{id}")?;
    self.name.iter().try_for_each(|name| write!(f, "  {name}"))
  }
}

/// Accepts https://open.spotify.com/playlist/ID?si=... and spotify:playlist:ID.
pub fn parse(link: &str) -> Res<SpotifyUri> {
  let uri = || {
    let (_, rest) = link.split_once("playlist/").or_else(|| link.split_once("playlist:"))?;
    let id = rest.split(|c: char| !c.is_ascii_alphanumeric()).next()?;
    SpotifyUri::from_uri(&format!("spotify:playlist:{id}")).ok()
  };
  uri().ok_or_else(|| format!("Not a playlist link: {link}").into())
}

pub fn load(data: &Path) -> Res<Vec<Playlist>> {
  let file = data.join(FILE);
  let text = match fs::read_to_string(&file) {
    Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
    text => text?,
  };
  let playlist = |line: &str| {
    let (link, name) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let uri = parse(link).map_err(|e| format!("{}: {e}", file.display()))?;
    let name = Some(name.trim().to_owned()).filter(|name| !name.is_empty());
    Ok(Playlist { uri, name })
  };
  text.lines().map(str::trim).filter(|line| !line.is_empty()).map(playlist).collect()
}

/// Returns whether it is new.
pub fn add(data: &Path, uri: &SpotifyUri) -> Res<bool> {
  edit(data, |list| {
    let new = list.iter().all(|playlist| playlist.uri != *uri);
    if new {
      list.push(Playlist { uri: uri.clone(), name: None });
    }
    new
  })
}

/// Returns whether it was there.
pub fn remove(data: &Path, uri: &SpotifyUri) -> Res<bool> {
  let removed = edit(data, |list| {
    let before = list.len();
    list.retain(|playlist| playlist.uri != *uri);
    list.len() < before
  })?;
  // only for show, so no reason to fail
  let _ = cover(data, uri).map(fs::remove_file);
  Ok(removed)
}

/// Notes the name of a playlist, if it is on the list.
pub fn set_name(data: &Path, uri: &SpotifyUri, name: &str) -> Res<()> {
  let name = Some(name.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|name| !name.is_empty());
  edit(data, |list| match list.iter_mut().find(|playlist| playlist.uri == *uri) {
    Some(playlist) if playlist.name != name => {
      playlist.name = name;
      true
    }
    _ => false,
  })?;
  Ok(())
}

/// The file with the cover of a playlist, once something has looked it up. It is another one when the cover changes.
pub fn cover(data: &Path, uri: &SpotifyUri) -> Option<PathBuf> {
  let start = format!("{}-", uri.to_id().ok()?);
  let mut files = fs::read_dir(data.join(COVERS)).ok()?.filter_map(Result::ok);
  Some(files.find(|file| file.file_name().to_string_lossy().starts_with(&start))?.path())
}

/// Where the cover that was made from this belongs.
pub fn cover_file(data: &Path, uri: &SpotifyUri, made_from: &impl Hash) -> Res<PathBuf> {
  let mut hasher = DefaultHasher::new();
  made_from.hash(&mut hasher);
  Ok(data.join(COVERS).join(format!("{}-{:016x}.jpg", uri.to_id()?, hasher.finish())))
}

/// Saves the cover of a playlist in place of the one before.
pub fn set_cover(data: &Path, uri: &SpotifyUri, file: &Path, jpeg: &[u8]) -> Res<()> {
  let old = cover(data, uri).filter(|old| old != file);
  fs::create_dir_all(data.join(COVERS))?;
  // as a whole or not at all, as the program can end at any time
  let new = data.join(COVERS).join(format!("{}.new", uri.to_id()?));
  fs::write(&new, jpeg)?;
  fs::rename(&new, file)?;
  old.map_or(Ok(()), fs::remove_file)?;
  Ok(())
}

/// Changes the list, and saves it if `change` says that it did. A sync can do this at the same time as someone at the
/// terminal, so only one gets to at a time, and the file is replaced as a whole.
fn edit(data: &Path, change: impl FnOnce(&mut Vec<Playlist>) -> bool) -> Res<bool> {
  let folder = File::open(data)?;
  folder.lock()?;
  let mut list = load(data)?;
  let changed = change(&mut list);
  if changed {
    let new = data.join(format!("{FILE}.new"));
    fs::write(&new, list.iter().map(|playlist| format!("{playlist}\n")).collect::<String>())?;
    fs::rename(&new, data.join(FILE))?;
  }
  Ok(changed)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::test_folder;

  const ONE: &str = "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M";
  const TWO: &str = "https://open.spotify.com/playlist/37i9dQZF1DX0XUsuxWHRQd";

  fn lines(data: &Path) -> Vec<String> {
    load(data).unwrap().iter().map(Playlist::to_string).collect()
  }

  #[test]
  fn links() {
    let uri = "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M";
    let url = "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=0123abcd";
    for playlist in [uri, url].map(|link| parse(link).unwrap()) {
      assert_eq!(playlist.to_uri().unwrap(), uri);
    }
    assert!(parse("https://open.spotify.com/album/37i9dQZF1DXcBWIGoYBM5M").is_err());
    assert!(parse("spotify:playlist:").is_err());
  }

  #[test]
  fn adds_once_and_removes() {
    let data = test_folder("adds_once_and_removes");
    let [one, two] = [ONE, TWO].map(|link| parse(link).unwrap());
    assert!(lines(&data).is_empty());
    assert!(add(&data, &one).unwrap());
    assert!(add(&data, &two).unwrap());
    assert!(!add(&data, &one).unwrap());
    assert_eq!(lines(&data), [ONE, TWO]);
    assert!(remove(&data, &one).unwrap());
    assert!(!remove(&data, &one).unwrap());
    assert_eq!(lines(&data), [TWO]);
  }

  #[test]
  fn remembers_names() {
    let data = test_folder("remembers_names");
    let [one, two] = [ONE, TWO].map(|link| parse(link).unwrap());
    add(&data, &one).unwrap();
    set_name(&data, &one, "Late  night\ndrive ").unwrap();
    set_name(&data, &two, "Not on the list").unwrap();
    assert_eq!(lines(&data), [format!("{ONE}  Late night drive")]);
    set_name(&data, &one, "").unwrap();
    assert_eq!(lines(&data), [ONE]);
  }

  #[test]
  fn keeps_the_last_cover() {
    let data = test_folder("keeps_the_last_cover");
    let [one, two] = [ONE, TWO].map(|link| parse(link).unwrap());
    assert_eq!(cover(&data, &one), None);
    for made_from in ["a", "b", "b"] {
      let file = cover_file(&data, &one, &made_from).unwrap();
      set_cover(&data, &one, &file, made_from.as_bytes()).unwrap();
      assert_eq!(cover(&data, &one), Some(file));
    }
    assert_eq!(fs::read(cover(&data, &one).unwrap()).unwrap(), b"b");
    assert_eq!((cover(&data, &two), fs::read_dir(data.join(COVERS)).unwrap().count()), (None, 1));
    remove(&data, &one).unwrap();
    assert_eq!(cover(&data, &one), None);
  }

  #[test]
  fn reads_a_list_edited_by_hand() {
    let data = test_folder("reads_a_list_edited_by_hand");
    let text = format!("\n  {ONE}?si=0123abcd\tRoad trip \n\nspotify:playlist:37i9dQZF1DX0XUsuxWHRQd");
    fs::write(data.join(FILE), text).unwrap();
    assert_eq!(lines(&data), [format!("{ONE}  Road trip"), TWO.to_owned()]);
    fs::write(data.join(FILE), "nonsense").unwrap();
    assert!(load(&data).err().unwrap().to_string().ends_with("playlists.txt: Not a playlist link: nonsense"));
    // a list that cannot be read is not overwritten
    assert!(add(&data, &parse(ONE).unwrap()).is_err());
    assert_eq!(fs::read_to_string(data.join(FILE)).unwrap(), "nonsense");
  }

  #[test]
  fn edits_at_the_same_time_all_count() {
    let data = test_folder("edits_at_the_same_time_all_count");
    let uris: Vec<SpotifyUri> =
      (0..40).map(|n| parse(&format!("spotify:playlist:37i9dQZF1DXcBWIGoYBM{n:02}")).unwrap()).collect();
    std::thread::scope(|threads| {
      for uri in &uris {
        threads.spawn(|| add(&data, uri).unwrap());
      }
    });
    assert_eq!(load(&data).unwrap().len(), uris.len());
  }
}
