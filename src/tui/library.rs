//! The user's Spotify library, to pick from. Typing narrows it down, and a link typed or pasted there works too, so
//! what moves around in it are keys that cannot be part of a name.

use std::collections::HashMap;
use std::sync::Arc;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use super::pictures::Picture;
use super::{App, Message};
use crate::library::{self, Entry, Library};
use crate::link::{Kind, Link};
use crate::spotify::Details;
use crate::{sources, spotify, sync};

const KINDS: [(Option<Kind>, &str); 5] = [
  (None, "All"),
  (Some(Kind::Playlist), "Playlists"),
  (Some(Kind::Album), "Albums"),
  (Some(Kind::Artist), "Artists"),
  (Some(Kind::Show), "Podcasts"),
];

#[derive(Default)]
pub struct Browser {
  /// What was loaded last, which stays there while it is loaded again.
  library: Option<Library>,
  pub loading: bool,
  error: Option<String>,
  session: Option<spotify::Session>,
  kind: Option<Kind>,
  /// The place on the list as it is narrowed down now.
  selected: usize,
  /// The covers looked up so far, with nothing for those that are not there.
  covers: HashMap<Link, Option<Arc<Vec<u8>>>>,
  /// How many tracks of a playlist or episodes of a show would be synced, for those looked up since the library was loaded.
  counts: HashMap<Link, Option<usize>>,
  /// Whether one of them is being looked up. That is one at a time, so moving through the list skips most.
  looking: bool,
  /// Whether the library was loaded again since that began, so that the answer can be an old one.
  outdated: bool,
}

impl Browser {
  pub fn select_first(&mut self) {
    self.selected = 0;
  }
}

/// Whether this is meant as a link, and not as part of a name.
pub fn is_link(text: &str) -> bool {
  let text = text.trim_start();
  text.starts_with("spotify:") || ["://", "spotify.com/", "spotify.link/"].iter().any(|part| text.contains(part))
}

impl App {
  /// Opens the library with an empty field. What was there before shows until the new one is loaded.
  pub fn open_library(&mut self) {
    self.input = Some(String::new());
    self.browser.selected = 0;
    self.load_library();
  }

  fn load_library(&mut self) {
    if !self.logged_in || self.browser.loading {
      return;
    }
    self.browser.loading = true;
    self.browser.error = None;
    let (data, session) = (self.paths.data.clone(), self.browser.session.clone());
    self.spawn(async move { library::load(&data, session).await }, Message::LibraryLoaded);
  }

  pub fn library_loaded(&mut self, result: Result<(spotify::Session, Library), String>) {
    self.browser.loading = false;
    match result {
      Ok((session, library)) => {
        self.browser.session = Some(session);
        self.show_library(library);
      }
      Err(e) if self.browser.library.is_some() && self.input.is_some() => {
        self.fail(format!("This is not up to date, as Spotify cannot be reached: {e}"));
      }
      Err(e) => self.browser.error = Some(e),
    }
  }

  pub fn show_library(&mut self, mut library: Library) {
    let selected = self.selected_entry().map(|entry| entry.link.clone());
    if !library.missing.is_empty() && self.input.is_some() {
      let missing = library.missing.join(", ");
      self.fail(format!("Could not load this from Spotify: {missing}. The rest is here, and links work."));
    }
    library.sort(self.settings.order);
    // some may work or have changed now, except for covers that are known to be made from the same as before
    let made_from = |library: &Library, link: &Link| {
      library.entries.iter().find(|entry| entry.link == *link).and_then(|entry| entry.cover.clone())
    };
    if let Some(before) = &self.browser.library {
      self.browser.covers.retain(|link, cover| {
        let from = made_from(&library, link);
        cover.is_some() && from.is_some() && from == made_from(before, link)
      });
    }
    self.browser.counts.clear();
    self.browser.outdated = self.browser.looking;
    self.browser.library = Some(library);
    self.select_entry(selected.filter(|_| self.browser.selected > 0));
  }

  fn select_entry(&mut self, link: Option<Link>) {
    let at = link.and_then(|link| self.entries().iter().position(|entry| entry.link == link));
    self.browser.selected = at.unwrap_or(0);
  }

  /// What the list has on it now.
  fn entries(&self) -> Vec<&Entry> {
    let text = self.input.as_deref().unwrap_or_default();
    self.browser.library.as_ref().map(|library| library.filter(self.browser.kind, text)).unwrap_or_default()
  }

  fn selected_entry(&self) -> Option<&Entry> {
    self.entries().get(self.browser.selected).copied()
  }

  /// Whether what is in the field goes by its link, which without a library is all that works.
  fn has_link(&self) -> bool {
    let text = self.input.as_deref().unwrap_or_default();
    is_link(text) || self.browser.library.is_none() && !text.trim().is_empty()
  }

  /// Takes the keys that work the same wherever the library shows.
  pub fn library_key(&mut self, key: KeyEvent) {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    let last = self.entries().len().saturating_sub(1);
    let selected = &mut self.browser.selected;
    match key.code {
      KeyCode::Up => *selected = selected.saturating_sub(1),
      KeyCode::Down => *selected = (*selected + 1).min(last),
      KeyCode::PageUp => *selected = selected.saturating_sub(10),
      KeyCode::PageDown => *selected = (*selected + 10).min(last),
      KeyCode::Home => *selected = 0,
      KeyCode::End => *selected = last,
      KeyCode::Left => self.change_kind(KINDS.len() - 1),
      KeyCode::Right => self.change_kind(1),
      KeyCode::Char('o') if control => self.change_order(),
      KeyCode::Enter => self.library_enter(),
      _ => {
        let before = self.input.clone();
        self.type_key(key);
        if self.input != before {
          self.browser.selected = 0;
        }
      }
    }
  }

  fn change_kind(&mut self, by: usize) {
    let at = KINDS.iter().position(|(kind, _)| *kind == self.browser.kind).unwrap_or(0);
    self.browser.kind = KINDS[(at + by) % KINDS.len()].0;
    self.browser.selected = 0;
  }

  fn change_order(&mut self) {
    let Some(library) = &mut self.browser.library else { return };
    let order = library.next_order(self.settings.order);
    library.sort(order);
    self.browser.selected = 0;
    self.change_settings(|settings| settings.order = order);
  }

  fn library_enter(&mut self) {
    if self.has_link() {
      let links = self.input.clone().unwrap_or_default();
      return self.add(&links);
    }
    if self.browser.library.is_none() {
      return self.load_library();
    }
    let Some(entry) = self.selected_entry() else { return };
    let (link, title) = (entry.link.clone(), entry.title());
    if self.is_added(&link) {
      let removed = sources::remove(&self.paths.data, &link).map(|_| ()).map_err(|e| e.to_string());
      self.refresh();
      self.tell(removed, &format!("Removed {title}. Music keeps what it has of it."));
    } else if link.kind == Kind::Artist {
      self.offer(link);
    } else {
      let data = &self.paths.data;
      let added = sources::add(data, &link).and_then(|_| sources::set_name(data, &link, &title));
      self.added(&link, added);
    }
  }

  fn is_added(&self, link: &Link) -> bool {
    self.sources.iter().any(|source| source.link == *link)
  }

  /// What enter does now, or nothing.
  pub fn library_enter_does(&self) -> &'static str {
    match self.selected_entry() {
      _ if self.has_link() => "add",
      Some(entry) if self.is_added(&entry.link) => "remove",
      Some(_) => "add",
      None if self.browser.error.is_some() => "try again",
      None => "",
    }
  }

  /// The keys for the list, if there is one.
  pub fn library_keys(&self) -> Vec<(&'static str, &'static str)> {
    let mut keys = vec![("enter", self.library_enter_does())];
    if self.browser.library.is_some() && !self.has_link() {
      keys.extend([("↑ ↓", "choose"), ("← →", "kind"), ("ctrl o", "order")]);
    }
    keys.retain(|(_, does)| !does.is_empty());
    keys
  }

  /// Has the cover of what is selected looked up, and how much of a playlist or show would be synced, unless that was
  /// done.
  pub fn look_closer(&mut self) {
    let Some(session) = self.browser.session.clone().filter(|_| !self.browser.looking && !self.has_link()) else {
      return;
    };
    let Some(entry) = self.selected_entry() else { return };
    let (link, known) = (entry.link.clone(), entry.cover.clone());
    let with_cover = self.pictures.on() && !self.browser.covers.contains_key(&link);
    if with_cover || matches!(link.kind, Kind::Playlist | Kind::Show) && !self.browser.counts.contains_key(&link) {
      self.browser.looking = true;
      let wanted = link.clone();
      let look = async move { Ok(spotify::details(&session, &wanted, known, with_cover).await) };
      self.spawn(look, move |details| Message::LibraryDetails(link, details.ok(), with_cover));
    }
  }

  pub fn looked_closer(&mut self, link: Link, details: Option<Details>, with_cover: bool) {
    self.browser.looking = false;
    if std::mem::take(&mut self.browser.outdated) {
      return;
    }
    let (tracks, cover) = details.map_or((None, None), |details| (details.tracks, details.cover));
    if with_cover {
      self.browser.covers.insert(link.clone(), cover.map(Arc::new));
    }
    self.browser.counts.insert(link, tracks);
  }

  /// The cover of what is selected, once it is there.
  pub fn library_cover(&self) -> Option<Picture> {
    let entry = self.selected_entry().filter(|_| self.pictures.on() && !self.has_link())?;
    self.browser.covers.get(&entry.link)?.clone().map(Picture::Artwork)
  }

  pub fn library_count(&self) -> String {
    match &self.browser.library {
      Some(_) if self.browser.loading => format!("{} loading", self.spinner()),
      // as many as there are on the list of all
      Some(library) => format!("{} in your library", library.filter(None, "").len()),
      None => String::new(),
    }
  }

  /// The field, the list and what there is to say about the selected one.
  /// The line with the kinds and the order goes above the cover too, up to this width.
  pub fn draw_library(&self, frame: &mut Frame, area: Rect, width: u16) {
    let roomy = u16::from(area.height >= 10);
    let offer = self.offer_text().map(|(text, _)| text);
    let [field, _, tabs, _, list, _, detail] = Layout::vertical([
      Constraint::Length(1),
      Constraint::Length(roomy),
      Constraint::Length(1),
      Constraint::Length(roomy),
      Constraint::Min(1),
      Constraint::Length(roomy),
      // the question about an artist can take one more
      Constraint::Length(if offer.is_some() { 3 } else { 2 }),
    ])
    .areas(area);
    self.draw_input(frame, field, "Type to filter, or paste a link");
    let says = if self.has_link() {
      Some(vec![Line::raw("Links to playlists, albums, tracks, artists, podcasts and Liked Songs work.").dim()])
    } else {
      self.library_says()
    };
    if let Some(text) = says {
      let text = offer.unwrap_or(text);
      let area = tabs.union(detail);
      return frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), area);
    }

    let Some(library) = &self.browser.library else { return };
    let order = library.order(self.settings.order).name();
    // lines up with the marks on the list, or with the edge of the page
    let edge = order.len() as u16 + u16::from(width == area.width);
    let [left, right] =
      Layout::horizontal([Constraint::Min(0), Constraint::Length(edge)]).areas(Rect { width, ..tabs });
    // where they do not all fit, the arrow keys still go through them
    let fit = KINDS.iter().map(|(_, name)| name.len() + 2).sum::<usize>() <= usize::from(left.width) + 2;
    let kinds = KINDS.iter().filter(|(kind, _)| fit || *kind == self.browser.kind).flat_map(|(kind, name)| {
      let name = if *kind == self.browser.kind { Span::raw(*name).bold().underlined() } else { Span::raw(*name).dim() };
      [name, Span::raw("  ")]
    });
    frame.render_widget(Line::from_iter(kinds), left);
    frame.render_widget(Line::raw(order).dim(), right);

    let entries = self.entries();
    if entries.is_empty() {
      frame.render_widget(Line::raw("Nothing like this in your library.").dim(), list);
    }
    // keeps the selected one in view
    let above = (self.browser.selected + 1).saturating_sub(usize::from(list.height));
    for (row, (at, entry)) in list.rows().zip(entries.iter().enumerate().skip(above)) {
      self.draw_entry(frame, row, entry, at == self.browser.selected);
    }
    let text = offer.or_else(|| {
      let entry = entries.get(self.browser.selected)?;
      let tracks = entry.tracks.or_else(|| self.browser.counts.get(&entry.link).copied().flatten());
      Some(vec![Line::raw(about(entry, tracks)).dim()])
    });
    frame.render_widget(Paragraph::new(text.unwrap_or_default()).wrap(Wrap { trim: false }), detail);
  }

  /// What shows in place of the list when there is none.
  fn library_says(&self) -> Option<Vec<Line<'static>>> {
    let (text, more) = match (&self.browser.library, &self.browser.error) {
      _ if !self.logged_in => (
        "Not logged in to Spotify.".into(),
        "Your library shows up here once you are: that is step 2 of the setup. Links can be added without.".into(),
      ),
      (Some(library), _) if library.entries.is_empty() => (
        "Your Spotify library is empty.".into(),
        "Save playlists, albums or artists in Spotify, or paste a link here.".into(),
      ),
      (Some(_), _) => return None,
      (None, Some(error)) => ("Could not load your Spotify library. Are you online?".into(), error.clone()),
      (None, None) => (format!("{} Loading your Spotify library", self.spinner()), String::new()),
    };
    Some(vec![Line::raw(text).bold(), Line::raw(more).dim()])
  }

  fn draw_entry(&self, frame: &mut Frame, row: Rect, entry: &Entry, selected: bool) {
    let style = if selected { self.theme.filled(self.color()) } else { Style::new() };
    frame.buffer_mut().set_style(row, style);
    // dimmed text on the accent would be hard to read
    let faint = if selected { Style::new() } else { Style::new().dim() };
    let status = Line::from(vec![
      Span::styled(if entry.pinned.is_some() { "pinned" } else { "" }, faint),
      Span::raw(if self.is_added(&entry.link) { "  ✓" } else { "   " }),
    ]);
    let by = match entry.link.kind {
      Kind::Artist => "  artist".into(),
      _ => entry.by.as_ref().map(|by| format!("  {by}")).unwrap_or_default(),
    };
    let [left, _, right, _] = Layout::horizontal([
      Constraint::Fill(1),
      Constraint::Length(1),
      Constraint::Length(status.width() as u16),
      Constraint::Length(1),
    ])
    .areas(row);
    let name = Span::raw(entry.name.as_str());
    let line = Line::from(vec![
      Span::raw(if selected { "› " } else { "  " }),
      if selected { name.bold() } else { name },
      Span::styled(by, faint),
    ]);
    frame.render_widget(line, left);
    frame.render_widget(status, right);
  }
}

/// "Album by Someone, 12 tracks", and the folder of a playlist.
fn about(entry: &Entry, tracks: Option<usize>) -> String {
  let mut text = match entry.link.kind {
    Kind::Playlist => "Playlist",
    Kind::LikedSongs => "Every song you liked",
    Kind::Album => "Album",
    Kind::Track => "Track",
    Kind::Artist => "Artist: albums, singles and EPs",
    Kind::Show => "Podcast",
    Kind::Episode => "Episode",
  }
  .to_owned();
  if let Some(by) = &entry.by {
    text += &format!(" {} {by}", if entry.link.kind == Kind::Episode { "of" } else { "by" });
  }
  if let Some(tracks) = tracks {
    let newest = if entry.link.kind == Kind::Show { "its newest " } else { "" };
    text += &format!(", {newest}{}", sync::count(entry.link.kind, tracks));
  }
  if let Some(folder) = &entry.folder {
    text += &format!(", in {folder}");
  }
  text
}
