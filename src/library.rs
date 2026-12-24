//! The user's library on Spotify: what is in it, and the orders that Spotify's own apps offer for it.

use std::cmp::Ordering;
use std::path::Path;
use std::time::Duration;

use crate::link::{Kind, Link};
use crate::{Res, spotify};

pub struct Entry {
  pub link: Link,
  pub name: String,
  /// Who made it, or the show that an episode is from. Artists and Liked Songs have nobody here, nor do playlists of
  /// accounts whose name is not known.
  pub by: Option<String>,
  /// The folder that a playlist is in, with those around it.
  pub folder: Option<String>,
  /// How many would be synced. Of playlists and shows, that takes a closer look.
  pub tracks: Option<usize>,
  /// When it was added to the library, like the other times in seconds since 1970, or 0 if Spotify does not say.
  pub added: i64,
  pub played: Option<i64>,
  pub pinned: Option<i64>,
  /// Its place among all of them as Spotify keeps them, which for playlists is that on the playlist list.
  pub place: usize,
  /// What its cover is made from, if that is known without looking further into it.
  pub cover: Option<spotify::Cover>,
}

impl Entry {
  /// What it is called on the list of things to sync.
  pub fn title(&self) -> String {
    match (&self.by, self.link.kind) {
      (Some(by), Kind::Album | Kind::Episode) => format!("{} – {by}", self.name),
      _ => self.name.clone(),
    }
  }

  /// Whether every word of `text` is in its name, its creator or its folder.
  fn matches(&self, text: &str) -> bool {
    let names = [Some(&self.name), self.by.as_ref(), self.folder.as_ref()];
    let names: Vec<String> = names.into_iter().flatten().map(|name| name.to_lowercase()).collect();
    text.to_lowercase().split_whitespace().all(|word| names.iter().any(|name| name.contains(word)))
  }
}

/// These have the names that Spotify gives them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Order {
  #[default]
  Recents,
  Added,
  Alphabetical,
  Creator,
}

impl Order {
  pub const ALL: [Order; 4] = [Order::Recents, Order::Added, Order::Alphabetical, Order::Creator];

  pub fn name(self) -> &'static str {
    match self {
      Order::Recents => "Recents",
      Order::Added => "Recently added",
      Order::Alphabetical => "Alphabetical",
      Order::Creator => "Creator",
    }
  }

  fn compare(self, a: &Entry, b: &Entry) -> Ordering {
    let name = |entry: &Entry| {
      let name = entry.name.to_lowercase();
      ["the ", "a "].iter().find_map(|article| name.strip_prefix(article)).map(str::to_owned).unwrap_or(name)
    };
    // Liked Songs are last, after those whose creator is not known
    let creator = |entry: &Entry| match (entry.link.kind, &entry.by) {
      (Kind::LikedSongs, _) => (2, String::new()),
      (Kind::Artist, _) => (0, entry.name.to_lowercase()),
      (_, Some(by)) => (0, by.to_lowercase()),
      (_, None) => (1, String::new()),
    };
    let recent = |entry: &Entry| entry.played.unwrap_or(0).max(entry.added);
    match self {
      Order::Recents => recent(b).cmp(&recent(a)),
      Order::Added => b.added.cmp(&a.added),
      Order::Alphabetical => name(a).cmp(&name(b)).then(a.place.cmp(&b.place)),
      Order::Creator => creator(a).cmp(&creator(b)).then(a.place.cmp(&b.place)),
    }
    .then_with(|| name(a).cmp(&name(b)))
  }
}

pub struct Library {
  pub entries: Vec<Entry>,
  /// Whether Spotify said what was played last. Without that, there is no order by it.
  pub has_recents: bool,
  /// What Spotify did not say, or not in a form that is known. The rest is here.
  pub missing: Vec<&'static str>,
}

impl Library {
  /// The order to use when the user wants this one.
  pub fn order(&self, wanted: Order) -> Order {
    if wanted == Order::Recents && !self.has_recents { Order::Added } else { wanted }
  }

  /// The one after this, starting over at the end.
  pub fn next_order(&self, order: Order) -> Order {
    let at = Order::ALL.iter().position(|each| *each == self.order(order)).unwrap_or(0);
    let next = Order::ALL[(at + 1) % Order::ALL.len()];
    self.order(next)
  }

  /// Sorts the entries, with the pinned ones first in every order, and the first one pinned at the top.
  pub fn sort(&mut self, wanted: Order) {
    let order = self.order(wanted);
    let pin = |entry: &Entry| (entry.pinned.is_none(), entry.pinned);
    self.entries.sort_by(|a, b| pin(a).cmp(&pin(b)).then_with(|| order.compare(a, b)));
  }

  /// Those of a kind, or of all, that match what was typed. Liked Songs count as a playlist, and shows and episodes are
  /// together. Among all, there are only episodes that were typed for, as they could be many and Spotify leaves them out.
  pub fn filter(&self, kind: Option<Kind>, text: &str) -> Vec<&Entry> {
    let is_kind = |entry: &Entry| match (kind, entry.link.kind) {
      (None, Kind::Episode) => !text.trim().is_empty(),
      (None, _) | (Some(Kind::Playlist), Kind::LikedSongs) | (Some(Kind::Show), Kind::Episode) => true,
      (Some(kind), is) => is == kind,
    };
    self.entries.iter().filter(|entry| is_kind(entry) && entry.matches(text)).collect()
  }
}

/// Reads the library, through `session` if that still works. Returns the one that it used.
pub async fn load(data: &Path, session: Option<spotify::Session>) -> Res<(spotify::Session, Library)> {
  let load = async {
    let session = match session.filter(|session| !session.is_invalid()) {
      Some(session) => session,
      None => spotify::connect(data).await?,
    };
    let library = spotify::library(&session, data).await?;
    Ok((session, library))
  };
  tokio::time::timeout(Duration::from_secs(60), load).await.unwrap_or_else(|_| Err("Spotify does not answer".into()))
}

#[cfg(test)]
pub mod tests {
  use super::*;

  /// Made up: the name, who made it, when it was added, played and pinned.
  type Sample = (&'static str, &'static str, &'static str, i64, Option<i64>, Option<i64>);

  const SAMPLES: [Sample; 8] = [
    ("playlist", "Late Night Drive", "Robin", 100, Some(900), None),
    ("playlist", "sunday kitchen", "Robin", 200, None, Some(10)),
    ("playlist", "Rainy Window", "Alex", 300, Some(310), None),
    ("collection", "Liked Songs", "", 800, Some(810), None),
    ("album", "Slow Tide", "The Paper Lanterns", 700, None, None),
    ("album", "Another Harbor", "Mara Quill", 50, Some(950), None),
    ("artist", "The Paper Lanterns", "", 600, None, Some(20)),
    ("artist", "Mara Quill", "", 0, None, None),
  ];

  pub fn sample() -> Library {
    let entry = |(at, (kind, name, by, added, played, pinned)): (usize, Sample)| Entry {
      link: match kind {
        "collection" => Link::liked_songs(),
        _ => Link::parse(&format!("spotify:{kind}:37i9dQZF1DXcBWIGoYBM5{at}")).unwrap(),
      },
      name: name.into(),
      by: Some(by.to_owned()).filter(|by| !by.is_empty()),
      folder: (name == "Rainy Window").then(|| "Weather".into()),
      tracks: (kind == "album").then_some(12),
      added,
      played,
      pinned,
      place: at,
      cover: None,
    };
    Library { entries: SAMPLES.into_iter().enumerate().map(entry).collect(), has_recents: true, missing: Vec::new() }
  }

  fn names(library: &Library, kind: Option<Kind>, text: &str) -> Vec<String> {
    library.filter(kind, text).iter().map(|entry| entry.name.clone()).collect()
  }

  #[test]
  fn sorts_as_spotify_does() {
    let mut library = sample();
    // the pinned ones come first in all of them, the oldest at the top
    for (order, wanted) in [
      (
        Order::Recents,
        ["Another Harbor", "Late Night Drive", "Liked Songs", "Slow Tide", "Rainy Window", "Mara Quill"],
      ),
      (Order::Added, ["Liked Songs", "Slow Tide", "Rainy Window", "Late Night Drive", "Another Harbor", "Mara Quill"]),
      (
        Order::Alphabetical,
        ["Another Harbor", "Late Night Drive", "Liked Songs", "Mara Quill", "Rainy Window", "Slow Tide"],
      ),
      (
        Order::Creator,
        ["Rainy Window", "Another Harbor", "Mara Quill", "Late Night Drive", "Slow Tide", "Liked Songs"],
      ),
    ] {
      library.sort(order);
      let sorted = names(&library, None, "");
      assert_eq!(sorted[..2], ["sunday kitchen", "The Paper Lanterns"], "{order:?}");
      assert_eq!(sorted[2..], wanted, "{order:?}");
    }
  }

  #[test]
  fn sorts_names_without_articles_and_creators_by_place() {
    let mut library = sample();
    library.entries.truncate(3);
    for (entry, name) in library.entries.iter_mut().zip(["The Zoo", "a garden", "Another Day"]) {
      (entry.name, entry.by, entry.pinned) = (name.into(), Some("Robin".into()), None);
    }
    library.sort(Order::Alphabetical);
    assert_eq!(names(&library, None, ""), ["Another Day", "a garden", "The Zoo"]);
    library.sort(Order::Creator);
    assert_eq!(names(&library, None, ""), ["The Zoo", "a garden", "Another Day"]);
    // nobody known comes after everybody else
    library.entries[0].by = None;
    library.sort(Order::Creator);
    assert_eq!(names(&library, None, ""), ["a garden", "Another Day", "The Zoo"]);
    // the same name twice goes by place too, whatever the order was before
    library.entries[1].name = "A Garden".into();
    library.entries.reverse();
    library.sort(Order::Alphabetical);
    assert_eq!(names(&library, None, ""), ["a garden", "A Garden", "The Zoo"]);
  }

  #[test]
  fn offers_recents_only_if_spotify_has_them() {
    let round = |library: &Library| {
      let mut order = library.order(Order::Recents);
      Order::ALL.map(|_| {
        let next = library.next_order(order);
        std::mem::replace(&mut order, next).name()
      })
    };
    let mut library = sample();
    assert_eq!(round(&library), ["Recents", "Recently added", "Alphabetical", "Creator"]);
    library.has_recents = false;
    assert_eq!(round(&library), ["Recently added", "Alphabetical", "Creator", "Recently added"]);
  }

  #[test]
  fn filters_by_kind_and_words() {
    let library = sample();
    assert_eq!(names(&library, Some(Kind::Playlist), "").len(), 4);
    assert_eq!(names(&library, Some(Kind::Album), ""), ["Slow Tide", "Another Harbor"]);
    assert_eq!(names(&library, None, "LANTERNS"), ["Slow Tide", "The Paper Lanterns"]);
    assert_eq!(names(&library, None, " tide paper "), ["Slow Tide"]);
    assert_eq!(names(&library, None, "weather"), ["Rainy Window"]);
    assert!(names(&library, Some(Kind::Artist), "tide").is_empty());
  }

  #[test]
  fn has_single_episodes_with_the_podcasts() {
    let mut library = sample();
    for (kind, name) in [("show", "Tide Tables"), ("episode", "The Moon")] {
      library.entries.push(Entry {
        link: Link::parse(&format!("spotify:{kind}:37i9dQZF1DXcBWIGoYBM59")).unwrap(),
        name: name.into(),
        by: Some("Tide Tables".into()),
        ..sample().entries.remove(0)
      });
    }
    assert_eq!(names(&library, Some(Kind::Show), ""), ["Tide Tables", "The Moon"]);
    assert_eq!(names(&library, Some(Kind::Show), "moon"), ["The Moon"]);
    assert_eq!(names(&library, None, "").len(), 9);
    assert_eq!(names(&library, None, "tide"), ["Slow Tide", "Tide Tables", "The Moon"]);
    assert_eq!(names(&library, Some(Kind::Playlist), "").len(), 4);
  }
}
