//! Audio from Spotify. Derived from oggify (https://github.com/pisto/oggify, see LICENSE).

use std::error::Error;
use std::fmt;
use std::io::Read;
use std::time::Duration;

use librespot_audio::{AudioDecrypt, AudioFile};
use librespot_core::{FileId, Session, SpotifyUri};
use librespot_metadata::audio::{AudioFileFormat, AudioFiles, AudioItem};

use super::metadata::Cover;
use crate::Res;

/// Spotify does not have this, or not in the user's country, or not yet. Trying again soon does not help.
#[derive(Debug)]
pub struct Unavailable {
  pub why: &'static str,
  /// The name and the cover, if Spotify has at least those.
  pub about: Option<(String, Cover)>,
}

impl Unavailable {
  pub const TRACK: Unavailable = Unavailable { why: "not available on Spotify", about: None };
}

impl fmt::Display for Unavailable {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    f.write_str(self.why)
  }
}

impl Error for Unavailable {}

/// The best of the files that can be converted. Podcasts have only the last kind.
pub fn ogg(files: &AudioFiles) -> Option<FileId> {
  use AudioFileFormat::*;
  [OGG_VORBIS_320, OGG_VORBIS_160, OGG_VORBIS_96].iter().find_map(|format| files.get(format).copied())
}

fn ogg_file(item: &AudioItem) -> Option<FileId> {
  ogg(&item.files).filter(|_| item.availability.is_ok())
}

/// The track, or the first of its alternatives that is available, or an episode, as Ogg Vorbis.
pub async fn download(session: &Session, uri: &SpotifyUri) -> Res<Vec<u8>> {
  let mut item = AudioItem::get_file(session, uri.clone()).await?;
  if ogg_file(&item).is_none() {
    for alternative in item.alternatives.take().into_iter().flat_map(|tracks| tracks.0) {
      item = AudioItem::get_file(session, alternative).await?;
      if ogg_file(&item).is_some() {
        break;
      }
    }
  }
  let file = ogg_file(&item).ok_or(Unavailable::TRACK)?;
  let (id, is_episode) = match item.track_id {
    SpotifyUri::Track { id } => (id, false),
    SpotifyUri::Episode { id } => (id, true),
    _ => return Err("not a track or episode".into()),
  };

  // Spotify hands out a burst of ~25 keys, then one every ~30s. A refused request costs nothing: keep asking.
  let mut attempts = 0;
  let key = loop {
    match session.audio_key().request(id, file).await {
      Ok(key) => break key,
      Err(e) if session.is_invalid() => return Err(e.into()),
      Err(e) if attempts == 12 && is_episode => {
        return Err(format!("Spotify does not hand it out. It may take a subscription to this podcast ({e})").into());
      }
      Err(e) if attempts == 12 => return Err(e.into()),
      Err(_) => attempts += 1,
    }
    tokio::time::sleep(Duration::from_secs(10)).await;
  };
  let encrypted = AudioFile::open(session, file, 40 * 1024).await?;
  let mut ogg = Vec::new();
  tokio::task::block_in_place(|| AudioDecrypt::new(Some(key), encrypted).read_to_end(&mut ogg))?;
  // Spotify puts a header of its own before the Ogg stream
  if ogg.get(0xa7..0xab) != Some(b"OggS") {
    return Err("the download is not an Ogg file".into());
  }
  Ok(ogg.split_off(0xa7))
}
