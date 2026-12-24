mod spotify;

use std::collections::HashMap;
use std::error::Error;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;

use librespot_core::{Session, SpotifyUri};
use librespot_metadata::{Metadata, Playlist, Track};

pub type Res<T> = Result<T, Box<dyn Error>>;

const USAGE: &str = "Usage: itechno sync PLAYLIST_LINK...      sync these Spotify playlists to the Music library now
       itechno install PLAYLIST_LINK...   ... and every hour, in the background (replaces the previous list)
       itechno uninstall                  stop the background job";
const JOB: &str = "com.commandtechno.itechno";

#[tokio::main]
async fn main() {
  if let Err(e) = start().await {
    eprintln!("{e}");
    std::process::exit(1);
  }
}

async fn start() -> Res<()> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let args: Vec<&str> = args.iter().map(String::as_str).collect();
  let home = PathBuf::from(std::env::var("HOME")?);
  let data = home.join("Library/Application Support/iTechno");
  fs::create_dir_all(&data)?;
  match args.as_slice() {
    ["sync", links @ ..] if !links.is_empty() => sync(&parse_links(links)?, &data).await,
    ["install", links @ ..] if !links.is_empty() => {
      let playlists = parse_links(links)?;
      // the background job cannot ask for a login: have one saved before it first runs
      spotify::connect(&data).await?;
      install(&playlists, &home)
    }
    ["uninstall"] => uninstall(&home),
    _ => Err(USAGE.into()),
  }
}

/// Accepts https://open.spotify.com/playlist/ID?si=... and spotify:playlist:ID.
fn parse_links(links: &[&str]) -> Res<Vec<SpotifyUri>> {
  let parse = |link: &&str| {
    let (_, rest) = link.split_once("playlist/").or_else(|| link.split_once("playlist:"))?;
    let id = rest.split(|c: char| !c.is_ascii_alphanumeric()).next()?;
    SpotifyUri::from_uri(&format!("spotify:playlist:{id}")).ok()
  };
  links.iter().map(|link| parse(link).ok_or_else(|| format!("Not a playlist link: {link}").into())).collect()
}

async fn sync(playlists: &[SpotifyUri], data: &Path) -> Res<()> {
  let lock = File::create(data.join("lock"))?;
  lock.try_lock().map_err(|e| format!("Another sync is running ({e})"))?;

  let session = spotify::connect(data).await?;
  // started hidden, or the script would bring its window up every hour
  run(Command::new("open").args(["-gja", "Music"]))?;
  let listing = music(&["library"])?;
  let lines: Vec<&str> = listing.lines().collect();
  let (ids, uris) = lines.split_at(lines.len() / 2);
  let mut library: HashMap<String, String> =
    uris.iter().map(|uri| uri.to_string()).zip(ids.iter().map(|id| id.to_string())).collect();

  let mut failures = 0;
  for uri in playlists {
    if let Err(e) = sync_playlist(&session, uri, &mut library, data, &mut failures).await {
      eprintln!("{uri}: {e}");
      failures += 1;
    }
  }
  if failures > 0 {
    return Err(format!("{failures} failed, the next sync tries again").into());
  }
  Ok(())
}

/// `library` maps the Spotify URI of each synced track to its persistent ID in Music.
async fn sync_playlist(
  session: &Session,
  uri: &SpotifyUri,
  library: &mut HashMap<String, String>,
  data: &Path,
  failures: &mut usize,
) -> Res<()> {
  let playlist = Playlist::get(session, uri).await?;
  let tracks: Vec<&SpotifyUri> =
    playlist.tracks().filter(|track| matches!(track, SpotifyUri::Track { .. })).collect();
  println!("{}: {} tracks", playlist.name(), tracks.len());
  let mut wanted = Vec::new();
  for track in tracks {
    let track_uri = track.to_uri()?;
    if !library.contains_key(&track_uri) && !session.is_invalid() {
      match add_track(session, track, data).await {
        Ok(id) => {
          library.insert(track_uri.clone(), id);
        }
        Err(e) => {
          eprintln!("  {track_uri}: {e}");
          *failures += 1;
        }
      }
    }
    wanted.extend(library.get(&track_uri).cloned());
  }
  let playlist_uri = uri.to_uri()?;
  let mut args = vec!["mirror", &playlist_uri, playlist.name()];
  args.extend(wanted.iter().map(String::as_str));
  music(&args)?;
  if session.is_invalid() {
    return Err("lost the connection to Spotify".into());
  }
  Ok(())
}

/// Downloads a track into the Music library, returning its persistent ID there.
async fn add_track(session: &Session, uri: &SpotifyUri, data: &Path) -> Res<String> {
  let track = Track::get(session, uri).await?;
  let names = |artists: &[librespot_metadata::Artist]| {
    artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(", ")
  };
  let artist = names(&track.artists);
  println!("  {} - {}", artist, track.name);

  let base = data.join(uri.to_id()?);
  let [ogg, m4a, jpg] = ["ogg", "m4a", "jpg"].map(|extension| base.with_extension(extension));
  let cover = track.album.covers.iter().max_by_key(|image| image.width).ok_or("no cover")?;
  fs::write(&jpg, session.spclient().get_image(&cover.id).await?)?;
  fs::write(&ogg, spotify::download(session, uri).await?)?;
  // Music does not read Ogg
  run(Command::new("afconvert").args(["-f", "m4af", "-d", "aac", "-b", "256000", "-q", "127"]).arg(&ogg).arg(&m4a))?;

  let path = |path: &Path| path.to_str().map(str::to_owned).ok_or("path is not UTF-8");
  let added = music(&[
    "add",
    &uri.to_uri()?,
    &path(&m4a)?,
    &path(&jpg)?,
    &track.name,
    &artist,
    &track.album.name,
    &names(&track.album.artists),
    &track.album.date.as_utc().year().to_string(),
    &track.number.to_string(),
    &track.disc_number.to_string(),
  ])?;
  let (id, location) = added.split_once('\n').ok_or("unexpected reply from Music")?;
  fs::remove_file(&ogg)?;
  fs::remove_file(&jpg)?;
  // Music copies files into its own folder, unless its settings say to use them where they are
  if Path::new(location) != m4a {
    fs::remove_file(&m4a)?;
  }
  Ok(id.to_owned())
}

fn music(args: &[&str]) -> Res<String> {
  run(Command::new("osascript").args(["-e", include_str!("music.applescript")]).args(args))
}

fn run(command: &mut Command) -> Res<String> {
  let output = command.output()?;
  if !output.status.success() {
    let program = command.get_program().to_string_lossy();
    return Err(format!("{program}: {}", String::from_utf8_lossy(&output.stderr).trim()).into());
  }
  Ok(String::from_utf8(output.stdout)?.trim_end_matches('\n').to_owned())
}

fn job_file(home: &Path) -> PathBuf {
  home.join(format!("Library/LaunchAgents/{JOB}.plist"))
}

fn launchd_domain() -> Res<String> {
  Ok(format!("gui/{}", run(Command::new("id").arg("-u"))?))
}

fn install(playlists: &[SpotifyUri], home: &Path) -> Res<()> {
  let exe = std::env::current_exe()?;
  let log = home.join("Library/Logs/iTechno.log");
  let escape = |text: String| text.replace('&', "&amp;").replace('<', "&lt;");
  let mut arguments = vec![exe.display().to_string(), "sync".into()];
  for playlist in playlists {
    arguments.push(playlist.to_uri()?);
  }
  let arguments: String =
    arguments.into_iter().map(|argument| format!("<string>{}</string>", escape(argument))).collect();
  let log = escape(log.display().to_string());
  let plist = format!(
    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{JOB}</string>
  <key>ProgramArguments</key><array>{arguments}</array>
  <key>RunAtLoad</key><true/>
  <key>StartInterval</key><integer>3600</integer>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict></plist>
"#
  );
  let file = job_file(home);
  if file.exists() {
    uninstall(home)?;
  }
  fs::create_dir_all(file.parent().ok_or("no parent folder")?)?;
  fs::write(&file, plist)?;
  run(Command::new("launchctl").arg("bootstrap").arg(launchd_domain()?).arg(&file))?;
  println!("Installed: syncing now and then every hour. Log: {log}");
  Ok(())
}

fn uninstall(home: &Path) -> Res<()> {
  // fails when the job is not loaded, which is just as well
  let _ = run(Command::new("launchctl").arg("bootout").arg(format!("{}/{JOB}", launchd_domain()?)));
  Ok(fs::remove_file(job_file(home))?)
}

#[cfg(test)]
mod tests {
  use super::parse_links;

  #[test]
  fn links() {
    let uri = "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M";
    let url = "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=0123abcd";
    for playlist in parse_links(&[uri, url]).unwrap() {
      assert_eq!(playlist.to_uri().unwrap(), uri);
    }
    assert!(parse_links(&["https://open.spotify.com/album/37i9dQZF1DXcBWIGoYBM5M"]).is_err());
    assert!(parse_links(&["spotify:playlist:"]).is_err());
  }
}
