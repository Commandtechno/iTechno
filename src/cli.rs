//! The command line, which is also what the background job runs.

use std::io::{IsTerminal, Write};
use std::path::Path;

use crate::link::{Kind, Link};
use crate::paths::Paths;
use crate::sync::Event;
use crate::{Res, job, sources, spotify, sync};

const USAGE: &str = "Usage: itechno                  open the interface, in a terminal
       itechno add LINK...      add something to sync, by its link on Spotify
       itechno remove LINK...   stop syncing it; Music keeps what it has of it
       itechno list             show what was added
       itechno sync             sync all of that to the Music library now
       itechno sync LINK...     ... or only these, added or not
       itechno install          sync all of it every hour, in the background
       itechno uninstall        stop the hourly sync; what was added stays

Links can lead to playlists, albums, tracks, artists, podcasts, single episodes
and Liked Songs (https://open.spotify.com/collection/tracks).";
const NOTHING: &str = "Nothing to sync yet. Add something with: itechno add LINK";

pub async fn start(args: &[String], paths: &Paths) -> Res<()> {
  let args: Vec<&str> = args.iter().map(String::as_str).collect();
  match args.as_slice() {
    ["add", links @ ..] if !links.is_empty() => add(&parse_links(links)?, paths).await,
    ["remove", links @ ..] if !links.is_empty() => remove(&parse_links(links)?, paths),
    ["list"] => {
      let list = sources::load(&paths.data)?;
      list.iter().for_each(|source| println!("{source}"));
      if list.is_empty() {
        println!("{NOTHING}");
      }
      Ok(())
    }
    ["sync", links @ ..] => {
      let mut wanted = parse_links(links)?;
      if links.is_empty() {
        wanted.extend(sources::load(&paths.data)?.into_iter().map(|source| source.link));
      }
      if wanted.is_empty() {
        println!("{NOTHING}");
        return Ok(());
      }
      log_in(&paths.data).await?;
      sync::sync(&wanted, &paths.data, &print).await
    }
    ["install"] => {
      // the background job cannot ask for a login: have one that works before it first runs
      log_in(&paths.data).await?;
      spotify::connect(&paths.data).await?;
      job::install(paths)?;
      println!("Installed: syncing now and then every hour. Log: {}", paths.log.display());
      Ok(())
    }
    ["uninstall"] => {
      job::uninstall(paths)?;
      println!("Uninstalled. What was added stays, for: itechno sync");
      Ok(())
    }
    _ => Err(USAGE.into()),
  }
}

async fn add(links: &[Link], paths: &Paths) -> Res<()> {
  let list = sources::load(&paths.data)?;
  let mut dropped = 0;
  for link in links {
    let known = list.iter().any(|source| source.link == *link);
    if link.kind == Kind::Artist && !known && !wants_artist(link, &paths.data).await? {
      println!("Not added: {link}");
      dropped += 1;
      continue;
    }
    let new = sources::add(&paths.data, link)?;
    println!("{}: {link}", if new { "Added" } else { "Already added" });
  }
  if dropped == links.len() {
    return Ok(());
  }
  if job::installed(paths) {
    println!("The hourly sync covers this from its next run on. To sync now: itechno sync");
  } else {
    println!("To sync now: itechno sync. To sync every hour: itechno install");
  }
  Ok(())
}

/// Says how much an artist is, and asks whether to go on if there is someone at the terminal.
async fn wants_artist(link: &Link, data: &Path) -> Res<bool> {
  log_in(data).await?;
  let (name, tracks) = sync::size(data, link).await?;
  println!("{name}: {} on albums, singles and EPs, and new ones as they come out.", sync::count(link.kind, tracks));
  match sync::hours(tracks) {
    0 => (),
    1 => println!("Spotify allows about 120 an hour, so this can take an hour."),
    hours => println!("Spotify allows about 120 an hour, so this can take {hours} hours."),
  }
  if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
    return Ok(true);
  }
  print!("Add all of it? [y/N] ");
  std::io::stdout().flush()?;
  let mut answer = String::new();
  std::io::stdin().read_line(&mut answer)?;
  Ok(["y", "yes"].contains(&answer.trim().to_lowercase().as_str()))
}

fn remove(links: &[Link], paths: &Paths) -> Res<()> {
  let mut unknown = Vec::new();
  for link in links {
    if sources::remove(&paths.data, link)? {
      println!("Removed: {link}. Music keeps what it has of it.");
    } else {
      unknown.push(link.to_string());
    }
  }
  if !unknown.is_empty() {
    return Err(format!("Not on the list: {}", unknown.join(", ")).into());
  }
  Ok(())
}

fn parse_links(links: &[&str]) -> Res<Vec<Link>> {
  links.iter().map(|link| Link::parse(link)).collect()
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
    Event::Started { link, name, tracks, .. } => println!("{name}: {}", sync::count(link.kind, tracks)),
    Event::Track { artist, title } => println!("  {artist} - {title}"),
    Event::NoLyrics { uri, error } => eprintln!("  {uri}: no lyrics: {error}"),
    Event::TrackFailed { uri, error } => eprintln!("  {uri}: {error}"),
    Event::Failed { link, error } => eprintln!("{link}: {error}"),
    Event::Postponed { link } => println!("{link}: Spotify was asked too much, so this waits for the next sync"),
    Event::Synced { .. } | Event::Artwork { .. } => (),
  }
}
