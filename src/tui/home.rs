//! The main screen: what is being synced, and what can be done with it.

use std::collections::HashMap;
use std::sync::Arc;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui_image::Image;

use super::App;
use super::pictures::Picture;
use crate::link::{Kind, Link};
use crate::sources::{self, Source};
use crate::sync::{self, Event};

/// How far the running sync is, or the last one got.
#[derive(Default)]
pub struct Progress {
  pub running: bool,
  states: HashMap<Link, State>,
  /// What is being synced.
  current: Option<Link>,
  /// The track being downloaded.
  track: Option<String>,
  /// Its cover.
  artwork: Option<Arc<Vec<u8>>>,
  without_lyrics: usize,
}

#[derive(Default)]
struct State {
  stage: Stage,
  tracks: usize,
  missing: usize,
  /// How many of the missing tracks have had their turn, counting the one being downloaded.
  started: usize,
  failed: usize,
}

#[derive(Default)]
enum Stage {
  #[default]
  Waiting,
  Syncing,
  Synced,
  Failed(String),
  Postponed,
}

impl Progress {
  pub fn start(links: &[Link]) -> Progress {
    let states = links.iter().map(|link| (link.clone(), State::default())).collect();
    Progress { running: true, states, ..Progress::default() }
  }

  pub fn update(&mut self, event: Event) {
    if let Event::Started { link, .. }
    | Event::Synced { link }
    | Event::Failed { link, .. }
    | Event::Postponed { link } = &event
    {
      self.current = Some(link.clone());
      self.track = None;
      self.artwork = None;
    }
    let Some(current) = &self.current else { return };
    let state = self.states.entry(current.clone()).or_default();
    match event {
      Event::Started { tracks, missing, .. } => {
        *state = State { stage: Stage::Syncing, tracks, missing, ..State::default() };
      }
      Event::Track { artist, title } => {
        state.started += 1;
        self.track = Some(format!("{title} – {artist}"));
      }
      Event::Artwork { jpeg } => self.artwork = Some(Arc::new(jpeg)),
      Event::NoLyrics { .. } => self.without_lyrics += 1,
      Event::TrackFailed { .. } => state.failed += 1,
      Event::Synced { .. } => state.stage = Stage::Synced,
      Event::Failed { error, .. } => state.stage = Stage::Failed(error),
      Event::Postponed { .. } => state.stage = Stage::Postponed,
    }
  }

  /// Whether something could not be synced, though nothing went wrong if the sync was fine.
  pub fn failed(&self) -> bool {
    self.states.values().any(|state| matches!(state.stage, Stage::Failed(_)))
  }

  /// Whether something waits for the next sync.
  pub fn postponed(&self) -> bool {
    self.states.values().any(|state| matches!(state.stage, Stage::Postponed))
  }

  pub fn end(&mut self) {
    self.running = false;
    self.track = None;
    self.artwork = None;
    self.states.retain(|_, state| !matches!(state.stage, Stage::Waiting | Stage::Syncing));
  }
}

impl App {
  pub fn home_key(&mut self, key: KeyEvent) {
    if self.offer_key(key) {
      return;
    }
    if self.input.is_some() {
      match key.code {
        KeyCode::Esc => self.input = None,
        _ => self.library_key(key),
      }
      return;
    }
    if std::mem::take(&mut self.removing) {
      if key.code == KeyCode::Char('y') {
        self.remove();
      }
      return;
    }
    match key.code {
      KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
      KeyCode::Down | KeyCode::Char('j') => {
        self.selected = (self.selected + 1).min(self.sources.len().saturating_sub(1));
      }
      KeyCode::Char('a') => self.open_library(),
      KeyCode::Char('x') | KeyCode::Delete | KeyCode::Backspace => self.removing = !self.sources.is_empty(),
      KeyCode::Char('s') => self.sync(),
      KeyCode::Char('g') => self.open_setup(),
      KeyCode::Char('q') => self.quit = true,
      _ => (),
    }
  }

  fn remove(&mut self) {
    let Some(source) = self.sources.get(self.selected) else { return };
    let removed = sources::remove(&self.paths.data, &source.link).map(|_| ()).map_err(|e| e.to_string());
    self.refresh();
    self.tell(removed, "Removed. Music keeps what it has of it.");
  }

  /// The cover of what is being downloaded, or else of what is selected.
  pub fn cover(&self) -> Option<Picture> {
    if let Some(artwork) = &self.progress.artwork {
      return Some(Picture::Artwork(artwork.clone()));
    }
    sources::cover(&self.paths.data, &self.sources.get(self.selected)?.link).map(Picture::Cover)
  }

  /// The library in place of the list.
  fn draw_add(&self, frame: &mut Frame) {
    let mut keys = self.library_keys();
    keys.push(("esc", "back"));
    if let Some((_, answers)) = self.offer_text() {
      keys = answers.to_vec();
    }
    let status = Line::raw(self.library_count()).dim();
    let content = self.draw_page(frame, "Add from Spotify", status, &keys, 36);
    let list = self.draw_cover(frame, content, self.pictures.on(), 4);
    self.draw_library(frame, list, content.width);
  }

  /// Draws the cover next to the list if there is room, this far down, and returns the area for the rest.
  fn draw_cover(&self, frame: &mut Frame, content: Rect, on: bool, down: u16) -> Rect {
    if !on || content.width < 70 || content.height < 12 {
      return content;
    }
    let [left, _, right] =
      Layout::horizontal([Constraint::Min(0), Constraint::Length(3), Constraint::Length(18)]).areas(content);
    let [_, right] = Layout::vertical([Constraint::Length(down), Constraint::Length(9)]).areas(right);
    if let Some((_, Some(cover))) = self.pictures.shown() {
      frame.render_widget(Image::new(cover), right);
    }
    left
  }

  pub fn draw_home(&self, frame: &mut Frame) {
    if self.input.is_some() {
      return self.draw_add(frame);
    }
    let offer = self.offer_text();
    let keys: &[(&str, &str)] = if let Some((_, keys)) = &offer {
      keys
    } else if self.removing {
      &[("y", "remove"), ("any other key", "keep")]
    } else {
      &[("a", "add"), ("x", "remove"), ("s", "sync"), ("g", "setup"), ("q", "quit")]
    };
    let hourly = match (self.installing, self.job) {
      (true, _) => format!("{} hourly sync", self.spinner()),
      (_, true) => "● hourly sync on".into(),
      (_, false) => "○ hourly sync off".into(),
    };
    let hourly = if self.job { Line::raw(hourly) } else { Line::raw(hourly).dim() };
    let content = self.draw_page(frame, "", hourly, keys, self.sources.len() as u16 + 13);
    // next to the list, which keeps its width when what is selected happens to have no cover
    let covers = self.pictures.on() && (self.covers || self.progress.running);
    let content = self.draw_cover(frame, content, covers, 3);
    // in a low terminal, the list matters more than the title and the space around it
    let roomy = u16::from(content.height >= 10);
    let [_, title, _, list, _, detail] = Layout::vertical([
      Constraint::Length(roomy),
      Constraint::Length(roomy),
      Constraint::Length(roomy),
      Constraint::Max(self.sources.len().max(2) as u16),
      Constraint::Length(roomy),
      Constraint::Min(2),
    ])
    .areas(content);
    let count = match self.sources.len() {
      0 => String::new(),
      count => format!("  {count}"),
    };
    frame.render_widget(Line::from(vec![Span::raw("Your music").bold(), Span::raw(count).dim()]), title);
    if self.sources.is_empty() {
      let text = ["Nothing to sync yet.", "Press a to pick from your Spotify library, or paste a link here."];
      frame.render_widget(Paragraph::new(text.map(|line| Line::raw(line).dim()).to_vec()), list);
    }
    // keeps the selected one in view
    let above = (self.selected + 1).saturating_sub(usize::from(list.height));
    for (row, (at, source)) in list.rows().zip(self.sources.iter().enumerate().skip(above)) {
      self.draw_source(frame, row, source, at == self.selected);
    }
    match offer {
      Some((text, _)) => frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), detail),
      None => self.draw_detail(frame, detail),
    }
  }

  fn draw_source(&self, frame: &mut Frame, row: Rect, source: &Source, selected: bool) {
    let filled = self.theme.filled(self.color());
    let (style, bar) = match selected {
      true => (filled, Style::new()),
      false => (Style::new(), self.theme.mark(self.color())),
    };
    frame.buffer_mut().set_style(row, style);
    // dimmed text on the accent would be hard to read
    let faint = if selected { Style::new() } else { Style::new().dim() };
    let status = match self.progress.states.get(&source.link) {
      None => Line::raw(""),
      Some(State { stage: Stage::Waiting, .. }) => Line::styled("waiting", faint),
      Some(State { stage: Stage::Failed(_), .. }) => Line::raw("not synced !"),
      Some(State { stage: Stage::Postponed, .. }) => Line::styled("next sync", faint),
      Some(State { stage: Stage::Syncing, missing, started, .. }) => {
        const BAR: usize = 16;
        // a track that failed is tried again if it is on a playlist twice
        let done = started.saturating_sub(1).min(*missing);
        let full = (done * BAR).checked_div(*missing).unwrap_or(BAR);
        Line::from(vec![
          Span::styled("━".repeat(full), bar),
          Span::styled("─".repeat(BAR - full), faint),
          Span::raw(format!("  {done} of {missing} new")),
        ])
      }
      Some(State { stage: Stage::Synced, tracks, failed: 0, .. }) => {
        Line::styled(format!("{} ✓", sync::count(source.link.kind, *tracks)), faint)
      }
      Some(State { stage: Stage::Synced, tracks, failed, .. }) => {
        Line::raw(format!("{} of {} !", tracks.saturating_sub(*failed), sync::count(source.link.kind, *tracks)))
      }
    };
    let name = match &source.name {
      Some(name) => Span::raw(name.as_str()),
      None => Span::styled(source.to_string().replace("https://open.spotify.com/", ""), faint),
    };
    let kind = match source.link.kind {
      Kind::Playlist | Kind::LikedSongs => "",
      _ if source.name.is_none() => "",
      Kind::Show => "  podcast",
      Kind::Episode => "  episode",
      Kind::Album => "  album",
      Kind::Track => "  track",
      Kind::Artist => "  artist",
    };
    let mark = if selected { "› " } else { "  " };
    let [left, _, right, _] = Layout::horizontal([
      Constraint::Fill(1),
      Constraint::Length(2),
      Constraint::Length(status.width() as u16),
      Constraint::Length(1),
    ])
    .areas(row);
    // of a long name, the end goes missing and not what this is
    let [name_area, kind_area] = Layout::horizontal([Constraint::Fill(1), Constraint::Length(kind.len() as u16)])
      .areas(Rect { width: left.width.min((2 + name.width() + kind.len()) as u16), ..left });
    frame.render_widget(Line::from(vec![Span::raw(mark), if selected { name.bold() } else { name }]), name_area);
    frame.render_widget(Span::styled(kind, faint), kind_area);
    frame.render_widget(status, right);
  }

  /// Below the list: a question, or what is going on.
  fn draw_detail(&self, frame: &mut Frame, area: Rect) {
    let selected = self.sources.get(self.selected);
    let text = if self.removing {
      let name = selected.and_then(|source| source.name.as_deref()).unwrap_or("this");
      let keeps = match selected.map(|source| source.link.kind) {
        Some(Kind::Playlist | Kind::LikedSongs) => "Music keeps the playlist and its tracks.",
        Some(Kind::Show) => "Music keeps the playlist and its episodes.",
        Some(Kind::Episode) => "Music keeps the episode.",
        _ => "Music keeps the tracks.",
      };
      vec![Line::raw(format!("Stop syncing {name}?")).bold(), Line::raw(keeps).dim()]
    } else if self.progress.running {
      let track = self.progress.track.as_deref().unwrap_or("Looking for changes");
      let mut text = vec![Line::raw(format!("{} {track}", self.spinner()))];
      let [speed, quit] = ["  Spotify allows about 120 tracks an hour.", "It is safe to quit."];
      match area.width {
        ..62 => text.extend([Line::raw(speed).dim(), Line::raw(format!("  {quit}")).dim()]),
        _ => text.push(Line::raw(format!("{speed} {quit}")).dim()),
      }
      text
    } else {
      let state = selected.and_then(|source| self.progress.states.get(&source.link));
      match state {
        Some(State { stage: Stage::Failed(error), .. }) => vec![Line::raw(error.as_str())],
        Some(State { stage: Stage::Postponed, .. }) => {
          vec![Line::raw("Spotify was asked too much, so this waits for the next sync.").dim()]
        }
        _ if self.progress.without_lyrics > 0 => {
          vec![
            Line::raw(format!("The lyrics of {} tracks could not be looked up.", self.progress.without_lyrics)).dim(),
          ]
        }
        _ => vec![],
      }
    };
    frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), area);
  }
}
