use std::path::Path;

use futures_util::StreamExt;
use librespot_core::cache::Cache;
use librespot_core::error::ErrorKind;
use librespot_core::{Error, Session, SessionConfig};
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
  session.connect(credentials, true).await.map_err(|e| no_connection(&e, data))?;
  Ok(session)
}

/// Only a login that Spotify refuses is worth deleting, not one that it could not be asked about. librespot has the same
/// kind of error for a connection that macOS or a firewall blocks, and keeps the type for a refused login to itself.
fn no_connection(error: &Error, data: &Path) -> String {
  let blocked = error.error.is::<std::io::Error>();
  match error.kind {
    ErrorKind::PermissionDenied if !blocked => format!(
      "Spotify refuses the saved login: {error}. If this persists, delete {}/credentials.json and log in again",
      data.display()
    ),
    _ => format!("Cannot connect to Spotify: {error}"),
  }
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

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn keeps_the_login_when_offline() {
    let data = Path::new("/data");
    let blocked = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    for error in [Error::unavailable("no network"), blocked.into()] {
      let offline = no_connection(&error, data);
      assert!(offline.starts_with("Cannot connect to Spotify: ") && !offline.contains("delete"), "{offline}");
    }
    let refused = no_connection(&Error::permission_denied("bad credentials"), data);
    assert!(refused.contains("delete /data/credentials.json"), "{refused}");
  }
}
