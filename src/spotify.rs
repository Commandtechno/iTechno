//! Login and downloads. Derived from oggify (https://github.com/pisto/oggify, see LICENSE).

use std::io::{IsTerminal, Read};
use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt;
use librespot_audio::{AudioDecrypt, AudioFile};
use librespot_core::cache::Cache;
use librespot_core::{FileId, Session, SessionConfig, SpotifyUri};
use librespot_discovery::{DeviceType, Discovery};
use librespot_metadata::audio::{AudioFileFormat, AudioItem};

use crate::Res;

/// Logs in with the saved credentials. Without any, and with someone at the terminal, shows up as a
/// device in the Spotify app's device picker to get them.
pub async fn connect(data: &Path) -> Res<Session> {
  // Spotify expects a stable id of 40 hex digits: this is sha1("iTechno")
  let config = SessionConfig { device_id: "834544aa75c7d32a17c2b6cd6b99a1a105015e48".into(), ..Default::default() };
  let cache = Cache::new(Some(data), None, None, None)?;
  if let Some(credentials) = cache.credentials() {
    let session = Session::new(config, Some(cache));
    session.connect(credentials, true).await.map_err(|e| {
      format!("Cannot log in to Spotify: {e}. If this persists, delete {}/credentials.json", data.display())
    })?;
    return Ok(session);
  }
  if !std::io::stderr().is_terminal() {
    return Err("Not logged in to Spotify: run itechno in a terminal once".into());
  }
  let mut discovery = Discovery::builder(config.device_id.clone(), config.client_id.clone())
    .name("iTechno")
    .device_type(DeviceType::Computer)
    .launch()?;
  eprintln!("Open Spotify on this network and select \"iTechno\" in the devices menu to log in.");
  let credentials = discovery.next().await.ok_or("Spotify Connect discovery stopped")?;
  let session = Session::new(config, Some(cache));
  session.connect(credentials, true).await?;
  discovery.shutdown().await;
  Ok(session)
}

fn ogg_file(item: &AudioItem) -> Option<FileId> {
  use AudioFileFormat::*;
  let formats = [OGG_VORBIS_320, OGG_VORBIS_160, OGG_VORBIS_96];
  formats.iter().find_map(|format| item.files.get(format).copied()).filter(|_| item.availability.is_ok())
}

/// The track, or the first of its alternatives that is available, as Ogg Vorbis.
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
  let file = ogg_file(&item).ok_or("not available on Spotify")?;
  let SpotifyUri::Track { id } = item.track_id else { return Err("not a track".into()) };

  // Spotify hands out a burst of ~25 keys, then one every ~30s. A refused request costs nothing: keep asking.
  let mut attempts = 0;
  let key = loop {
    match session.audio_key().request(id, file).await {
      Ok(key) => break key,
      Err(e) if attempts == 12 || session.is_invalid() => return Err(e.into()),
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
