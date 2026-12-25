//! The command line, which is also what the background job runs.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, IsTerminal, Write};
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

/// Says how much an artist is, and asks whether to go on if there is someone at the terminal, even when what this prints
/// goes to a file or another program.
async fn wants_artist(link: &Link, data: &Path) -> Res<bool> {
  log_in(data).await?;
  let (name, tracks) = sync::size(data, link).await?;
  let count = sync::count(link.kind, tracks);
  let mut about = format!("{name}: {count} on albums, singles and EPs, and new ones as they come out.\n");
  match sync::hours(tracks) {
    0 => (),
    1 => about += "Spotify allows about 120 an hour, so this can take an hour.\n",
    hours => about += &format!("Spotify allows about 120 an hour, so this can take {hours} hours.\n"),
  }
  if !std::io::stdin().is_terminal() {
    print!("{about}");
    return Ok(true);
  }
  match File::options().write(true).open("/dev/tty") {
    Ok(terminal) => confirm(&about, std::io::stdin().lock(), terminal),
    Err(_) => confirm(&about, std::io::stdin().lock(), std::io::stderr()),
  }
}

fn confirm(about: &str, mut answers: impl BufRead, mut terminal: impl Write) -> Res<bool> {
  write!(terminal, "{about}Add all of it? [y/N] ")?;
  terminal.flush()?;
  let mut answer = String::new();
  answers.read_line(&mut answer)?;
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

/// Each of them once, even if it is there as a link and as an address.
fn parse_links(links: &[&str]) -> Res<Vec<Link>> {
  let mut seen = HashSet::new();
  let links: Vec<Link> = links.iter().map(|link| Link::parse(link)).collect::<Res<_>>()?;
  Ok(links.into_iter().filter(|link| seen.insert(link.clone())).collect())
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

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn takes_each_link_once() {
    let [one, two] = ["37i9dQZF1DXcBWIGoYBM5M", "37i9dQZF1DXcBWIGoYBM5N"];
    let [link, address, other] = [
      format!("https://open.spotify.com/artist/{one}?si=1"),
      format!("spotify:artist:{one}"),
      format!("spotify:artist:{two}"),
    ];
    let links = parse_links(&[&link, &other, &address]).unwrap();
    assert_eq!(links.iter().map(Link::to_string).collect::<Vec<_>>(), [address, other]);
    assert!(parse_links(&[&link, "nonsense"]).is_err());
  }

  #[test]
  fn adds_an_artist_only_after_a_yes() {
    for (answer, wanted) in [("y\n", true), (" YES \n", true), ("n\n", false), ("\n", false), ("", false)] {
      let mut terminal = Vec::new();
      assert_eq!(confirm("Someone: 274 tracks\n", answer.as_bytes(), &mut terminal).unwrap(), wanted, "{answer:?}");
      assert_eq!(terminal, b"Someone: 274 tracks\nAdd all of it? [y/N] ");
    }
  }
}
