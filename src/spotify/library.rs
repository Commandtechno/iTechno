//! The user's library, put together from the places where Spotify keeps its parts.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use futures_util::{StreamExt, TryStreamExt, stream};
use http::Method;
use librespot_core::{Session, SpotifyUri};
use librespot_metadata::{Album, Artist, Metadata};
use librespot_protocol::extended_metadata::{
  BatchedEntityRequest, BatchedExtensionResponse, EntityRequest, ExtensionQuery,
};
use librespot_protocol::extension_kind::ExtensionKind;
use librespot_protocol::playlist4_external::SelectedListContent;
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use protobuf::Message;
use serde_json::Value;

use super::collection::{self, Saved};
use super::metadata::{self, Cover};
use crate::Res;
use crate::library::{Entry, Library};
use crate::link::{Kind, Link};

/// Playlists, Liked Songs, albums and artists, in no particular order.
pub async fn library(session: &Session) -> Res<Library> {
  let (playlists, saved, artists, pins, played) = tokio::join!(
    playlists(session),
    collection::saved(session, "collection"),
    collection::saved(session, "artist"),
    in_time(collection::saved(session, "ylpin")),
    in_time(last_played(session)),
  );
  let mut lost = Lost::default();
  let (mut entries, named) = lost.keep("playlists", playlists).unwrap_or_default();
  let saved = lost.keep("Liked Songs and albums", saved).unwrap_or_default();
  let artists = lost.keep("artists", artists).unwrap_or_default();
  let (tracks, albums): (Vec<_>, Vec<_>) =
    saved.into_iter().partition(|saved| !saved.uri.starts_with("spotify:album:"));
  let (albums, artists) = tokio::join!(
    metadata(session, ExtensionKind::ALBUM_V4, &albums),
    metadata(session, ExtensionKind::ARTIST_V4, &artists),
  );
  entries.extend(liked_songs(&tracks));
  entries.extend(lost.keep("albums", albums).unwrap_or_default().into_iter().map(from_album));
  entries.extend(lost.keep("artists", artists).unwrap_or_default().into_iter().map(from_artist));
  if let (true, Some(error)) = (entries.is_empty(), lost.error) {
    return Err(error);
  }

  let mut missing = lost.parts;
  missing.extend((!named).then_some("the names of who made the playlists"));
  missing.extend(pins.is_none().then_some("what is pinned"));
  let mut library = Library { entries, has_recents: played.is_some(), missing };
  let link = |saved: Saved| Some((Link::parse(&saved.uri).ok()?, saved.at));
  let pins: HashMap<Link, i64> = pins.into_iter().flatten().filter_map(link).collect();
  let played = played.unwrap_or_default();
  for entry in &mut library.entries {
    entry.pinned = pins.get(&entry.link).copied();
    entry.played = played.get(&entry.link).copied();
  }
  Ok(library)
}

/// The parts of the library that could not be read, which does not keep the others from showing.
#[derive(Default)]
struct Lost {
  parts: Vec<&'static str>,
  /// What went wrong first.
  error: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl Lost {
  fn keep<T>(&mut self, part: &'static str, result: Res<T>) -> Option<T> {
    result
      .map_err(|e| {
        self.parts.push(part);
        self.error.get_or_insert_with(|| format!("{part}: {e}").into());
      })
      .ok()
  }
}

/// The cover of something in the library, as a JPEG.
pub async fn entry_cover(session: &Session, link: &Link, known: Option<Cover>) -> Res<Vec<u8>> {
  let cover = match known {
    Some(cover) => cover,
    None => metadata::contents(session, link).await?.cover,
  };
  metadata::cover(session, &cover).await
}

/// What the library can do without: nothing if it fails, or takes so long that it would hold up the rest.
async fn in_time<T>(work: impl Future<Output = Res<T>>) -> Option<T> {
  tokio::time::timeout(Duration::from_secs(8), work).await.ok()?.ok()
}

/// When each thing was last played, which Spotify's apps ask for in this way too. That Recents goes by this is a guess,
/// and so is the form of the reply: if it is another one, this fails, and there are no Recents.
async fn last_played(session: &Session) -> Res<HashMap<Link, i64>> {
  let user = utf8_percent_encode(&session.username(), NON_ALPHANUMERIC).to_string();
  let path = format!("/recently-played/v3/user/{user}/recently-played?format=json&offset=0&limit=500&filter=default");
  let reply = session.spclient().request_as_json(&Method::GET, &path, None, None).await?;
  read_played(&reply).ok_or_else(|| "not the expected form".into())
}

fn read_played(reply: &[u8]) -> Option<HashMap<Link, i64>> {
  let reply: Value = serde_json::from_slice(reply).ok()?;
  let mut all = HashMap::new();
  for played in reply["playContexts"].as_array()? {
    let at = &played["lastPlayedTime"];
    let at = at.as_i64().or_else(|| at.as_str()?.parse().ok())?;
    // in milliseconds, or this is something else
    if at < 1_000_000_000_000 {
      return None;
    }
    // podcasts are there too
    if let Ok(link) = Link::parse(played["uri"].as_str()?) {
      let last = all.entry(link).or_insert(0);
      *last = at.div_euclid(1000).max(*last);
    }
  }
  Some(all).filter(|all| !all.is_empty())
}

/// The playlists, and whether the names of those who made them could be looked up.
async fn playlists(session: &Session) -> Res<(Vec<Entry>, bool)> {
  let user = utf8_percent_encode(&session.username(), NON_ALPHANUMERIC).to_string();
  let (mut entries, mut folders, mut from) = (Vec::new(), Vec::new(), 0);
  loop {
    // librespot has this as well, but without the time that something was added
    let path = format!(
      "/playlist/v2/user/{user}/rootlist?decorate=revision,attributes,length,owner,capabilities,status_code,timestamp\
       &from={from}&length=500"
    );
    let reply = session.spclient().request(&Method::GET, &path, None, None).await?;
    let page = SelectedListContent::parse_from_bytes(&reply)?;
    read_playlists(&page, &mut folders, &mut entries);
    from += page.contents.items.len();
    if page.contents.items.is_empty() || from >= page.length().max(0) as usize {
      break;
    }
  }
  // so far, the creators are account names, which often are only numbers and letters
  let users: HashSet<String> = entries.iter().filter_map(|entry| entry.by.clone()).collect();
  let name = |user: String| async move {
    let name = in_time(user_name(session, &user)).await;
    (user, name)
  };
  let names: HashMap<String, Option<String>> = stream::iter(users).map(name).buffer_unordered(8).collect().await;
  for entry in &mut entries {
    entry.by = entry.by.take().map(|user| names.get(&user).cloned().flatten().unwrap_or(user));
  }
  let named = names.is_empty() || names.values().any(Option::is_some);
  Ok((entries, named))
}

/// Adds the playlists on a page to `entries`. Folders are marks before and after what is in them, so one can go on
/// on the next page: `folders` has the names of those that are open.
fn read_playlists(page: &SelectedListContent, folders: &mut Vec<String>, entries: &mut Vec<Entry>) {
  for (item, meta) in page.contents.items.iter().zip(&page.contents.meta_items) {
    if item.uri().starts_with("spotify:start-group:") {
      let name = item.uri().splitn(4, ':').nth(3).unwrap_or_default().replace('+', " ");
      folders.push(percent_decode_str(&name).decode_utf8_lossy().into_owned());
    } else if item.uri().starts_with("spotify:end-group:") {
      folders.pop();
    }
    let Ok(link) = Link::parse(item.uri()) else { continue };
    // those that are gone or private have no name
    if link.kind != Kind::Playlist || meta.attributes.name().is_empty() {
      continue;
    }
    let folder: Vec<&str> = folders.iter().map(String::as_str).filter(|name| !name.is_empty()).collect();
    let size = meta.attributes.picture_size.first().map(|size| size.url());
    entries.push(Entry {
      link,
      name: meta.attributes.name().into(),
      by: Some(meta.owner_username().to_owned()).filter(|user| !user.is_empty()),
      folder: Some(folder.join(" / ")).filter(|folder| !folder.is_empty()),
      tracks: meta.length.map(|tracks| tracks.max(0) as usize),
      added: item.attributes.timestamp() / 1000,
      played: None,
      pinned: None,
      cover: metadata::playlist_picture(size, meta.attributes.picture()),
    });
  }
}

/// What someone calls themselves.
async fn user_name(session: &Session, user: &str) -> Res<String> {
  let user = utf8_percent_encode(user, NON_ALPHANUMERIC).to_string();
  let profile: Value = serde_json::from_slice(&session.spclient().get_user_profile(&user, None, None).await?)?;
  let name = profile["name"].as_str().map(str::trim).filter(|name| !name.is_empty());
  Ok(name.ok_or("no name")?.to_owned())
}

/// Spotify has no time for Liked Songs as a whole, so this takes that of the last one liked.
fn liked_songs(saved: &[Saved]) -> Option<Entry> {
  let songs: Vec<_> = saved.iter().filter(|saved| saved.uri.starts_with("spotify:track:")).collect();
  Some(Entry {
    link: Link::liked_songs(),
    name: metadata::LIKED_SONGS.into(),
    by: None,
    folder: None,
    tracks: Some(songs.len()),
    added: songs.iter().map(|saved| saved.at).max()?,
    played: None,
    pinned: None,
    cover: Some(metadata::liked_songs_cover()),
  })
}

fn from_album((link, added, album): (Link, i64, Album)) -> Entry {
  Entry {
    link,
    tracks: Some(album.tracks().count()),
    cover: metadata::picture(&album.covers),
    by: album.artists.first().map(|artist| artist.name.clone()),
    name: album.name,
    folder: None,
    added,
    played: None,
    pinned: None,
  }
}

fn from_artist((link, added, artist): (Link, i64, Artist)) -> Entry {
  Entry {
    link,
    cover: metadata::portrait(&artist),
    name: artist.name,
    by: None,
    folder: None,
    tracks: None,
    added,
    played: None,
    pinned: None,
  }
}

/// Looks up what was saved, many at a time: one by one, a large library would run into Spotify's limits.
async fn metadata<M: Metadata>(session: &Session, kind: ExtensionKind, saved: &[Saved]) -> Res<Vec<(Link, i64, M)>> {
  let ask = |saved: &[Saved]| {
    let request = BatchedEntityRequest { entity_request: requests(kind, saved), ..Default::default() };
    async move { session.spclient().get_extended_metadata(request).await }
  };
  let asking: Vec<_> = saved.chunks(50).map(ask).collect();
  let replies: Vec<BatchedExtensionResponse> = stream::iter(asking).buffered(4).try_collect().await?;
  let times: HashMap<&str, i64> = saved.iter().map(|saved| (saved.uri.as_str(), saved.at)).collect();
  let all: Vec<_> = replies.iter().flat_map(|reply| read_metadata(reply, &times)).collect();
  // Spotify can lose some of them, but hardly all
  if all.is_empty() && !saved.is_empty() {
    return Err("Spotify did not say what is in it".into());
  }
  Ok(all)
}

fn requests(kind: ExtensionKind, saved: &[Saved]) -> Vec<EntityRequest> {
  let query = ExtensionQuery { extension_kind: kind.into(), ..Default::default() };
  let request =
    |saved: &Saved| EntityRequest { entity_uri: saved.uri.clone(), query: vec![query.clone()], ..Default::default() };
  saved.iter().map(request).collect()
}

fn read_metadata<M: Metadata>(reply: &BatchedExtensionResponse, times: &HashMap<&str, i64>) -> Vec<(Link, i64, M)> {
  let all = reply.extended_metadata.iter().flat_map(|all| &all.extension_data);
  let read = |data: &librespot_protocol::entity_extension_data::EntityExtensionData| {
    let message = M::Message::parse_from_bytes(&data.extension_data.as_ref()?.value).ok()?;
    let metadata = M::parse(&message, &SpotifyUri::from_uri(&data.entity_uri).ok()?).ok()?;
    Some((Link::parse(&data.entity_uri).ok()?, times.get(data.entity_uri.as_str()).copied()?, metadata))
  };
  all.filter_map(read).collect()
}

#[cfg(test)]
mod tests {
  use librespot_protocol::entity_extension_data::EntityExtensionData;
  use librespot_protocol::extended_metadata::EntityExtensionDataArray;
  use librespot_protocol::playlist4_external::{Item, MetaItem};
  use protobuf::MessageField;

  use super::*;

  const ID: &str = "37i9dQZF1DXcBWIGoYBM5M";

  fn page(items: &[(&str, &str)]) -> SelectedListContent {
    let mut page = SelectedListContent::new();
    let contents = page.contents.mut_or_insert_default();
    for (uri, name) in items {
      let (mut item, mut meta) = (Item::new(), MetaItem::new());
      item.set_uri(uri.to_string());
      item.attributes.mut_or_insert_default().set_timestamp(1_700_000_000_500);
      if !name.is_empty() {
        meta.attributes.mut_or_insert_default().set_name(name.to_string());
        meta.set_owner_username("someone".into());
        meta.set_length(9);
      }
      contents.items.push(item);
      contents.meta_items.push(meta);
    }
    page
  }

  #[test]
  fn reads_playlists_in_folders() {
    let [one, two, three, gone] =
      ["M", "N", "P", "Q"].map(|end| format!("spotify:playlist:37i9dQZF1DXcBWIGoYBM5{end}"));
    let (mut folders, mut entries) = (Vec::new(), Vec::new());
    let first = [("spotify:start-group:0a1b:On+the%20road%3A+%C3%BC", ""), (&one, "One"), (&gone, "")];
    read_playlists(&page(&first), &mut folders, &mut entries);
    let nested = [("spotify:start-group:2c", ""), ("spotify:start-group:3d:Far", ""), (&two, "Two")];
    read_playlists(&page(&nested), &mut folders, &mut entries);
    let ends = [("spotify:end-group:3d", ""), ("spotify:end-group:2c", ""), ("spotify:end-group:0a1b", "")];
    read_playlists(&page(&ends), &mut folders, &mut entries);
    read_playlists(&page(&[(&three, "Three")]), &mut folders, &mut entries);
    let read: Vec<_> = entries.iter().map(|entry| (entry.name.as_str(), entry.folder.as_deref())).collect();
    assert_eq!(read, [("One", Some("On the road: ü")), ("Two", Some("On the road: ü / Far")), ("Three", None)]);
    assert_eq!((entries[0].added, entries[0].tracks), (1_700_000_000, Some(9)));
    assert_eq!((entries[0].by.as_deref(), entries[0].link.to_string()), (Some("someone"), one));
  }

  #[test]
  fn reads_what_was_played_or_nothing() {
    let item = |time: &str| format!(r#"{{"uri":"spotify:album:{ID}","lastPlayedTime":{time}}}"#);
    let read = |items: &str| read_played(format!(r#"{{"playContexts":[{items}]}}"#).as_bytes());
    let show = format!(r#"{{"uri":"spotify:show:{ID}","lastPlayedTime":"1700000009000"}}"#);
    let liked = r#"{"uri":"spotify:user:someone:collection","lastPlayedTime":1700000002000}"#;
    let played =
      read(&[item("1700000001000"), item("\"1700000005000\""), show.clone(), liked.into()].join(",")).unwrap();
    let album = Link::parse(&format!("spotify:album:{ID}")).unwrap();
    assert_eq!(played, HashMap::from([(album, 1_700_000_005), (Link::liked_songs(), 1_700_000_002)]));
    for other in ["", &show, &item("1700000001"), &item("null"), r#"{"lastPlayedTime":1700000001000}"#] {
      assert_eq!(read(other), None, "{other}");
    }
    for other in ["", "[]", "{}", r#"{"playContexts":{}}"#] {
      assert_eq!(read_played(other.as_bytes()), None, "{other}");
    }
  }

  #[test]
  fn reads_many_albums_at_once() {
    use librespot_protocol::metadata as proto;
    let mut album = proto::Album::new();
    album.set_gid(vec![7; 16]);
    album.set_name("Slow Tide".into());
    let mut artist = proto::Artist::new();
    artist.set_gid(vec![8; 16]);
    artist.set_name("The Paper Lanterns".into());
    album.artist.push(artist);
    let uri = format!("spotify:album:{ID}");
    let data = |value: Option<Vec<u8>>| EntityExtensionData {
      entity_uri: uri.clone(),
      extension_data: match value {
        Some(value) => MessageField::some(protobuf::well_known_types::any::Any { value, ..Default::default() }),
        None => MessageField::none(),
      },
      ..Default::default()
    };
    let array = EntityExtensionDataArray {
      extension_data: vec![data(None), data(Some(album.write_to_bytes().unwrap()))],
      ..Default::default()
    };
    let reply = BatchedExtensionResponse { extended_metadata: vec![array], ..Default::default() };
    let albums = read_metadata::<Album>(&reply, &HashMap::from([(uri.as_str(), 5)]));
    let entries: Vec<_> = albums.into_iter().map(from_album).collect();
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].title().as_str(), entries[0].added), ("Slow Tide – The Paper Lanterns", 5));
  }

  #[test]
  fn names_the_parts_that_are_lost() {
    let mut lost = Lost::default();
    assert_eq!(lost.keep("playlists", Ok(1)), Some(1));
    assert_eq!(lost.keep::<i32>("albums", Err("no".into())), None);
    assert_eq!(lost.keep::<i32>("artists", Err("nor this".into())), None);
    assert_eq!((lost.parts, lost.error.unwrap().to_string()), (vec!["albums", "artists"], "albums: no".into()));
  }

  #[test]
  fn liked_songs_go_by_the_last_one() {
    let saved = |uri: &str, at| Saved { uri: uri.into(), at };
    let entry = liked_songs(&[saved("spotify:track:a", 3), saved("spotify:track:b", 9), saved("spotify:other:c", 20)]);
    assert!(entry.is_some_and(|entry| entry.added == 9 && entry.tracks == Some(2)));
    assert!(liked_songs(&[]).is_none());
  }
}
