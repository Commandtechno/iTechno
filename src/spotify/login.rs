use std::path::Path;

use futures_util::StreamExt;
use librespot_core::cache::Cache;
use librespot_core::{Session, SessionConfig};
use librespot_discovery::{DeviceType, Discovery};

use crate::Res;

fn config() -> SessionConfig {
  // Spotify expects a stable id of 40 hex digits: this is sha1("iTechno")
  SessionConfig { device_id: "834544aa75c7d32a17c2b6cd6b99a1a105015e48".into(), ..Default::default() }
}

fn cache(data: &Path) -> Res<Cache> {
  Ok(Cache::new(Some(data), None, None, None)?)
}

pub fn has_login(data: &Path) -> Res<bool> {
  Ok(cache(data)?.credentials().is_some())
}

/// Connects with the saved login.
pub async fn connect(data: &Path) -> Res<Session> {
  let cache = cache(data)?;
  let credentials = cache.credentials().ok_or("Not logged in to Spotify")?;
  let session = Session::new(config(), Some(cache));
  session.connect(credentials, true).await.map_err(|e| {
    format!("Cannot log in to Spotify: {e}. If this persists, delete {}/credentials.json", data.display())
  })?;
  Ok(session)
}

/// Shows up in the Spotify app's device picker, calls `waiting`, and saves the login of whoever selects it.
pub async fn log_in(data: &Path, waiting: impl FnOnce()) -> Res<()> {
  let config = config();
  let mut discovery = Discovery::builder(config.device_id.clone(), config.client_id.clone())
    .name("iTechno")
    .device_type(DeviceType::Computer)
    .launch()?;
  waiting();
  let credentials = discovery.next().await.ok_or("Spotify Connect discovery stopped")?;
  let session = Session::new(config, Some(cache(data)?));
  session.connect(credentials, true).await?;
  discovery.shutdown().await;
  Ok(())
}
