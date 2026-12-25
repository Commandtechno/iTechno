//! The setup, which opens by itself until it was finished or closed once. Every step can be skipped and come back to,
//! and what counts as done is looked up where possible, so quitting halfway loses nothing.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Paragraph, Widget, Wrap};
use ratatui_image::Image;

use super::{App, Message, page};
use crate::music::{self, Permission};
use crate::settings::Color;
use crate::{ipod, spotify};

#[derive(Clone, Copy, PartialEq)]
pub enum Step {
  Color,
  Spotify,
  Music,
  Library,
  Hourly,
  Ipod,
}

impl Step {
  const ALL: [Step; 6] = [Step::Color, Step::Spotify, Step::Music, Step::Library, Step::Hourly, Step::Ipod];

  fn name(self) -> &'static str {
    match self {
      Step::Color => "Color",
      Step::Spotify => "Spotify",
      Step::Music => "Music",
      Step::Library => "Library",
      Step::Hourly => "Hourly sync",
      Step::Ipod => "iPod",
    }
  }

  fn title(self) -> &'static str {
    match self {
      Step::Color => "Pick a color",
      Step::Spotify => "Log in to Spotify",
      Step::Music => "Let itechno use Music",
      Step::Library => "Pick something to sync",
      Step::Hourly => "Sync every hour",
      Step::Ipod => "Set up the iPod",
    }
  }
}

/// Where the list of steps goes, the title of the one that is open, and the rest of that.
fn areas(screen: Rect) -> [Rect; 3] {
  let [_, content] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(page(screen, 0)[2]);
  let [rail, _, content] =
    Layout::horizontal([Constraint::Length(17), Constraint::Length(3), Constraint::Min(30)]).areas(content);
  let [title, _, content] =
    Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(0)]).areas(content);
  [rail, title, content]
}

/// Whether nothing of the text is cut off there.
fn fits(text: &Paragraph, area: Rect) -> bool {
  // as if there was room for more below
  let more = Rect { y: area.bottom(), height: 40, ..area };
  let mut drawn = Buffer::empty(area.union(more));
  text.render(drawn.area, &mut drawn);
  !area.is_empty() && more.positions().all(|at| drawn[at].symbol() == " ")
}

impl App {
  /// Opens at the first step that is not done, or at the start if all are. After the first time, that leaves out what
  /// may well stay undone.
  pub fn open_setup(&mut self) {
    self.music = music::permission(false);
    let missing = |step: &Step| match step {
      Step::Hourly | Step::Ipod if self.settings.set_up => false,
      Step::Music if self.settings.set_up && self.music == Permission::Unknown => false,
      _ => !self.done(*step),
    };
    let step = Step::ALL.into_iter().find(missing).unwrap_or(Step::Color);
    self.go_to(step);
  }

  fn close_setup(&mut self) {
    self.leave_step();
    self.setup = None;
    self.change_settings(|settings| settings.set_up = true);
  }

  fn done(&self, step: Step) -> bool {
    match step {
      Step::Color => self.settings.color.is_some(),
      Step::Spotify => self.logged_in,
      Step::Music => self.music == Permission::Granted,
      Step::Library => !self.sources.is_empty(),
      Step::Hourly => self.job,
      Step::Ipod => self.settings.ipod,
    }
  }

  fn leave_step(&mut self) {
    self.input = None;
    self.offers.clear();
    self.warned = false;
    // stops showing up in Spotify's device picker
    if let Some(login) = self.login.take() {
      login.abort();
    }
  }

  fn go_to(&mut self, step: Step) {
    self.leave_step();
    self.setup = Some(step);
    match step {
      Step::Spotify if !self.logged_in => self.log_in(),
      Step::Music => self.music = music::permission(false),
      Step::Library => self.open_library(),
      Step::Ipod => self.ipod = ipod::connected(),
      _ => (),
    }
  }

  fn next_step(&mut self, step: Step) {
    match Step::ALL.get(step as usize + 1) {
      Some(next) => self.go_to(*next),
      None => self.close_setup(),
    }
  }

  fn log_in(&mut self) {
    let data = self.paths.data.clone();
    self.login = Some(self.spawn(async move { spotify::log_in(&data, || ()).await }, Message::LoginEnded));
  }

  pub fn setup_key(&mut self, key: KeyEvent) {
    let Some(step) = self.setup else { return };
    if step == Step::Library && self.offer_key(key) {
      return;
    }
    match (key.code, step) {
      (KeyCode::Esc, _) => self.close_setup(),
      (KeyCode::Tab, _) => self.next_step(step),
      (KeyCode::BackTab, _) => {
        if let Some(previous) = (step as usize).checked_sub(1) {
          self.go_to(Step::ALL[previous]);
        }
      }
      // names can have numbers in them
      (_, Step::Library) => self.library_key(key),
      (KeyCode::Enter, _) => self.setup_enter(step),
      (KeyCode::Char(number @ '1'..='6'), _) => self.go_to(Step::ALL[number as usize - '1' as usize]),
      (KeyCode::Char('q'), _) => self.quit = true,
      (KeyCode::Up | KeyCode::Left, Step::Color) => self.pick_color(-1),
      (KeyCode::Down | KeyCode::Right, Step::Color) => self.pick_color(1),
      (KeyCode::Char('t'), Step::Hourly) if self.job && !self.installing => self.uninstall_job(),
      (KeyCode::Char('f'), Step::Ipod) if self.warned => {
        if let Err(e) = ipod::open_finder() {
          self.fail(e.to_string());
        }
      }
      _ => (),
    }
  }

  fn pick_color(&mut self, by: isize) {
    let color = self.color().step(by);
    self.change_settings(|settings| settings.color = Some(color));
  }

  /// Does what the step is about, or moves on when that is done.
  fn setup_enter(&mut self, step: Step) {
    match step {
      Step::Color => {
        self.pick_color(0);
        self.next_step(step);
      }
      Step::Spotify if !self.logged_in => {
        if self.login.is_none() {
          self.log_in();
        }
      }
      Step::Music if self.asking => (),
      Step::Music if self.music == Permission::Denied => {
        if let Err(e) = music::open_permission_settings() {
          self.fail(e.to_string());
        }
      }
      Step::Music if self.music != Permission::Granted => {
        self.asking = true;
        let ask = async { tokio::task::spawn_blocking(music::ask_permission).await? };
        self.spawn(ask, Message::MusicAnswered);
      }
      Step::Hourly if !self.job => self.install_job(),
      Step::Ipod if !self.warned => self.warned = self.readable.get(),
      Step::Ipod => {
        self.change_settings(|settings| settings.ipod = true);
        self.next_step(step);
      }
      _ => self.next_step(step),
    }
  }

  fn enter_does(&self, step: Step) -> &'static str {
    match step {
      Step::Ipod if !self.warned && !self.readable.get() => "",
      Step::Ipod if !self.warned => "I have read this",
      Step::Ipod => "done",
      Step::Color => "continue",
      Step::Library => self.library_enter_does(),
      Step::Hourly if self.installing => "",
      _ if self.done(step) => "continue",
      Step::Spotify if self.login.is_some() => "",
      Step::Spotify => "try again",
      Step::Music if self.asking => "",
      Step::Music if self.music == Permission::Denied => "open System Settings",
      Step::Music => "ask macOS",
      Step::Hourly => "turn on",
    }
  }

  pub fn draw_setup(&self, step: Step, frame: &mut Frame) {
    let [rail, title, content] = areas(frame.area());
    let text = Paragraph::new(self.step_text(step)).wrap(Wrap { trim: false });
    let warning = step == Step::Ipod && !self.warned;
    self.readable.set(warning && fits(&text, content));
    let mut keys = vec![("enter", self.enter_does(step))];
    keys.retain(|(_, does)| !does.is_empty());
    match step {
      Step::Color => keys.insert(0, ("↑ ↓", "choose")),
      Step::Hourly if self.job && !self.installing => keys.push(("t", "turn off")),
      Step::Ipod if self.warned => keys.insert(0, ("f", "open Finder")),
      _ => (),
    }
    if step == Step::Library {
      keys = self.library_keys();
      keys.extend([("tab", if self.done(step) { "continue" } else { "skip" }), ("⇧tab", "back")]);
    } else if self.settings.set_up {
      keys.push(("1-6", "any step"));
    } else {
      if !self.done(step) {
        keys.push(("tab", "skip"));
      }
      if step != Step::Color {
        keys.push(("⇧tab", "back"));
      }
    }
    keys.push(("esc", "close"));
    let offer = self.offer_text();
    if let Some((_, answers)) = &offer {
      keys = answers.to_vec();
    }
    if step != Step::Library && offer.is_none() {
      keys.push(("q", "quit"));
    }
    let at = Line::raw(format!("{} of {}", step as usize + 1, Step::ALL.len())).dim();
    self.draw_page(frame, "Setup", at, &keys, 0);
    for (row, each) in rail.rows().zip(Step::ALL) {
      let mark = if self.done(each) { "✓" } else { "·" };
      let line = Line::raw(format!(" {} {mark} {}", each as usize + 1, each.name()));
      let (line, style) = match each == step {
        true => (line.bold(), self.theme.filled(self.color())),
        false => (line.dim(), Style::new()),
      };
      frame.buffer_mut().set_style(row, style);
      frame.render_widget(line, row);
    }
    // below the steps, which leave just enough room for it
    let under = Rect { x: rail.x, y: rail.y + 7, width: 18, height: 9 };
    if let Some((_, Some(cover))) = self.pictures.shown().filter(|_| step == Step::Library && rail.height >= 16) {
      frame.render_widget(Image::new(cover), under);
    }
    if warning && !self.readable.get() {
      let text = Paragraph::new("Make the window larger to read the iPod warning.").bold();
      return frame.render_widget(text.wrap(Wrap { trim: false }), title.union(content));
    }
    frame.render_widget(Line::raw(step.title()).bold(), title);
    match step {
      Step::Color => self.draw_colors(frame, content),
      Step::Library => self.draw_library(frame, content, content.width),
      _ => frame.render_widget(text, content),
    }
  }

  fn step_text(&self, step: Step) -> Text<'static> {
    let done = |text: &str| Line::raw(format!("✓ {text}")).bold();
    let busy = |text: &str| Line::raw(format!("{} {text}", self.spinner())).bold();
    let faint = |text: &'static str| Line::raw(text).dim();
    let gap = || Line::raw("");
    let lines = match step {
      Step::Spotify if self.logged_in => {
        vec![done("Logged in."), gap(), faint("The login is saved on this Mac and nowhere else.")]
      }
      Step::Spotify => vec![
        Line::raw(
          "Open Spotify on your phone or on this Mac, in the same network. Play something, tap the devices button, and \
           pick this one:",
        ),
        gap(),
        Line::styled(" iTechno ", self.theme.filled(self.color())),
        gap(),
        match self.login {
          Some(_) => busy("Waiting for you to pick it"),
          None => Line::raw("Not waiting any more.").bold(),
        },
        gap(),
        faint("Needs Spotify Premium. You only do this once."),
      ],
      Step::Music => vec![
        Line::raw("What you sync ends up in the Music app. macOS wants you to allow that."),
        gap(),
        match self.music {
          _ if self.asking => busy("Answer the question from macOS"),
          Permission::Granted => done("Allowed."),
          Permission::Denied => Line::raw(
            "It is turned off. In System Settings, under Privacy & Security, Automation, turn on Music for this \
             terminal.",
          )
          .bold(),
          Permission::NotAsked => Line::raw("macOS has not asked you yet.").bold(),
          Permission::Unknown => {
            Line::raw("macOS only tells while Music is open. This opens it in the background.").bold()
          }
        },
        gap(),
        faint("The hourly sync runs without a terminal, so macOS asks again the first time it runs."),
      ],
      Step::Hourly => vec![
        Line::raw("Your Mac can sync everything you added every hour in the background, also while this is closed."),
        gap(),
        match (self.installing, self.job) {
          (true, _) => busy("Turning it on"),
          (_, true) => done("On."),
          (_, false) => Line::raw("Off.").bold(),
        },
        gap(),
        faint("This is optional. You can always sync by hand, and come back here to turn it on or off."),
      ],
      Step::Ipod if !self.warned => vec![
        Line::raw("! The first sync erases the music on the iPod.").bold(),
        gap(),
        Line::raw(
          "If the iPod was never synced with the Music library of this Mac, Finder replaces all music on it. Songs that \
           are only on the iPod are gone after that.",
        ),
        gap(),
        Line::raw("itechno never starts that sync. Only you do, in Finder."),
      ],
      Step::Ipod => {
        let plugged_in = if self.ipod { "  ✓ connected" } else { "  · not connected" };
        vec![
          Line::from(vec![Span::raw("1  Plug the iPod into this Mac."), Span::raw(plugged_in).bold()]),
          gap(),
          Line::raw("2  In Finder, pick the iPod in the sidebar."),
          gap(),
          Line::raw("3  Open the Music tab and tick “Sync music onto …”."),
          Line::raw("   Then choose your playlists, artists and albums."),
          gap(),
          Line::raw("4  Click Apply. The first time, this erases its music."),
          gap(),
          faint("Your music shows up there after itechno has synced it."),
        ]
      }
      Step::Color | Step::Library => vec![],
    };
    Text::from(lines)
  }

  fn draw_colors(&self, frame: &mut Frame, area: Rect) {
    let [picture, _, names] =
      Layout::horizontal([Constraint::Length(12), Constraint::Length(5), Constraint::Length(20)]).areas(area);
    match self.pictures.shown() {
      Some((_, Some(nano))) => frame.render_widget(Image::new(nano), picture),
      // there in a moment
      None if self.pictures.real() => (),
      _ => frame.render_widget(self.nano(), picture),
    }
    let [_, names] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(names);
    for (row, color) in names.rows().zip(Color::ALL) {
      let chosen = color == self.color();
      let dot = Span::styled("●", Style::new().fg(self.theme.accent(color)));
      let name = Span::raw(format!("  {}", color.name()));
      let mark = Span::raw(if chosen { "› " } else { "  " });
      frame.render_widget(Line::from(vec![mark, dot, if chosen { name.bold() } else { name.dim() }]), row);
    }
  }

  /// An iPod nano in the chosen color. Characters are about twice as high as wide, so this is as slim as the real one.
  fn nano(&self) -> Text<'static> {
    // only the slate one is black around the screen
    let (bezel, button) = match self.color() {
      Color::Slate => ([0x12, 0x12, 0x14], [0x3a, 0x3a, 0x3e]),
      _ => ([0xf2, 0xf2, 0xf4], [0xc8, 0xc8, 0xcc]),
    };
    let [bezel, button] = [bezel, button].map(|rgb| self.theme.color(rgb));
    let edge = |text: &'static str| Span::styled(text, Style::new().fg(self.theme.accent(self.color())));
    let front = |text: &'static str| Span::styled(text, Style::new().fg(button).bg(bezel));
    let row = |inside: Vec<Span<'static>>| Line::from_iter([vec![edge("█")], inside, vec![edge("█")]].concat());
    let shown = |text: &'static str| {
      let text = Span::styled(text, self.theme.filled(self.color()));
      row(vec![front(" "), text, front(" ")])
    };
    let blank = || shown("        ");
    let icons = || shown("  ●  ●  ");
    Text::from(vec![
      Line::from(vec![edge("▟"), edge("▀▀▀▀▀▀▀▀▀▀").bg(bezel), edge("▙")]),
      blank(),
      icons(),
      blank(),
      icons(),
      blank(),
      icons(),
      blank(),
      row(vec![front("    ▄▄    ")]),
      row(vec![front("    ▀▀    ")]),
      Line::from(edge("▝▀▀▀▀▀▀▀▀▀▀▘")),
    ])
  }
}
