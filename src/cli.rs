//! The command line, which is also what the background job runs.

use std::fs;
use std::io::IsTerminal;
use std::path::Path;

use librespot_core::SpotifyUri;

use crate::paths::Paths;
use crate::sync::Event;
use crate::{Res, job, playlists, spotify, sync};

const USAGE: &str = "Usage: itechno add PLAYLIST_LINK...      add Spotify playlists to the ones to sync
       itechno remove PLAYLIST_LINK...   stop syncing these; Music keeps what it has of them
       itechno list                      show the added playlists
       itechno sync                      sync all added playlists to the Music library now
       itechno sync PLAYLIST_LINK...     ... or only these, added or not
       itechno install                   sync all added playlists every hour, in the background
       itechno uninstall                 stop the hourly sync; the playlists stay added";
const NO_PLAYLISTS: &str = "No playlists yet. Add one with: itechno add PLAYLIST_LINK";

pub async fn start() -> Res<()> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let args: Vec<&str> = args.iter().map(String::as_str).collect();
  let paths = Paths::new(Path::new(&std::env::var("HOME")?));
  fs::create_dir_all(&paths.data)?;
  match args.as_slice() {
    ["add", links @ ..] if !links.is_empty() => add(&parse_links(links)?, &paths),
    ["remove", links @ ..] if !links.is_empty() => remove(&parse_links(links)?, &paths),
    ["list"] => {
      let list = playlists::load(&paths.data)?;
      list.iter().for_each(|playlist| println!("{playlist}"));
      if list.is_empty() {
        println!("{NO_PLAYLISTS}");
      }
      Ok(())
    }
    ["sync", links @ ..] => {
      let mut playlists = parse_links(links)?;
      if links.is_empty() {
        playlists.extend(playlists::load(&paths.data)?.into_iter().map(|playlist| playlist.uri));
      }
      if playlists.is_empty() {
        println!("{NO_PLAYLISTS}");
        return Ok(());
      }
      log_in(&paths.data).await?;
      sync::sync(&playlists, &paths.data, &print).await
    }
    ["install"] => {
      // the background job cannot ask for a login: have one that works before it first runs
      log_in(&paths.data).await?;
      spotify::connect(&paths.data).await?;
      job::install(&paths)?;
      println!("Installed: syncing now and then every hour. Log: {}", paths.log.display());
      Ok(())
    }
    ["uninstall"] => {
      job::uninstall(&paths)?;
      println!("Uninstalled. The playlists stay added, for: itechno sync");
      Ok(())
    }
    _ => Err(USAGE.into()),
  }
}

fn add(playlists: &[SpotifyUri], paths: &Paths) -> Res<()> {
  for uri in playlists {
    let new = playlists::add(&paths.data, uri)?;
    println!("{}: {uri}", if new { "Added" } else { "Already added" });
  }
  if job::installed(paths) {
    println!("The hourly sync covers this from its next run on. To sync now: itechno sync");
  } else {
    println!("To sync now: itechno sync. To sync every hour: itechno install");
  }
  Ok(())
}

fn remove(playlists: &[SpotifyUri], paths: &Paths) -> Res<()> {
  let mut unknown = Vec::new();
  for uri in playlists {
    if playlists::remove(&paths.data, uri)? {
      println!("Removed: {uri}. Music keeps what it has of it.");
    } else {
      unknown.push(uri.to_uri()?);
    }
  }
  if !unknown.is_empty() {
    return Err(format!("Not on the list: {}", unknown.join(", ")).into());
  }
  Ok(())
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
    return Err("Not logged in to Spotify: run itechno sync in a terminal once".into());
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
    Event::NoLyrics { uri, error } => eprintln!("  {uri}: no lyrics: {error}"),
    Event::TrackFailed { uri, error } => eprintln!("  {uri}: {error}"),
    Event::PlaylistFailed { uri, error } => eprintln!("{uri}: {error}"),
  }
}
