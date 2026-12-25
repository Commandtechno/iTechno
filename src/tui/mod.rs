//! The interface, which opens without arguments. It shows what the core reports, and has the core do everything.

mod home;
mod library;
mod offer;
mod pictures;
mod setup;
mod theme;

use std::cell::Cell;
use std::collections::VecDeque;
use std::io::stdout;
use std::time::Duration;

use futures_util::StreamExt;
use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::event::{
  DisableBracketedPaste, EnableBracketedPaste, Event as Input, EventStream, KeyCode, KeyEvent, KeyModifiers,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{Clear, ClearType};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};
use ratatui_image::protocol::Protocol;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::library::Library;
use crate::link::{Kind, Link};
use crate::music::Permission;
use crate::paths::Paths;
use crate::settings::{Color, Settings};
use crate::sources::Source;
use crate::{Res, ipod, job, music, settings, sources, spotify, sync};
use home::Progress;
use library::Browser;
use offer::Offer;
use pictures::{Picture, Pictures};
use setup::Step;
use theme::Theme;

pub async fn start(paths: Paths) -> Res<()> {
  let (sender, receiver) = unbounded_channel();
  let mut app = App::new(paths, Theme::detect(), sender);
  let mut terminal = open()?;
  app.pictures = Pictures::detect(&app.theme);
  // some terminals print the questions that they do not know
  execute!(stdout(), Clear(ClearType::All))?;
  app.refresh();
  let result = app.run(&mut terminal, receiver).await;
  close();
  result
}

fn open() -> Res<DefaultTerminal> {
  let terminal = ratatui::try_init().inspect_err(|_| close())?;
  // work in the background can panic too, and the interface would go on drawing over the message
  let report = std::panic::take_hook();
  std::panic::set_hook(Box::new(move |panic| {
    close();
    report(panic);
    std::process::exit(101);
  }));
  execute!(stdout(), EnableBracketedPaste)?;
  Ok(terminal)
}

fn close() {
  pictures::forget();
  let _ = execute!(stdout(), DisableBracketedPaste, Show);
  ratatui::restore();
}

/// What work in the background tells the interface.
enum Message {
  Sync(sync::Event),
  SyncEnded(Result<(), String>),
  LookedUp(Result<(), String>),
  Sized(usize, Result<(String, usize), String>),
  LibraryLoaded(Result<(spotify::Session, Library), String>),
  /// What a closer look found, and whether that was to have the cover.
  LibraryDetails(Link, Option<spotify::Details>, bool),
  PictureLoaded(Result<(Picture, Option<Protocol>), String>),
  LoginEnded(Result<(), String>),
  JobInstalled(Result<(), String>),
  MusicAnswered(Result<Permission, String>),
}

struct App {
  paths: Paths,
  theme: Theme,
  settings: Settings,
  /// The step that the setup is at, while it is open.
  setup: Option<Step>,
  /// What is on the list.
  sources: Vec<Source>,
  selected: usize,
  /// What is typed while the library is open: links, or what to look for in it.
  input: Option<String>,
  browser: Browser,
  /// Artists that may be added, if the user wants that much music.
  offers: VecDeque<Offer>,
  /// How many there have been.
  offered: usize,
  /// Whether what is selected is about to be removed.
  removing: bool,
  /// The outcome of the last thing that was done, and whether it is bad news.
  notice: Option<(String, bool)>,
  progress: Progress,
  pictures: Pictures,
  /// Whether anything on the list has a cover.
  covers: bool,
  /// Looks up names and covers.
  lookup: Option<JoinHandle<()>>,
  /// What was just added and is part of that.
  added: Vec<Link>,
  logged_in: bool,
  login: Option<JoinHandle<()>>,
  job: bool,
  installing: bool,
  music: Permission,
  asking: bool,
  ipod: bool,
  /// Whether the user has read what Finder does to an iPod's music.
  warned: bool,
  /// Whether all of that was on the screen when it was last drawn.
  readable: Cell<bool>,
  /// Counts up for things that move.
  clock: usize,
  quit: bool,
  sender: UnboundedSender<Message>,
}

/// The parts of every screen from top to bottom: header, gap, content, notice, gap and footer. They are of one size, so
/// that nothing jumps when going from one to another, but grow to `rows` if there is room.
fn page(screen: Rect, rows: u16) -> [Rect; 6] {
  let [width, height] = [(screen.width, 76), (screen.height, rows.max(24))]
    .map(|(there, wanted)| Constraint::Length(wanted.min(there.saturating_sub(2))));
  Layout::vertical([
    Constraint::Length(1),
    Constraint::Length(1),
    Constraint::Min(0),
    Constraint::Length(2),
    Constraint::Length(1),
    Constraint::Length(2),
  ])
  .areas(screen.centered(width, height))
}

impl App {
  fn new(paths: Paths, theme: Theme, sender: UnboundedSender<Message>) -> App {
    let settings = settings::load(&paths.data);
    let mut app = App {
      theme,
      settings,
      setup: None,
      sources: Vec::new(),
      selected: 0,
      input: None,
      browser: Browser::default(),
      offers: VecDeque::new(),
      offered: 0,
      removing: false,
      notice: None,
      progress: Progress::default(),
      pictures: Pictures::none(),
      covers: false,
      lookup: None,
      added: Vec::new(),
      logged_in: spotify::has_login(&paths.data).unwrap_or(false),
      login: None,
      job: false,
      installing: false,
      music: Permission::Unknown,
      asking: false,
      ipod: false,
      warned: false,
      readable: Cell::new(false),
      clock: 0,
      quit: false,
      sender,
      paths,
    };
    app.refresh();
    if !settings.set_up {
      app.open_setup();
    }
    app
  }

  async fn run(&mut self, terminal: &mut DefaultTerminal, mut messages: UnboundedReceiver<Message>) -> Res<()> {
    let mut inputs = EventStream::new();
    let mut frames = tokio::time::interval(Duration::from_millis(100));
    let mut seconds = tokio::time::interval(Duration::from_secs(1));
    // whatever was added elsewhere, which can wait if it does not work now
    self.look_up(None);
    while !self.quit {
      self.load_picture();
      terminal.draw(|frame| self.draw(frame))?;
      tokio::select! {
        input = inputs.next() => match input {
          Some(input) => self.input(input?),
          None => break,
        },
        Some(message) = messages.recv() => self.message(message),
        _ = frames.tick(), if self.moving() => self.clock += 1,
        _ = seconds.tick() => self.refresh(),
      }
    }
    Ok(())
  }

  fn moving(&self) -> bool {
    let loading = self.browser.loading && self.input.is_some();
    self.progress.running
      || self.login.is_some()
      || self.installing
      || self.asking
      || loading
      || !self.offers.is_empty()
  }

  /// Rereads what can change outside of the interface: the commands and the hourly job work on the same things.
  fn refresh(&mut self) {
    match sources::load(&self.paths.data) {
      Ok(sources) => self.sources = sources,
      Err(e) => self.fail(e.to_string()),
    }
    self.selected = self.selected.min(self.sources.len().saturating_sub(1));
    let has_cover = |source: &Source| sources::cover(&self.paths.data, &source.link).is_some();
    self.covers = self.sources.iter().any(has_cover);
    self.job = job::installed(&self.paths);
    match self.setup {
      Some(Step::Ipod) => self.ipod = ipod::connected(),
      Some(Step::Music) if !self.asking => match music::permission(false) {
        Permission::Unknown => (),
        known => self.music = known,
      },
      _ => (),
    }
  }

  fn input(&mut self, input: Input) {
    match input {
      Input::Key(key) if key.is_press() => {
        self.notice = None;
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
          self.quit = true;
        } else if self.setup.is_some() {
          self.setup_key(key);
        } else {
          self.home_key(key);
        }
      }
      Input::Paste(text) => {
        self.notice = None;
        // next to the library, the main screen takes links directly
        match &mut self.input {
          Some(typed) => {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            // a link goes next to other links, and takes the place of anything else
            if library::is_link(&text) {
              if typed.split_whitespace().any(|word| Link::parse(word).is_err()) {
                typed.clear();
              }
              if !typed.is_empty() {
                typed.push(' ');
              }
            }
            typed.push_str(&text);
            self.browser.select_first();
          }
          None if self.setup.is_none() => self.add(&text),
          None => (),
        }
      }
      _ => (),
    }
  }

  /// Edits what is being typed.
  fn type_key(&mut self, key: KeyEvent) {
    let Some(links) = &mut self.input else { return };
    match key.code {
      KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => links.clear(),
      KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => links.push(c),
      KeyCode::Backspace => _ = links.pop(),
      _ => (),
    }
  }

  fn message(&mut self, message: Message) {
    match message {
      Message::Sync(event) => self.progress.update(event),
      Message::SyncEnded(result) => {
        self.progress.end();
        self.refresh();
        let good = match (self.progress.postponed(), self.progress.failed()) {
          (true, _) => "Synced, except for what waits for the next sync.",
          (_, true) => "Synced, except for what Spotify does not have.",
          _ => "Music is up to date.",
        };
        self.tell(result, good);
      }
      Message::LookedUp(result) => {
        self.refresh();
        if let Err(e) = result {
          self.fail(format!("Could not look this up on Spotify: {e}"));
        }
      }
      Message::Sized(id, size) => self.sized(id, size),
      Message::LibraryLoaded(result) => self.library_loaded(result),
      Message::LibraryDetails(link, details, with_cover) => self.looked_closer(link, details, with_cover),
      Message::PictureLoaded(Ok((picture, protocol))) => self.pictures.loaded(picture, protocol),
      Message::PictureLoaded(Err(e)) => self.fail(e),
      Message::LoginEnded(result) => {
        self.login = None;
        self.logged_in = result.is_ok();
        if let Err(e) = result {
          self.fail(e);
        }
      }
      Message::JobInstalled(result) => {
        self.installing = false;
        self.refresh();
        let result = result.map_err(|e| format!("Could not turn it on: {e}"));
        self.tell(result, "On. It syncs right away, and then every hour.");
      }
      Message::MusicAnswered(result) => {
        self.asking = false;
        match result {
          Ok(permission) => self.music = permission,
          Err(e) => self.fail(e),
        }
      }
    }
  }

  fn tell(&mut self, result: Result<(), String>, good: &str) {
    match result {
      Ok(()) => self.notice = Some((good.to_owned(), false)),
      Err(e) => self.fail(e),
    }
  }

  fn fail(&mut self, error: String) {
    self.notice = Some((error, true));
  }

  /// Does work of the core in the background, which ends with a message.
  fn spawn<T: 'static>(
    &self,
    work: impl Future<Output = Res<T>> + Send + 'static,
    message: impl FnOnce(Result<T, String>) -> Message + Send + 'static,
  ) -> JoinHandle<()> {
    let sender = self.sender.clone();
    tokio::spawn(async move {
      let _ = sender.send(message(work.await.map_err(|e| e.to_string())));
    })
  }

  fn add(&mut self, links: &str) {
    let links = match links.split_whitespace().map(Link::parse).collect::<Res<Vec<_>>>() {
      Ok(links) => links,
      Err(e) => return self.fail(e.to_string()),
    };
    if let Some(input) = &mut self.input {
      input.clear();
    }
    for link in links {
      let known = self.sources.iter().any(|source| source.link == link);
      if link.kind == Kind::Artist && !known {
        self.offer(link);
      } else {
        let added = sources::add(&self.paths.data, &link).map(|_| ());
        self.added(&link, added);
        if known {
          self.notice = Some(("Already on the list.".into(), false));
        }
      }
    }
  }

  /// Shows what was just put on the list.
  fn added(&mut self, link: &Link, result: Res<()>) {
    self.refresh();
    if let Err(e) = result {
      return self.fail(e.to_string());
    }
    self.selected = self.sources.iter().position(|source| source.link == *link).unwrap_or(self.selected);
    if self.input.is_some() {
      let name = self.sources.get(self.selected).and_then(|source| source.name.as_deref()).unwrap_or("it");
      self.notice = Some((format!("Added {name} to what is synced."), false));
    }
    self.look_up(Some(link));
  }

  /// Looks up names and covers if some are missing, and says so if that fails for what was just added.
  fn look_up(&mut self, added: Option<&Link>) {
    let is_new = |source: &Source| sync::is_new(&self.paths.data, source);
    // a sync does this itself
    if !self.logged_in || self.progress.running || !self.sources.iter().any(is_new) {
      return;
    }
    // this starts over with what the last one did not get to
    if self.lookup.as_ref().is_none_or(JoinHandle::is_finished) {
      self.added.clear();
    }
    self.added.extend(added.cloned());
    let (data, added, last) = (self.paths.data.clone(), self.added.clone(), self.end_lookup());
    let look_up = async move {
      last.await;
      let result = sync::look_up(&data, &added).await;
      if added.is_empty() { Ok(()) } else { result }
    };
    self.lookup = Some(self.spawn(look_up, Message::LookedUp));
  }

  /// Stops looking up names and covers, which holds off every sync. The next lookup or sync does what is left.
  fn end_lookup(&mut self) -> impl Future<Output = ()> + use<> {
    let lookup = self.lookup.take();
    async {
      if let Some(lookup) = lookup {
        lookup.abort();
        let _ = lookup.await;
      }
    }
  }

  /// Loads the picture that belongs on the screen now, if it is another one than before.
  fn load_picture(&mut self) {
    let wanted = match self.setup {
      None | Some(Step::Library) if self.input.is_some() => {
        self.look_closer();
        self.library_cover()
      }
      None => self.cover(),
      Some(Step::Color) if self.pictures.real() => Some(Picture::Nano(self.color())),
      Some(_) => None,
    };
    if let Some(load) = self.pictures.want(wanted) {
      self.spawn(async { Ok(tokio::task::spawn_blocking(load).await?) }, Message::PictureLoaded);
    }
  }

  fn sync(&mut self) {
    if self.progress.running {
      return;
    }
    if self.sources.is_empty() {
      return self.fail("Add something first.".into());
    }
    if !self.logged_in {
      return self.fail("Log in to Spotify first: press g for the setup.".into());
    }
    let links: Vec<Link> = self.sources.iter().map(|source| source.link.clone()).collect();
    self.progress = Progress::start(&links);
    let (data, sender, lookup) = (self.paths.data.clone(), self.sender.clone(), self.end_lookup());
    let report = move |event| _ = sender.send(Message::Sync(event));
    let sync = async move {
      lookup.await;
      sync::sync(&links, &data, &report).await
    };
    self.spawn(sync, Message::SyncEnded);
  }

  fn install_job(&mut self) {
    if self.installing {
      return;
    }
    if !self.logged_in {
      return self.fail("Log in to Spotify first: the hourly sync cannot ask for it.".into());
    }
    self.installing = true;
    let (paths, lookup) = (self.paths.clone(), self.end_lookup());
    let install = async move {
      // the job syncs as soon as it is there
      lookup.await;
      spotify::connect(&paths.data).await?;
      job::install(&paths)
    };
    self.spawn(install, Message::JobInstalled);
  }

  fn uninstall_job(&mut self) {
    let result = job::uninstall(&self.paths).map_err(|e| format!("Could not turn it off: {e}"));
    self.refresh();
    self.tell(result, "Off. What you added stays, for you to sync by hand.");
  }

  fn color(&self) -> Color {
    self.settings.color.unwrap_or(Color::Blue)
  }

  fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) {
    change(&mut self.settings);
    if let Err(e) = settings::save(&self.paths.data, &self.settings) {
      self.fail(format!("Could not save the settings: {e}"));
    }
  }

  fn draw(&self, frame: &mut Frame) {
    match self.setup {
      Some(step) => self.draw_setup(step, frame),
      None => self.draw_home(frame),
    }
  }

  /// Draws what all screens have, and returns the area for the rest.
  fn draw_page(&self, frame: &mut Frame, title: &str, status: Line, keys: &[(&str, &str)], rows: u16) -> Rect {
    let [header, _, content, notice, _, footer] = page(frame.area(), rows);
    let [header, right] =
      Layout::horizontal([Constraint::Min(0), Constraint::Length(status.width() as u16)]).areas(header);
    let name = Span::styled(" itechno ", self.theme.filled(self.color()).bold());
    frame.render_widget(Line::from(vec![name, Span::raw("  "), Span::raw(title.to_owned()).dim()]), header);
    frame.render_widget(status, right);
    if let Some((text, bad)) = &self.notice {
      let mark = if *bad { "! " } else { "✓ " };
      let text = Line::from(vec![Span::raw(mark).bold(), Span::raw(text.as_str())]);
      frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), notice);
    }
    // a key and what it does stay together
    let mut lines = vec![Line::default()];
    for (key, does) in keys {
      let key = Line::from(vec![Span::raw(*key).bold(), Span::raw(format!(" {does}   ")).dim()]);
      if lines.last().is_some_and(|line| line.width() + key.width() > usize::from(footer.width) + 3) {
        lines.push(Line::default());
      }
      lines.last_mut().into_iter().for_each(|line| line.spans.extend(key.spans.clone()));
    }
    frame.render_widget(Paragraph::new(lines), footer);
    content
  }

  /// The field for links and names, with the terminal's cursor in it.
  fn draw_input(&self, frame: &mut Frame, area: Rect, hint: &str) {
    let links = self.input.as_deref().unwrap_or_default();
    let room = usize::from(area.width).saturating_sub(4);
    // links are ASCII, but names can be wider
    let mut hidden = 0;
    while Span::raw(links.chars().skip(hidden).collect::<String>()).width() > room {
      hidden += 1;
    }
    let shown: String = links.chars().skip(hidden).collect();
    let mark = Span::styled("▌ ", self.theme.mark(self.color()));
    let text = match shown.is_empty() {
      true => Span::raw(hint).dim(),
      false => Span::raw(shown.clone()),
    };
    frame.render_widget(Line::from(vec![mark, text]), area);
    frame.set_cursor_position((area.x + 2 + Span::raw(shown).width() as u16, area.y));
  }

  fn spinner(&self) -> &'static str {
    ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"][self.clock % 10]
  }
}

#[cfg(test)]
mod tests {
  use std::path::Path;
  use std::sync::Arc;

  use ratatui::Terminal;
  use ratatui::backend::TestBackend;

  use super::*;
  use crate::test_folder;

  const LINKS: &str =
    "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M spotify:playlist:37i9dQZF1DX0XUsuxWHRQd";

  /// The interface on an empty home folder, or one where the setup is done. Nothing here may sync, log in, install the
  /// job or ask for permission: those are real.
  fn app(home: &Path, set_up: bool) -> App {
    let paths = Paths::new(home);
    std::fs::create_dir_all(&paths.data).unwrap();
    if set_up {
      let settings = Settings { color: Some(Color::Purple), ipod: true, set_up, ..Settings::default() };
      settings::save(&paths.data, &settings).unwrap();
    }
    App::new(paths, Theme::detect(), unbounded_channel().0)
  }

  fn press(app: &mut App, key: KeyCode) {
    app.input(Input::Key(key.into()));
  }

  fn screen(app: &App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    terminal.backend().to_string()
  }

  #[test]
  fn adds_and_removes_playlists() {
    let home = test_folder("adds_and_removes_playlists");
    let mut app = app(&home, true);
    assert!(screen(&app, 80, 24).contains("Nothing to sync yet."));
    app.input(Input::Paste("nonsense".into()));
    assert!(screen(&app, 80, 24).contains("! Not a link that can be synced: nonsense"));
    app.input(Input::Paste(LINKS.replace(' ', "\n")));
    assert_eq!((app.sources.len(), app.selected), (2, 1));
    // typed, with a mistake that stays to be corrected
    press(&mut app, KeyCode::Char('a'));
    "spotify:playlist:x".chars().for_each(|c| press(&mut app, KeyCode::Char(c)));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.input.as_deref(), Some("spotify:playlist:x"));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.sources.len(), 2);
    press(&mut app, KeyCode::Char('x'));
    assert!(screen(&app, 80, 24).contains("Stop syncing this?"));
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(sources::load(&Paths::new(&home).data).unwrap().len(), 1);
    // the command line works on the same list
    sources::remove(&app.paths.data, &app.sources[0].link).unwrap();
    app.refresh();
    assert!(app.sources.is_empty());
  }

  #[tokio::test]
  async fn asks_before_adding_an_artist() {
    let mut app = app(&test_folder("asks_before_adding_an_artist"), true);
    let link = Link::parse("spotify:artist:37i9dQZF1DXcBWIGoYBM5M").unwrap();
    app.input(Input::Paste(link.to_string()));
    assert!(screen(&app, 80, 24).contains("! Log in to Spotify first"));
    // the login that is not there makes the real answer an error, which has nobody to go to here
    app.logged_in = true;
    let offer = |app: &mut App, size: Result<(String, usize), String>| {
      app.input(Input::Paste(link.to_string()));
      assert!(screen(app, 80, 24).contains("Counting the tracks of this artist"));
      app.message(Message::Sized(app.offered, size));
    };
    offer(&mut app, Err("no".into()));
    offer(&mut app, Ok(("Someone".into(), 274)));
    assert!(app.sources.is_empty());
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("Add Someone, with 274 tracks?") && shown.contains("can take 3 hours"), "{shown}");
    // typing on does neither
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('n'));
    assert!(app.sources.is_empty() && app.offers.is_empty());
    app.input(Input::Paste(link.to_string()));
    press(&mut app, KeyCode::Esc);
    let cancelled = app.offered;
    app.message(Message::Sized(cancelled, Ok(("Someone".into(), 274))));
    assert!(app.offers.is_empty(), "it was cancelled");
    // the same one twice is one question
    app.input(Input::Paste(format!("{link} {}", link.url())));
    assert_eq!(app.offers.len(), 1);
    app.message(Message::Sized(cancelled, Err("no".into())));
    app.message(Message::Sized(cancelled, Ok(("Someone".into(), 274))));
    assert!(screen(&app, 80, 24).contains("Counting the tracks of this artist"));
    app.message(Message::Sized(app.offered, Ok(("Someone".into(), 274))));
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(app.sources[0].name.as_deref(), Some("Someone"));
    assert!(screen(&app, 80, 24).contains("› Someone  artist"));
  }

  /// With the made-up library, as if it had been loaded.
  fn library_app(test: &str) -> App {
    let mut app = app(&test_folder(test), true);
    press(&mut app, KeyCode::Char('a'));
    app.logged_in = true;
    app.show_library(crate::library::tests::sample());
    // adding would look up the cover
    app.progress.running = true;
    app
  }

  #[test]
  fn picks_from_the_library() {
    let mut app = library_app("picks_from_the_library");
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("› sunday kitchen  Robin") && shown.contains("Recents"), "{shown}");
    assert!(shown.contains("Playlist by Robin") && !shown.contains("12 tracks"), "{shown}");
    let link = Link::parse("spotify:playlist:37i9dQZF1DXcBWIGoYBM51").unwrap();
    app.looked_closer(link, Some(spotify::Details { tracks: Some(12), cover: None }), false);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.sources[0].name.as_deref(), Some("sunday kitchen"));
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("pinned  ✓") && shown.contains("enter remove"), "{shown}");
    assert!(shown.contains("✓ Added sunday kitchen") && shown.contains("Playlist by Robin, 12 tracks"), "{shown}");
    press(&mut app, KeyCode::Enter);
    assert!(app.sources.is_empty() && app.input.is_some());
    // letters and numbers go into the field, also those that do something on the main screen
    "tide 5".chars().for_each(|c| press(&mut app, KeyCode::Char(c)));
    assert!(screen(&app, 80, 24).contains("Nothing like this in your library."));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Enter);
    assert_eq!(
      app.sources.iter().map(|source| source.name.as_deref()).collect::<Vec<_>>(),
      [Some("Slow Tide – The Paper Lanterns")]
    );
    press(&mut app, KeyCode::Esc);
    assert!(screen(&app, 80, 24).contains("Your music"));
  }

  #[test]
  fn narrows_and_sorts_the_library() {
    let mut app = library_app("narrows_and_sorts_the_library");
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("› Another Harbor") && !shown.contains("sunday kitchen"), "{shown}");
    let order = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
    app.input(Input::Key(order));
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("› Slow Tide") && shown.contains("Recently added"), "{shown}");
    assert_eq!(settings::load(&app.paths.data).order, crate::library::Order::Added);
    // without an answer about what was played, there is no order that claims to go by it
    app.settings.order = crate::library::Order::Recents;
    app.show_library(Library { has_recents: false, ..crate::library::tests::sample() });
    for _ in 0..4 {
      let shown = screen(&app, 80, 24);
      assert!(!shown.contains("Recents"), "{shown}");
      app.input(Input::Key(order));
    }
  }

  #[test]
  fn has_podcasts() {
    let mut app = library_app("has_podcasts");
    let mut library = crate::library::tests::sample();
    let link = Link::parse("spotify:show:37i9dQZF1DXcBWIGoYBM5M").unwrap();
    (library.entries[0].link, library.entries[0].name) = (link.clone(), "Tide Tables".into());
    library.entries[7].link = Link::parse("spotify:episode:37i9dQZF1DXcBWIGoYBM5M").unwrap();
    app.show_library(library);
    // as many as the list of all has, which is without the episode
    assert!(screen(&app, 80, 24).contains("7 in your library"));
    press(&mut app, KeyCode::Left);
    app.looked_closer(link, Some(spotify::Details { tracks: Some(5), cover: None }), false);
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("Artists  Podcasts") && shown.contains("› Tide Tables  Robin"), "{shown}");
    assert!(shown.contains("Podcast by Robin, its newest 5 episodes"), "{shown}");
    // next to a cover too, with the longest name for the order
    app.pictures = pictures::tests::blocks();
    app.settings.order = crate::library::Order::Added;
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("Artists  Podcasts") && shown.contains("Recently added"), "{shown}");
    app.settings.order = crate::library::Order::Recents;
    // too narrow for all kinds, but not for this one
    let shown = screen(&app, 50, 24);
    assert!(shown.contains("Podcasts  ") && shown.contains("Recents") && !shown.contains("Artists"), "{shown}");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert!(screen(&app, 80, 24).contains("› Tide Tables  podcast"));
    press(&mut app, KeyCode::Char('x'));
    assert!(screen(&app, 80, 24).contains("Music keeps the playlist and its episodes."));
  }

  #[test]
  fn takes_links_in_the_library() {
    let mut app = library_app("takes_links_in_the_library");
    app.input(Input::Paste(LINKS.into()));
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("enter add") && !shown.contains("sunday kitchen"), "{shown}");
    press(&mut app, KeyCode::Enter);
    assert_eq!((app.sources.len(), app.input.as_deref()), (2, Some("")));
    assert!(screen(&app, 80, 24).contains("sunday kitchen"));
  }

  #[test]
  fn a_pasted_link_replaces_what_was_looked_for() {
    let mut app = library_app("a_pasted_link_replaces_what_was_looked_for");
    let [one, two] = LINKS.split_once(' ').map(|(one, two)| [one, two]).unwrap();
    "road trip".chars().for_each(|c| press(&mut app, KeyCode::Char(c)));
    app.input(Input::Paste(one.into()));
    assert_eq!(app.input.as_deref(), Some(one));
    // another one goes next to it
    app.input(Input::Paste(format!("{two}\n")));
    press(&mut app, KeyCode::Enter);
    assert_eq!((app.sources.len(), app.input.as_deref()), (2, Some("")));
    // one that does not work makes way too
    app.input(Input::Paste("https://spotify.link/abcdef".into()));
    press(&mut app, KeyCode::Enter);
    assert!(screen(&app, 80, 24).contains("Short links"));
    app.input(Input::Paste(one.into()));
    press(&mut app, KeyCode::Enter);
    assert!(screen(&app, 80, 24).contains("Already on the list."));
    // and what is no link only adds to what is there
    app.input(Input::Paste("sunday".into()));
    app.input(Input::Paste(" kitchen".into()));
    assert_eq!(app.input.as_deref(), Some("sundaykitchen"));
  }

  #[tokio::test]
  async fn a_refresh_drops_what_may_have_changed() {
    let mut app = library_app("a_refresh_drops_what_may_have_changed");
    app.pictures = pictures::tests::blocks();
    let link = Link::parse("spotify:playlist:37i9dQZF1DXcBWIGoYBM51").unwrap();
    let details = |tracks| Some(spotify::Details { tracks: Some(tracks), cover: Some(vec![1]) });
    // loads it again, with a cover that is made from this
    let load = |app: &mut App, from: Option<&str>| {
      let mut library = crate::library::tests::sample();
      let at = library.entries.iter().position(|entry| entry.link == link).unwrap();
      library.entries[at].cover = from.map(|url| spotify::Cover::Picture(url.into()));
      // not connected, and nothing here waits for an answer
      let session = spotify::Session::new(librespot_core::SessionConfig::default(), None);
      app.message(Message::LibraryLoaded(Ok((session, library))));
    };
    let shown = |app: &App| {
      let screen = screen(app, 80, 24);
      let tracks = [12, 13].into_iter().find(|tracks| screen.contains(&format!("Playlist by Robin, {tracks} tracks")));
      (tracks, app.library_cover().is_some())
    };
    load(&mut app, Some("one"));
    app.look_closer();
    app.message(Message::LibraryDetails(link.clone(), details(12), true));
    assert_eq!(shown(&app), (Some(12), true));
    // the cover is the same, and how many tracks there are now is not known
    load(&mut app, Some("one"));
    assert_eq!(shown(&app), (None, true));
    load(&mut app, Some("two"));
    assert_eq!(shown(&app), (None, false));
    // without a picture of its own, nothing says whether it is the same
    load(&mut app, None);
    app.look_closer();
    app.message(Message::LibraryDetails(link.clone(), details(12), true));
    assert_eq!(shown(&app), (Some(12), true));
    load(&mut app, None);
    assert_eq!(shown(&app), (None, false));
    // an answer from before does not count, and the next one does
    app.look_closer();
    load(&mut app, None);
    app.message(Message::LibraryDetails(link.clone(), details(12), true));
    assert_eq!(shown(&app), (None, false));
    app.look_closer();
    app.message(Message::LibraryDetails(link.clone(), details(13), true));
    assert_eq!(shown(&app), (Some(13), true));
  }

  #[test]
  fn says_why_there_is_no_library() {
    let mut app = app(&test_folder("says_why_there_is_no_library"), true);
    press(&mut app, KeyCode::Char('a'));
    assert!(screen(&app, 80, 24).contains("Not logged in to Spotify."));
    app.logged_in = true;
    app.browser.loading = true;
    assert!(screen(&app, 80, 24).contains("Loading your Spotify library"));
    app.library_loaded(Err("no network".into()));
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("no network") && shown.contains("enter try again"), "{shown}");
    app.show_library(Library { missing: vec!["albums", "what is pinned"], ..crate::library::tests::sample() });
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("sunday kitchen") && shown.contains("from Spotify: albums, what is pinned."), "{shown}");
    app.show_library(Library { entries: Vec::new(), ..crate::library::tests::sample() });
    assert!(screen(&app, 80, 24).contains("Your Spotify library is empty."));
    // what was there stays when loading it again fails
    app.show_library(crate::library::tests::sample());
    app.library_loaded(Err("no network".into()));
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("sunday kitchen") && shown.contains("! This is not up to date"), "{shown}");
  }

  #[test]
  fn shows_progress() {
    let mut app = app(&test_folder("shows_progress"), true);
    app.input(Input::Paste(LINKS.into()));
    let links: Vec<Link> = app.sources.iter().map(|source| source.link.clone()).collect();
    let [one, two] = [&links[0], &links[1]].map(Link::clone);
    app.progress = Progress::start(&links);
    let started = sync::Event::Started { link: one.clone(), name: "One".into(), tracks: 9, missing: 4 };
    app.message(Message::Sync(started));
    for title in ["First", "Second"] {
      app.message(Message::Sync(sync::Event::Track { artist: "Someone".into(), title: title.into() }));
    }
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("━━━━────────────  1 of 4 new") && shown.contains("waiting"), "{shown}");
    assert!(shown.contains("Second – Someone"), "{shown}");
    // one without a cover does not show that of the last one
    app.message(Message::Sync(sync::Event::Artwork { jpeg: Some(vec![1]) }));
    assert!(app.cover().is_some());
    app.message(Message::Sync(sync::Event::Artwork { jpeg: None }));
    assert!(app.cover().is_none());
    app.message(Message::Sync(sync::Event::TrackFailed { uri: "spotify:track:x".into(), error: "no".into() }));
    app.message(Message::Sync(sync::Event::Synced { link: one }));
    app.message(Message::Sync(sync::Event::Postponed { link: two.clone() }));
    app.message(Message::SyncEnded(Ok(())));
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("next sync") && shown.contains("except for what waits for the next sync"), "{shown}");
    app.message(Message::Sync(sync::Event::Failed { link: two, error: "Spotify does not have it".into() }));
    app.message(Message::SyncEnded(Ok(())));
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("Synced, except for what Spotify does not have."), "{shown}");
    app.message(Message::SyncEnded(Err("2 failed, the next sync tries again".into())));
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("8 of 9 tracks !") && shown.contains("not synced !"), "{shown}");
    assert!(shown.contains("Spotify does not have it") && shown.contains("! 2 failed"), "{shown}");
  }

  #[test]
  fn shows_covers_where_there_is_room() {
    let mut app = app(&test_folder("shows_covers_where_there_is_room"), true);
    app.pictures = pictures::tests::blocks();
    app.input(Input::Paste(LINKS.into()));
    let blocks = |app: &App, width, height| screen(app, width, height).matches(['▀', '▄']).count();
    let (data, link) = (app.paths.data.clone(), app.sources[1].link.clone());
    let file = sources::cover_file(&data, &link, &"cover").unwrap();
    sources::set_cover(&data, &link, &file, &pictures::tests::png(0)).unwrap();
    app.refresh();
    let (picture, protocol) = app.pictures.want(app.cover()).unwrap()();
    app.message(Message::PictureLoaded(Ok((picture, protocol))));
    let sizes = [(80, 24), (72, 24), (60, 24), (80, 12), (1, 1)];
    assert_eq!(sizes.map(|(width, height)| blocks(&app, width, height)), [18 * 9, 18 * 9, 0, 0, 0]);
    // the first playlist has none
    press(&mut app, KeyCode::Up);
    assert!(app.pictures.want(app.cover()).is_none());
    assert_eq!(blocks(&app, 80, 24), 0);
  }

  #[tokio::test]
  async fn a_lookup_makes_way_for_a_sync() {
    let mut app = app(&test_folder("a_lookup_makes_way_for_a_sync"), true);
    // stands for the lock that a sync needs
    let lock = Arc::new(());
    let held = lock.clone();
    app.lookup = Some(tokio::spawn(async move {
      std::future::pending::<()>().await;
      drop(held);
    }));
    app.end_lookup().await;
    assert_eq!(Arc::strong_count(&lock), 1);
  }

  #[tokio::test]
  async fn reports_only_on_what_was_just_added() {
    let mut app = app(&test_folder("reports_only_on_what_was_just_added"), true);
    let links = ["M", "N", "P"].map(|end| Link::parse(&format!("spotify:album:37i9dQZF1DXcBWIGoYBM5{end}")).unwrap());
    links.iter().for_each(|link| _ = sources::add(&app.paths.data, link).unwrap());
    app.refresh();
    app.logged_in = true;
    // the second one interrupts the lookup of the first
    app.look_up(Some(&links[0]));
    app.look_up(Some(&links[1]));
    assert_eq!(app.added, links[..2]);
    // as a sync does, which then reports on them itself
    app.end_lookup().await;
    app.look_up(Some(&links[2]));
    assert_eq!(app.added, links[2..]);
    // and one that has ended
    app.lookup.as_mut().unwrap().await.unwrap();
    app.look_up(None);
    assert!(app.added.is_empty());
  }

  #[test]
  fn setup_can_be_quit_and_closed() {
    let home = test_folder("setup_can_be_quit_and_closed");
    let mut first = app(&home, false);
    assert!(first.setup == Some(Step::Color));
    press(&mut first, KeyCode::Down);
    press(&mut first, KeyCode::Char('q'));
    assert!(first.quit);
    // the color is kept, and it goes on after it. Without a runtime to log in with, this cannot open that step
    assert_eq!(settings::load(&Paths::new(&home).data), Settings { color: Some(Color::Red), ..Settings::default() });
    let mut again = app(&home, true);
    assert!(again.setup.is_none());
    again.setup = Some(Step::Ipod);
    assert!(screen(&again, 80, 24).contains("The first sync erases the music on the iPod."));
    press(&mut again, KeyCode::Enter);
    let shown = screen(&again, 80, 24);
    assert!(shown.contains("Click Apply") && shown.contains("open Finder"), "{shown}");
    press(&mut again, KeyCode::Esc);
    assert!(again.setup.is_none() && again.settings.set_up);
  }

  #[test]
  fn the_ipod_warning_has_to_be_seen() {
    const WARNING: &str = "! The first sync erases the music on the iPod. If the iPod was never synced with the Music \
                           library of this Mac, Finder replaces all music on it. Songs that are only on the iPod are \
                           gone after that. itechno never starts that sync. Only you do, in Finder.";
    let mut app = app(&test_folder("the_ipod_warning_has_to_be_seen"), true);
    app.setup = Some(Step::Ipod);
    for (width, enough) in [(40, 23), (60, 23), (80, 19)] {
      for height in 1..=30 {
        app.warned = false;
        let shown = screen(&app, width, height);
        press(&mut app, KeyCode::Enter);
        // in this order, with the steps next to it in between
        let mut words = shown.split_whitespace();
        let all = WARNING.split_whitespace().all(|word| words.any(|shown| shown == word));
        assert_eq!((app.warned, shown.contains("I have read this")), (all, all), "{width} by {height}:\n{shown}");
        assert_eq!(all, height >= enough, "{width} by {height}:\n{shown}");
        assert!(all || height < 12 || shown.contains("Make the window"), "{width} by {height}:\n{shown}");
      }
    }
  }

  #[test]
  fn setup_has_the_color_and_the_hourly_sync() {
    let mut app = app(&test_folder("setup_has_the_color_and_the_hourly_sync"), true);
    app.input(Input::Paste(LINKS.into()));
    for key in ['h', 'c'] {
      press(&mut app, KeyCode::Char(key));
      assert!(app.color() == Color::Purple && app.notice.is_none() && app.setup.is_none());
    }
    app.setup = Some(Step::Color);
    press(&mut app, KeyCode::Down);
    assert_eq!(settings::load(&app.paths.data).color, Some(Color::Pink));
    press(&mut app, KeyCode::Char('5'));
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("Off.") && shown.contains("enter turn on") && !shown.contains("turn off"), "{shown}");
    app.job = true;
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("✓ On.") && shown.contains("t turn off"), "{shown}");
    // in the library, numbers are part of what to look for
    press(&mut app, KeyCode::Char('4'));
    assert!(app.setup == Some(Step::Library));
    "1x5".chars().for_each(|c| press(&mut app, KeyCode::Char(c)));
    assert_eq!(app.input.as_deref(), Some("1x5"));
    press(&mut app, KeyCode::BackTab);
    press(&mut app, KeyCode::Char('1'));
    assert!(app.setup == Some(Step::Color));
  }

  #[test]
  fn small_terminals_do_not_break_it() {
    let mut app = app(&test_folder("small_terminals_do_not_break_it"), true);
    app.input(Input::Paste(LINKS.into()));
    app.show_library(crate::library::tests::sample());
    for step in [None, Some(Step::Color), Some(Step::Library), Some(Step::Ipod)] {
      app.setup = step;
      app.input = (step == Some(Step::Library)).then(|| LINKS.into());
      for (width, height) in [(1, 1), (10, 3), (30, 10), (60, 15), (200, 80)] {
        screen(&app, width, height);
      }
    }
    (app.setup, app.input) = (None, None);
    assert!(screen(&app, 40, 12).contains("› playlist/37i9dQZF1DX0XUsuxWHRQd"));
  }
}
