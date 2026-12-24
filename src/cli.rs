//! The command line, which is also what the background job runs.

use std::fs;
use std::io::IsTerminal;
use std::path::Path;

use librespot_core::SpotifyUri;

use crate::paths::Paths;
use crate::sync::Event;
use crate::{Res, job, playlists, spotify, sync};

const USAGE: &str = "Usage: itechno sync PLAYLIST_LINK...      sync these Spotify playlists to the Music library now
       itechno install PLAYLIST_LINK...   ... and every hour, in the background (replaces the previous list)
       itechno uninstall                  stop the background job";

pub async fn start() -> Res<()> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let args: Vec<&str> = args.iter().map(String::as_str).collect();
  let paths = Paths::new(Path::new(&std::env::var("HOME")?));
  fs::create_dir_all(&paths.data)?;
  match args.as_slice() {
    ["sync", links @ ..] if !links.is_empty() => {
      let playlists = parse_links(links)?;
      log_in(&paths.data).await?;
      sync::sync(&playlists, &paths.data, &print).await
    }
    ["install", links @ ..] if !links.is_empty() => {
      let playlists = parse_links(links)?;
      // the background job cannot ask for a login: have one that works before it first runs
      log_in(&paths.data).await?;
      spotify::connect(&paths.data).await?;
      job::install(&playlists, &paths)?;
      println!("Installed: syncing now and then every hour. Log: {}", paths.log.display());
      Ok(())
    }
    ["uninstall"] => job::uninstall(&paths),
    _ => Err(USAGE.into()),
  }
}

fn parse_links(links: &[&str]) -> Res<Vec<SpotifyUri>> {
  links.iter().map(|link| playlists::parse(link)).collect()
}

/// Without a saved login, and with someone at the terminal, asks for one.
async fn log_in(data: &Path) -> Res<()> {
  if spotify::has_login(data)? {
    return Ok(());
  }
  if !std::io::stderr().is_terminal() {
    return Err("Not logged in to Spotify: run itechno in a terminal once".into());
  }
  spotify::log_in(data, || {
    eprintln!("Open Spotify on this network and select \"iTechno\" in the devices menu to log in.");
  })
  .await
}

fn print(event: Event) {
  match event {
    Event::Playlist { name, tracks } => println!("{name}: {tracks} tracks"),
    Event::Track { artist, title } => println!("  {artist} - {title}"),
    Event::TrackFailed { uri, error } => eprintln!("  {uri}: {error}"),
    Event::PlaylistFailed { uri, error } => eprintln!("{uri}: {error}"),
  }
}
