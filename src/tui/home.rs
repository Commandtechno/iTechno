//! The main screen: the playlists, and what can be done with them.

use std::collections::HashMap;
use std::sync::Arc;

use librespot_core::SpotifyUri;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui_image::Image;

use super::App;
use super::pictures::Picture;
use crate::playlists::{self, Playlist};
use crate::sync::Event;

/// How far the running sync is, or the last one got.
#[derive(Default)]
pub struct Progress {
  pub running: bool,
  /// By URI.
  playlists: HashMap<String, State>,
  /// The URI of the playlist being synced.
  current: String,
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
}

impl Progress {
  pub fn start(playlists: &[SpotifyUri]) -> Progress {
    let playlists = playlists.iter().map(|uri| (uri.to_string(), State::default())).collect();
    Progress { running: true, playlists, ..Progress::default() }
  }

  pub fn update(&mut self, event: Event) {
    if let Event::Playlist { uri, .. } | Event::PlaylistSynced { uri } | Event::PlaylistFailed { uri, .. } = &event {
      self.current = uri.clone();
      self.track = None;
      self.artwork = None;
    }
    let state = self.playlists.entry(self.current.clone()).or_default();
    match event {
      Event::Playlist { tracks, missing, .. } => {
        *state = State { stage: Stage::Syncing, tracks, missing, ..State::default() };
      }
      Event::Track { artist, title } => {
        state.started += 1;
        self.track = Some(format!("{title} – {artist}"));
      }
      Event::Artwork { jpeg } => self.artwork = Some(Arc::new(jpeg)),
      Event::NoLyrics { .. } => self.without_lyrics += 1,
      Event::TrackFailed { .. } => state.failed += 1,
      Event::PlaylistSynced { .. } => state.stage = Stage::Synced,
      Event::PlaylistFailed { error, .. } => state.stage = Stage::Failed(error),
    }
  }

  pub fn end(&mut self) {
    self.running = false;
    self.track = None;
    self.artwork = None;
    self.playlists.retain(|_, state| !matches!(state.stage, Stage::Waiting | Stage::Syncing));
  }
}

impl App {
  pub fn home_key(&mut self, key: KeyEvent) {
    if self.input.is_some() {
      match key.code {
        KeyCode::Esc => self.input = None,
        KeyCode::Enter => {
          let links = self.input.clone().unwrap_or_default();
          self.add(&links);
          // a link that did not work stays, to be corrected
          self.input.take_if(|links| links.trim().is_empty());
        }
        _ => self.type_key(key),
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
        self.selected = (self.selected + 1).min(self.playlists.len().saturating_sub(1));
      }
      KeyCode::Char('a') => self.input = Some(String::new()),
      KeyCode::Char('x') | KeyCode::Delete | KeyCode::Backspace => self.removing = !self.playlists.is_empty(),
      KeyCode::Char('s') => self.sync(),
      KeyCode::Char('h') if self.job => self.uninstall_job(),
      KeyCode::Char('h') => self.install_job(),
      KeyCode::Char('c') => {
        let color = self.color().step(1);
        self.change_settings(|settings| settings.color = Some(color));
      }
      KeyCode::Char('g') => self.open_setup(),
      KeyCode::Char('q') => self.quit = true,
      _ => (),
    }
  }

  fn remove(&mut self) {
    let Some(playlist) = self.playlists.get(self.selected) else { return };
    let removed = playlists::remove(&self.paths.data, &playlist.uri).map(|_| ()).map_err(|e| e.to_string());
    self.refresh();
    self.tell(removed, "Removed. Music keeps what it has of it.");
  }

  /// The cover of what is being downloaded, or else of the selected playlist.
  pub fn cover(&self) -> Option<Picture> {
    if let Some(artwork) = &self.progress.artwork {
      return Some(Picture::Artwork(artwork.clone()));
    }
    playlists::cover(&self.paths.data, &self.playlists.get(self.selected)?.uri).map(Picture::Cover)
  }

  pub fn draw_home(&self, frame: &mut Frame) {
    let keys: &[(&str, &str)] = if self.input.is_some() {
      &[("enter", "add"), ("esc", "cancel")]
    } else if self.removing {
      &[("y", "remove"), ("any other key", "keep")]
    } else {
      &[("a", "add"), ("x", "remove"), ("s", "sync"), ("h", "hourly sync"), ("c", "color"), ("g", "setup"), ("q", "quit")]
    };
    let hourly = match (self.installing, self.job) {
      (true, _) => format!("{} hourly sync", self.spinner()),
      (_, true) => "● hourly sync on".into(),
      (_, false) => "○ hourly sync off".into(),
    };
    let hourly = if self.job { Line::raw(hourly) } else { Line::raw(hourly).dim() };
    let mut content = self.draw_page(frame, "", hourly, keys, self.playlists.len() as u16 + 13);
    // next to the list, which keeps its width when the selected playlist happens to have no cover
    let covers = self.pictures.on() && (self.covers || self.progress.running);
    if covers && content.width >= 70 && content.height >= 12 {
      let [left, _, right] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(3), Constraint::Length(18)]).areas(content);
      let [_, right] = Layout::vertical([Constraint::Length(3), Constraint::Length(9)]).areas(right);
      if let Some((_, Some(cover))) = self.pictures.shown() {
        frame.render_widget(Image::new(cover), right);
      }
      content = left;
    }
    // in a low terminal, the list matters more than the title and the space around it
    let roomy = u16::from(content.height >= 10);
    let [_, title, _, list, _, detail] = Layout::vertical([
      Constraint::Length(roomy),
      Constraint::Length(roomy),
      Constraint::Length(roomy),
      Constraint::Max(self.playlists.len().max(2) as u16),
      Constraint::Length(roomy),
      Constraint::Min(2),
    ])
    .areas(content);
    let count = match self.playlists.len() {
      0 => String::new(),
      count => format!("  {count}"),
    };
    frame.render_widget(Line::from(vec![Span::raw("Playlists").bold(), Span::raw(count).dim()]), title);
    if self.playlists.is_empty() {
      let text = ["Nothing to sync yet.", "Paste a link to a Spotify playlist here to add it."];
      frame.render_widget(Paragraph::new(text.map(|line| Line::raw(line).dim()).to_vec()), list);
    }
    // keeps the selected one in view
    let above = (self.selected + 1).saturating_sub(usize::from(list.height));
    for (row, (at, playlist)) in list.rows().zip(self.playlists.iter().enumerate().skip(above)) {
      self.draw_playlist(frame, row, playlist, at == self.selected);
    }
    self.draw_detail(frame, detail);
  }

  fn draw_playlist(&self, frame: &mut Frame, row: Rect, playlist: &Playlist, selected: bool) {
    let filled = self.theme.filled(self.color());
    let (style, bar) = match selected {
      true => (filled, Style::new()),
      false => (Style::new(), self.theme.mark(self.color())),
    };
    frame.buffer_mut().set_style(row, style);
    // dimmed text on the accent would be hard to read
    let faint = if selected { Style::new() } else { Style::new().dim() };
    let status = match self.progress.playlists.get(&playlist.uri.to_string()) {
      None => Line::raw(""),
      Some(State { stage: Stage::Waiting, .. }) => Line::styled("waiting", faint),
      Some(State { stage: Stage::Failed(_), .. }) => Line::raw("not synced !"),
      Some(State { stage: Stage::Syncing, missing, started, .. }) => {
        const BAR: usize = 16;
        // a track that failed is tried again if it is on the playlist twice
        let done = started.saturating_sub(1).min(*missing);
        let full = (done * BAR).checked_div(*missing).unwrap_or(BAR);
        Line::from(vec![
          Span::styled("━".repeat(full), bar),
          Span::styled("─".repeat(BAR - full), faint),
          Span::raw(format!("  {done} of {missing} new")),
        ])
      }
      Some(State { stage: Stage::Synced, tracks, failed: 0, .. }) => Line::styled(format!("{tracks} tracks ✓"), faint),
      Some(State { stage: Stage::Synced, tracks, failed, .. }) => {
        Line::raw(format!("{} of {tracks} tracks !", tracks.saturating_sub(*failed)))
      }
    };
    let name = match &playlist.name {
      Some(name) => Span::raw(name.as_str()),
      None => Span::styled(playlist.to_string().replace("https://open.spotify.com/", ""), faint),
    };
    let mark = if selected { "› " } else { "  " };
    let [left, _, right, _] = Layout::horizontal([
      Constraint::Fill(1),
      Constraint::Length(2),
      Constraint::Length(status.width() as u16),
      Constraint::Length(1),
    ])
    .areas(row);
    frame.render_widget(Line::from(vec![Span::raw(mark), if selected { name.bold() } else { name }]), left);
    frame.render_widget(status, right);
  }

  /// Below the list: a question, or what is going on.
  fn draw_detail(&self, frame: &mut Frame, area: Rect) {
    let selected = self.playlists.get(self.selected);
    if self.input.is_some() {
      let [label, field] = Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
      frame.render_widget(Line::raw("Link to a Spotify playlist").dim(), label);
      return self.draw_input(frame, field);
    }
    let text = if self.removing {
      let name = selected.and_then(|playlist| playlist.name.as_deref()).unwrap_or("this playlist");
      vec![Line::raw(format!("Stop syncing {name}?")).bold(), Line::raw("Music keeps the playlist and its tracks.").dim()]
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
      let state = selected.and_then(|playlist| self.progress.playlists.get(&playlist.uri.to_string()));
      match state {
        Some(State { stage: Stage::Failed(error), .. }) => vec![Line::raw(error.as_str())],
        _ if self.progress.without_lyrics > 0 => {
          vec![Line::raw(format!("The lyrics of {} tracks could not be looked up.", self.progress.without_lyrics)).dim()]
        }
        _ => vec![],
      }
    };
    frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), area);
  }
}
