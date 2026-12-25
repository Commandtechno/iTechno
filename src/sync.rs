//! The sync itself: finds out what is missing, fetches it, hands it to Music and matches the playlists there.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::Duration;

use librespot_core::{Session, SpotifyUri};
use tokio::task::JoinSet;

use crate::link::{Kind, Link};
use crate::sources::Source;
use crate::{Res, audio, music, sources, spotify};

/// What a sync tells its caller along the way.
pub enum Event {
  /// Starting on it. `missing` of its tracks are not in Music yet.
  Started { link: Link, name: String, tracks: usize, missing: usize },
  /// Downloading it now.
  Track { artist: String, title: String },
  /// The cover of that track, as a JPEG, or nothing if it has none.
  Artwork { jpeg: Option<Vec<u8>> },
  /// Its lyrics could not be looked up, so it goes without.
  NoLyrics { uri: String, error: String },
  TrackFailed { uri: String, error: String },
  /// Music has all of its tracks now, except for those that failed.
  Synced { link: Link },
  Failed { link: Link, error: String },
  /// Spotify refuses to answer for now, because it was asked too much. The next sync does the rest.
  Postponed { link: Link },
}

/// Holds off every other sync, in this program or another, for as long as it is kept.
fn lock(data: &Path) -> Res<File> {
  let lock = File::create(data.join("lock"))?;
  match lock.try_lock() {
    Err(TryLockError::WouldBlock) => Err("Another sync is running, try again when it is done".into()),
    locked => locked.map(|()| lock).map_err(Into::into),
  }
}

/// Whether the name or the cover of something on the list is still to be looked up.
pub fn is_new(data: &Path, source: &Source) -> bool {
  source.name.is_none() || sources::cover(data, &source.link).is_none()
}

/// Looks up the names and covers of what is new on the list, which also shows whether Spotify has them. Fails if it does
/// not have one of those that were just `added`.
pub async fn look_up(data: &Path, added: &[Link]) -> Res<()> {
  // a running sync looks up what it syncs, and the next one does the rest
  let Ok(_lock) = lock(data) else { return Ok(()) };
  let session = spotify::connect(data).await?;
  let ask = |link: Link| {
    let session = session.clone();
    async move { spotify::contents(&session, &link).await }
  };
  let fetch = |link: &Link, cover| {
    tokio::spawn(update_cover(session.clone(), link.clone(), cover, data.to_owned()));
  };
  look_up_each(data, added, ask, fetch).await
}

async fn look_up_each<F: Future<Output = Res<spotify::Contents>>>(
  data: &Path,
  added: &[Link],
  ask: impl Fn(Link) -> F,
  update_cover: impl Fn(&Link, spotify::Cover),
) -> Res<()> {
  // a lookup that was interrupted may have found the name of one, but not said that it cannot be synced
  let is_wanted = |source: &Source| is_new(data, source) || added.contains(&source.link);
  let mut result = Ok(());
  for Source { link, .. } in sources::load(data)?.iter().filter(|source| is_wanted(source)) {
    let contents = ask(link.clone()).await;
    if let Some((name, cover)) = about(&contents) {
      sources::set_name(data, link, name)?;
      update_cover(link, cover.clone());
    }
    match contents {
      Err(e) if added.contains(link) => result = Err(e),
      // what was on the list before fails every time, which says nothing about the others
      _ => (),
    }
  }
  result
}

/// The name and the cover of what a link leads to. Spotify also has them for some of what cannot be synced.
fn about(contents: &Res<spotify::Contents>) -> Option<(&str, &spotify::Cover)> {
  match contents {
    Ok(contents) => Some((&contents.name, &contents.cover)),
    Err(e) => e.downcast_ref::<spotify::Unavailable>()?.about.as_ref().map(|(name, cover)| (name.as_str(), cover)),
  }
}

/// The name of something, and how many tracks it has. This works during a sync too.
pub async fn size(data: &Path, link: &Link) -> Res<(String, usize)> {
  let session = spotify::connect(data).await?;
  let size = async {
    let contents = spotify::contents(&session, link).await?;
    let tracks = spotify::recordings(&session, &contents).await?.len();
    Res::Ok((contents.name, tracks))
  };
  match size.await {
    Err(e) if spotify::is_refusal(&*e) => Err("it was asked too much. Try again in a minute".into()),
    size => size,
  }
}

/// "1 track", or "2 tracks", or "3 episodes" of a podcast.
pub fn count(kind: Kind, tracks: usize) -> String {
  let what = if matches!(kind, Kind::Show | Kind::Episode) { "episode" } else { "track" };
  format!("{tracks} {what}{}", if tracks == 1 { "" } else { "s" })
}

/// How many hours Spotify takes to hand out this many tracks: about 25 at once, and then 120 an hour.
pub fn hours(tracks: usize) -> usize {
  tracks.saturating_sub(25).div_ceil(120)
}

/// Fetches the cover of something if it is on the list and has a new one. That is only for show, so nothing fails
/// without it.
async fn update_cover(session: Session, link: Link, cover: spotify::Cover, data: PathBuf) -> Res<()> {
  let file = sources::cover_file(&data, &link, &cover)?;
  if !file.exists() && sources::load(&data)?.iter().any(|source| source.link == link) {
    sources::set_cover(&data, &link, &file, &spotify::cover(&session, &cover).await?)?;
  }
  Ok(())
}

/// Waits until the covers are there, as the program can end right after a sync. What takes longer is left for the next.
async fn finish(mut covers: JoinSet<Res<()>>, limit: Duration) {
  let all = async { while covers.join_next().await.is_some() {} };
  let _ = tokio::time::timeout(limit, all).await;
}

pub async fn sync(links: &[Link], data: &Path, report: &(impl Fn(Event) + Sync)) -> Res<()> {
  let _lock = lock(data)?;
  let session = spotify::connect(data).await?;
  music::open()?;
  let mut library = music::library()?;

  let mut failures = 0;
  let mut covers = JoinSet::new();
  for link in links {
    match sync_one(&session, link, &mut library, data, &mut failures, &mut covers, report).await {
      Ok(()) => report(Event::Synced { link: link.clone() }),
      // Waiting is all it takes. The others still get their turn: that is one more request each if it goes on, and one
      // that is refused every time would otherwise keep those after it from ever being synced.
      Err(e) if spotify::is_refusal(&*e) => report(Event::Postponed { link: link.clone() }),
      // nothing went wrong, and the next sync cannot do better
      Err(e) if e.is::<spotify::Unavailable>() => {
        report(Event::Failed { link: link.clone(), error: e.to_string() });
      }
      Err(e) => {
        report(Event::Failed { link: link.clone(), error: e.to_string() });
        failures += 1;
      }
    }
  }
  finish(covers, Duration::from_secs(10)).await;
  if failures > 0 {
    return Err(format!("{failures} failed, the next sync tries again").into());
  }
  Ok(())
}

/// `library` maps the Spotify URI of each synced track to its persistent ID in Music.
async fn sync_one(
  session: &Session,
  link: &Link,
  library: &mut HashMap<String, String>,
  data: &Path,
  failures: &mut usize,
  covers: &mut JoinSet<Res<()>>,
  report: &(impl Fn(Event) + Sync),
) -> Res<()> {
  let contents = spotify::contents(session, link).await;
  if let Some((name, cover)) = about(&contents) {
    // only for show, so no reason to fail
    let _ = sources::set_name(data, link, name);
    covers.spawn(update_cover(session.clone(), link.clone(), cover.clone(), data.to_owned()));
  }
  let contents = contents?;
  let tracks = spotify::recordings(session, &contents).await?;
  let missing: HashSet<_> =
    tracks.iter().filter(|versions| synced(versions, library).is_none()).map(|versions| &versions[0]).collect();
  report(Event::Started {
    link: link.clone(),
    name: contents.name.clone(),
    tracks: tracks.len(),
    missing: missing.len(),
  });
  let add = |versions| add_first(session, versions, data, report);
  let (wanted, refusal) = add_missing(&tracks, library, failures, report, || session.is_invalid(), add).await?;
  if link.kind.is_list() {
    music::mirror(&link.to_string(), &contents.name, &wanted)?;
  }
  if session.is_invalid() {
    return Err("lost the connection to Spotify".into());
  }
  refusal
}

/// Adds what is not in Music yet, unless the connection is `lost` or Spotify refuses: then it refuses the rest too, and
/// asking on only makes that last longer. Returns the persistent IDs of all that Music has by then, and the refusal.
async fn add_missing<'a, F: Future<Output = Res<(String, String)>>>(
  tracks: &'a [Vec<SpotifyUri>],
  library: &mut HashMap<String, String>,
  failures: &mut usize,
  report: &impl Fn(Event),
  lost: impl Fn() -> bool,
  add: impl Fn(&'a [SpotifyUri]) -> F,
) -> Res<(Vec<String>, Res<()>)> {
  let mut has = Vec::new();
  let mut refusal = Ok(());
  for versions in tracks {
    if synced(versions, library).is_none() && refusal.is_ok() && !lost() {
      match add(versions).await {
        Ok((track, id)) => {
          library.insert(track, id);
        }
        Err(e) if spotify::is_refusal(&*e) => refusal = Err(e),
        Err(e) => {
          report(Event::TrackFailed { uri: versions[0].to_uri()?, error: e.to_string() });
          *failures += 1;
        }
      }
    }
    has.extend(synced(versions, library).cloned());
  }
  Ok((has, refusal))
}

/// The persistent ID of a track in Music, if any of its versions is there. That one stays, even when a better one comes
/// out later.
fn synced<'a>(versions: &[SpotifyUri], library: &'a HashMap<String, String>) -> Option<&'a String> {
  versions.iter().find_map(|track| library.get(&track.to_uri().ok()?))
}

/// Adds the best version of a track that Spotify has: albums can be announced before they are out, and a single from
/// one already be. Returns which one it was, with its persistent ID.
async fn add_first(
  session: &Session,
  versions: &[SpotifyUri],
  data: &Path,
  report: &(impl Fn(Event) + Sync),
) -> Res<(String, String)> {
  for track in versions {
    match add_track(session, track, data, report).await {
      Err(e) if e.is::<spotify::Unavailable>() => (),
      added => return Ok((track.to_uri()?, added?)),
    }
  }
  Err(spotify::Unavailable::TRACK.into())
}

/// Downloads a track into the Music library, returning its persistent ID there.
async fn add_track(session: &Session, uri: &SpotifyUri, data: &Path, report: &(impl Fn(Event) + Sync)) -> Res<String> {
  let track = spotify::track(session, uri).await?;
  report(Event::Track { artist: track.artist.clone(), title: track.title.clone() });
  let (m4a, jpg) = download(session, uri, &track, data, report).await?;
  let (id, location) = music::add(&track, &m4a, jpg.as_deref())?;
  jpg.map_or(Ok(()), fs::remove_file)?;
  // Music copies files into its own folder, unless its settings say to use them where they are
  if Path::new(&location) != m4a {
    fs::remove_file(&m4a)?;
  }
  Ok(id)
}

/// Downloads a track into `folder` as an AAC file that has its lyrics or its date in it, and its cover if there is one.
async fn download(
  session: &Session,
  uri: &SpotifyUri,
  track: &spotify::Track,
  folder: &Path,
  report: &(impl Fn(Event) + Sync),
) -> Res<(PathBuf, Option<PathBuf>)> {
  let base = folder.join(uri.to_id()?);
  let [ogg, m4a, jpg] = ["ogg", "m4a", "jpg"].map(|extension| base.with_extension(extension));
  let cover = spotify::artwork(session, track).await?;
  let jpg = cover.as_ref().map(|cover| fs::write(&jpg, cover).map(|()| jpg)).transpose()?;
  report(Event::Artwork { jpeg: cover });
  fs::write(&ogg, spotify::download(session, uri).await?)?;
  let lyrics = spotify::lyrics(session, uri).await.unwrap_or_else(|e| {
    report(Event::NoLyrics { uri: track.uri.clone(), error: e.to_string() });
    None
  });
  // Spotify has episodes with 96k at most, so more would only take up space
  audio::convert(&ogg, &m4a, if track.released.is_some() { 128_000 } else { 256_000 })?;
  if let Some(date) = &track.released {
    audio::add_date(&m4a, date)?;
  }
  if let Some(lyrics) = lyrics {
    audio::add_lyrics(&m4a, lyrics)?;
  }
  fs::remove_file(&ogg)?;
  Ok((m4a, jpg))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::paths::Paths;
  use crate::test_folder;

  #[test]
  fn any_version_in_music_will_do() {
    let [album, single, other] =
      ["M", "N", "P"].map(|end| SpotifyUri::from_uri(&format!("spotify:track:37i9dQZF1DXcBWIGoYBM5{end}")).unwrap());
    let mut library = HashMap::from([(single.to_uri().unwrap(), "from the single".to_owned())]);
    let versions = [album.clone(), single.clone()];
    // synced from the single before the album came out
    assert_eq!(synced(&versions, &library).unwrap(), "from the single");
    // the album itself, when it was added too, is complete
    assert_eq!(synced(std::slice::from_ref(&album), &library), None);
    assert_eq!(synced(&[other], &library), None);
    library.insert(album.to_uri().unwrap(), "from the album".into());
    assert_eq!(synced(&versions, &library).unwrap(), "from the album");
  }

  #[tokio::test]
  async fn a_refusal_ends_an_item_early() {
    let refused = || librespot_core::Error::resource_exhausted("429");
    let ids = ["M", "N", "P", "Q", "R"].map(|end| format!("spotify:track:37i9dQZF1DXcBWIGoYBM5{end}"));
    let tracks: Vec<_> = ids.iter().map(|id| vec![SpotifyUri::from_uri(id).unwrap()]).collect();
    let asked = std::cell::RefCell::new(Vec::new());
    let failed = std::cell::RefCell::new(Vec::new());
    let add = |versions: &[SpotifyUri]| {
      let uri = versions[0].to_uri().unwrap();
      asked.borrow_mut().push(uri.clone());
      let added = match ids.iter().position(|id| *id == uri).unwrap() {
        0 => Err("broken".into()),
        1 => Ok((uri, "new".to_owned())),
        _ => Err(refused().into()),
      };
      async { added }
    };
    let report = |event| {
      if let Event::TrackFailed { uri, .. } = event {
        failed.borrow_mut().push(uri);
      }
    };
    let mut library = HashMap::from([(ids[4].clone(), "old".to_owned())]);
    let mut failures = 0;
    let (has, refusal) = add_missing(&tracks, &mut library, &mut failures, &report, || false, add).await.unwrap();
    // what was there before stays on the playlist, although it comes after the refusal
    assert_eq!(has, ["new", "old"]);
    assert!(spotify::is_refusal(&*refusal.unwrap_err()));
    assert_eq!(asked.borrow()[..], ids[..3]);
    assert_eq!((failures, &failed.borrow()[..]), (1, &ids[..1]));
    // without a connection, nothing is asked at all
    let (has, refusal) = add_missing(&tracks, &mut library, &mut failures, &report, || true, add).await.unwrap();
    assert!(refusal.is_ok());
    assert_eq!((has.len(), asked.borrow().len(), failures), (2, 3, 1));
  }

  #[tokio::test]
  async fn a_lookup_fails_only_for_what_was_added() {
    let data = test_folder("a_lookup_fails_only_for_what_was_added");
    let [gone, good] = ["M", "N"].map(|end| Link::parse(&format!("spotify:album:37i9dQZF1DXcBWIGoYBM5{end}")).unwrap());
    let ask = |link: Link| {
      let cover = spotify::Cover::Tracks(vec![]);
      let good = spotify::Contents { name: "Good".into(), tracks: vec![], cover, releases: vec![] };
      let found = if link == gone { Err("gone".into()) } else { Ok(good) };
      async { found }
    };
    let look_up = |added: &[Link]| {
      let added = added.to_vec();
      let data = &data;
      async move { look_up_each(data, &added, ask, |_, _| ()).await.map_err(|e| e.to_string()) }
    };
    sources::add(&data, &gone).unwrap();
    assert_eq!(look_up(std::slice::from_ref(&gone)).await, Err("gone".into()));
    sources::add(&data, &good).unwrap();
    assert_eq!(look_up(std::slice::from_ref(&good)).await, Ok(()));
    // both at once, where the one that works comes last
    assert_eq!(look_up(&[gone.clone(), good.clone()]).await, Err("gone".into()));
    assert_eq!(look_up(&[]).await, Ok(()));
    let names: Vec<_> = sources::load(&data).unwrap().into_iter().map(|source| source.name).collect();
    assert_eq!(names, [None, Some("Good".into())]);
  }

  #[tokio::test]
  async fn what_cannot_be_synced_is_looked_up_once() {
    let data = test_folder("what_cannot_be_synced_is_looked_up_once");
    let show = Link::parse("spotify:show:37i9dQZF1DXcBWIGoYBM5M").unwrap();
    let asked = std::cell::Cell::new(0);
    let look_up = |added: &[Link]| {
      let (added, asked, data) = (added.to_vec(), &asked, &data);
      let ask = move |_| {
        asked.set(asked.get() + 1);
        let about = Some(("Tide Tables".into(), spotify::Cover::Tracks(vec![])));
        async { Err(spotify::Unavailable { why: "hosted elsewhere", about }.into()) }
      };
      let save = |link: &Link, cover| {
        sources::set_cover(data, link, &sources::cover_file(data, link, &cover).unwrap(), b"cover").unwrap();
      };
      async move { look_up_each(data, &added, ask, save).await.map_err(|e| e.to_string()) }
    };
    sources::add(&data, &show).unwrap();
    assert_eq!(look_up(std::slice::from_ref(&show)).await, Err("hosted elsewhere".into()));
    let listed = sources::load(&data).unwrap();
    assert_eq!(listed[0].name.as_deref(), Some("Tide Tables"));
    assert!(!is_new(&data, &listed[0]));
    assert_eq!((look_up(&[]).await, asked.get()), (Ok(()), 1));
    // a lookup that starts over still says what is wrong with it
    assert_eq!(look_up(&[show]).await, Err("hosted elsewhere".into()));
  }

  #[tokio::test]
  async fn a_sync_waits_for_its_covers() {
    let there = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut covers = JoinSet::new();
    let cover = |name: &'static str, wait| {
      let there = there.clone();
      async move {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        there.lock().unwrap().push(name);
        Ok(())
      }
    };
    covers.spawn(async { Err("no cover".into()) });
    covers.spawn(cover("slow", 60));
    covers.spawn(cover("fast", 10));
    finish(covers, Duration::from_secs(30)).await;
    assert_eq!(*there.lock().unwrap(), ["fast", "slow"]);
    // but not for long
    let mut covers = JoinSet::new();
    covers.spawn(std::future::pending());
    finish(covers, Duration::from_millis(20)).await;
  }

  /// Goes as far as Music would take over: ITECHNO_TRACK=spotify:track:ID cargo test --locked -- --ignored --nocapture
  #[tokio::test(flavor = "multi_thread")]
  #[ignore = "downloads the track in ITECHNO_TRACK with the saved Spotify login"]
  async fn downloads_a_track_with_lyrics() {
    let paths = Paths::new(Path::new(&std::env::var("HOME").unwrap()));
    let folder = test_folder("downloads_a_track_with_lyrics");
    // connecting writes the login back, so this only lets it have a copy
    let login = folder.join("credentials.json");
    fs::copy(paths.data.join("credentials.json"), &login).unwrap();
    let session = spotify::connect(&folder).await;
    fs::remove_file(&login).unwrap();
    let session = session.unwrap();
    let uri = SpotifyUri::from_uri(&std::env::var("ITECHNO_TRACK").unwrap()).unwrap();
    let track = spotify::track(&session, &uri).await.unwrap();
    let report = |event| {
      if let Event::NoLyrics { error, .. } = event {
        panic!("{error}");
      }
    };
    let (m4a, _) = download(&session, &uri, &track, &folder, &report).await.unwrap();
    let tag = mp4ameta::Tag::read_from_path(&m4a).unwrap();
    println!("{} - {}: {}", track.artist, track.title, m4a.display());
    assert!(tag.lyrics().is_some_and(|lyrics| lyrics.lines().count() > 1));
  }
}
