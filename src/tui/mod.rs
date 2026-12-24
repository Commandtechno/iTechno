//! The interface, which opens without arguments. It shows what the core reports, and has the core do everything.

mod home;
mod pictures;
mod setup;
mod theme;

use std::io::stdout;
use std::time::Duration;

use futures_util::StreamExt;
use librespot_core::SpotifyUri;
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

use crate::music::Permission;
use crate::paths::Paths;
use crate::playlists::Playlist;
use crate::settings::{Color, Settings};
use crate::{Res, ipod, job, music, playlists, settings, spotify, sync};
use home::Progress;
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
  playlists: Vec<Playlist>,
  selected: usize,
  /// The links being typed, while there is a field for them.
  input: Option<String>,
  /// Whether the selected playlist is about to be removed.
  removing: bool,
  /// The outcome of the last thing that was done, and whether it is bad news.
  notice: Option<(String, bool)>,
  progress: Progress,
  pictures: Pictures,
  /// Whether any playlist has a cover.
  covers: bool,
  /// Looks up names and covers.
  lookup: Option<JoinHandle<()>>,
  logged_in: bool,
  login: Option<JoinHandle<()>>,
  job: bool,
  installing: bool,
  music: Permission,
  asking: bool,
  ipod: bool,
  /// Whether the user has read what Finder does to an iPod's music.
  warned: bool,
  /// Counts up for things that move.
  clock: usize,
  quit: bool,
  sender: UnboundedSender<Message>,
}

impl App {
  fn new(paths: Paths, theme: Theme, sender: UnboundedSender<Message>) -> App {
    let settings = settings::load(&paths.data);
    let mut app = App {
      theme,
      settings,
      setup: None,
      playlists: Vec::new(),
      selected: 0,
      input: None,
      removing: false,
      notice: None,
      progress: Progress::default(),
      pictures: Pictures::none(),
      covers: false,
      lookup: None,
      logged_in: spotify::has_login(&paths.data).unwrap_or(false),
      login: None,
      job: false,
      installing: false,
      music: Permission::Unknown,
      asking: false,
      ipod: false,
      warned: false,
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
    self.look_up(|_| Message::LookedUp(Ok(())));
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
    self.progress.running || self.login.is_some() || self.installing || self.asking
  }

  /// Rereads what can change outside of the interface: the commands and the hourly job work on the same things.
  fn refresh(&mut self) {
    match playlists::load(&self.paths.data) {
      Ok(playlists) => self.playlists = playlists,
      Err(e) => self.fail(e.to_string()),
    }
    self.selected = self.selected.min(self.playlists.len().saturating_sub(1));
    let has_cover = |playlist: &Playlist| playlists::cover(&self.paths.data, &playlist.uri).is_some();
    self.covers = self.playlists.iter().any(has_cover);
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
        // next to a field for links, the main screen takes them directly
        match &mut self.input {
          Some(links) => links.push_str(&text.split_whitespace().collect::<Vec<_>>().join(" ")),
          None if self.setup.is_none() => self.add(&text),
          None => (),
        }
      }
      _ => (),
    }
  }

  /// Edits the links being typed.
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
        self.tell(result, "Music is up to date.");
      }
      Message::LookedUp(result) => {
        self.refresh();
        if let Err(e) = result {
          self.fail(format!("Could not look the playlist up on Spotify: {e}"));
        }
      }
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
    message: fn(Result<T, String>) -> Message,
  ) -> JoinHandle<()> {
    let sender = self.sender.clone();
    tokio::spawn(async move {
      let _ = sender.send(message(work.await.map_err(|e| e.to_string())));
    })
  }

  fn add(&mut self, links: &str) {
    let mut new = 0;
    let added = links.split_whitespace().map(playlists::parse).collect::<Res<Vec<_>>>().and_then(|uris| {
      for uri in uris {
        new += usize::from(playlists::add(&self.paths.data, &uri)?);
      }
      Ok(())
    });
    self.refresh();
    if let Err(e) = added {
      return self.fail(e.to_string());
    }
    if let Some(links) = &mut self.input {
      links.clear();
    }
    if new == 0 {
      self.notice = Some(("Already on the list.".into(), false));
      return;
    }
    self.selected = self.playlists.len() - 1;
    self.look_up(Message::LookedUp);
  }

  /// Looks up names and covers if some are missing.
  fn look_up(&mut self, message: fn(Result<(), String>) -> Message) {
    let is_new = |playlist: &Playlist| sync::is_new(&self.paths.data, playlist);
    // a sync does this itself
    if !self.logged_in || self.progress.running || !self.playlists.iter().any(is_new) {
      return;
    }
    let (data, last) = (self.paths.data.clone(), self.end_lookup());
    let look_up = async move {
      last.await;
      sync::look_up(&data).await
    };
    self.lookup = Some(self.spawn(look_up, message));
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
    if self.playlists.is_empty() {
      return self.fail("Add a playlist first.".into());
    }
    if !self.logged_in {
      return self.fail("Log in to Spotify first: press g for the setup.".into());
    }
    let playlists: Vec<SpotifyUri> = self.playlists.iter().map(|playlist| playlist.uri.clone()).collect();
    self.progress = Progress::start(&playlists);
    let (data, sender, lookup) = (self.paths.data.clone(), self.sender.clone(), self.end_lookup());
    let report = move |event| _ = sender.send(Message::Sync(event));
    let sync = async move {
      lookup.await;
      sync::sync(&playlists, &data, &report).await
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
    self.tell(result, "Off. Your playlists stay added, for you to sync by hand.");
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

  /// Draws what all screens have, and returns the area for the rest. They are of one size, so that nothing jumps when
  /// going from one to another, but grow to `rows` if there is room.
  fn draw_page(&self, frame: &mut Frame, title: &str, status: Line, keys: &[(&str, &str)], rows: u16) -> Rect {
    let [width, height] = [(frame.area().width, 76), (frame.area().height, rows.max(24))]
      .map(|(there, wanted)| Constraint::Length(wanted.min(there.saturating_sub(2))));
    let page = frame.area().centered(width, height);
    let [header, _, content, notice, _, footer] = Layout::vertical([
      Constraint::Length(1),
      Constraint::Length(1),
      Constraint::Min(0),
      Constraint::Length(2),
      Constraint::Length(1),
      Constraint::Length(2),
    ])
    .areas(page);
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
    let keys = keys.iter().flat_map(|(key, does)| [Span::raw(*key).bold(), Span::raw(format!(" {does}   ")).dim()]);
    frame.render_widget(Paragraph::new(Line::from_iter(keys)).wrap(Wrap { trim: true }), footer);
    content
  }

  /// The field for links, with the terminal's cursor in it.
  fn draw_input(&self, frame: &mut Frame, area: Rect) {
    let links = self.input.as_deref().unwrap_or_default();
    let room = usize::from(area.width).saturating_sub(4);
    // links are ASCII, and when they are not, this only shows a little less of them
    let hidden = links.chars().count().saturating_sub(room);
    let shown: String = links.chars().skip(hidden).collect();
    let mark = Span::styled("▌ ", self.theme.mark(self.color()));
    let text = match shown.is_empty() {
      true => Span::raw("https://open.spotify.com/playlist/…").dim(),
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

  const LINKS: &str = "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M spotify:playlist:37i9dQZF1DX0XUsuxWHRQd";

  /// The interface on an empty home folder, or one where the setup is done. Nothing here may sync, log in, install the
  /// job or ask for permission: those are real.
  fn app(home: &Path, set_up: bool) -> App {
    let paths = Paths::new(home);
    std::fs::create_dir_all(&paths.data).unwrap();
    if set_up {
      let settings = Settings { color: Some(Color::Purple), ipod: true, set_up };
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
    assert!(screen(&app, 80, 24).contains("! Not a playlist link: nonsense"));
    app.input(Input::Paste(LINKS.replace(' ', "\n")));
    assert_eq!((app.playlists.len(), app.selected), (2, 1));
    // typed, with a mistake that stays to be corrected
    press(&mut app, KeyCode::Char('a'));
    "spotify:playlist:x".chars().for_each(|c| press(&mut app, KeyCode::Char(c)));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.input.as_deref(), Some("spotify:playlist:x"));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.playlists.len(), 2);
    press(&mut app, KeyCode::Char('x'));
    assert!(screen(&app, 80, 24).contains("Stop syncing this playlist?"));
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(playlists::load(&Paths::new(&home).data).unwrap().len(), 1);
    // the command line works on the same list
    playlists::remove(&app.paths.data, &app.playlists[0].uri).unwrap();
    app.refresh();
    assert!(app.playlists.is_empty());
  }

  #[test]
  fn shows_progress() {
    let mut app = app(&test_folder("shows_progress"), true);
    app.input(Input::Paste(LINKS.into()));
    let uris: Vec<SpotifyUri> = app.playlists.iter().map(|playlist| playlist.uri.clone()).collect();
    let [one, two] = [&uris[0], &uris[1]].map(|uri| uri.to_string());
    app.progress = Progress::start(&uris);
    let started = sync::Event::Playlist { uri: one.clone(), name: "One".into(), tracks: 9, missing: 4 };
    app.message(Message::Sync(started));
    for title in ["First", "Second"] {
      app.message(Message::Sync(sync::Event::Track { artist: "Someone".into(), title: title.into() }));
    }
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("━━━━────────────  1 of 4 new") && shown.contains("waiting"), "{shown}");
    assert!(shown.contains("Second – Someone"), "{shown}");
    app.message(Message::Sync(sync::Event::TrackFailed { uri: "spotify:track:x".into(), error: "no".into() }));
    app.message(Message::Sync(sync::Event::PlaylistSynced { uri: one }));
    app.message(Message::Sync(sync::Event::PlaylistFailed { uri: two, error: "Spotify does not have it".into() }));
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
    let (data, uri) = (app.paths.data.clone(), app.playlists[1].uri.clone());
    let file = playlists::cover_file(&data, &uri, &"cover").unwrap();
    playlists::set_cover(&data, &uri, &file, &pictures::tests::png(0)).unwrap();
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
    // numbers can be part of a link, but not its start
    press(&mut app, KeyCode::Char('4'));
    assert!(app.setup == Some(Step::Playlist));
    "x5".chars().for_each(|c| press(&mut app, KeyCode::Char(c)));
    assert_eq!(app.input.as_deref(), Some("x5"));
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Char('1'));
    assert!(app.setup == Some(Step::Color));
  }

  #[test]
  fn small_terminals_do_not_break_it() {
    let mut app = app(&test_folder("small_terminals_do_not_break_it"), true);
    app.input(Input::Paste(LINKS.into()));
    for step in [None, Some(Step::Color), Some(Step::Playlist), Some(Step::Ipod)] {
      app.setup = step;
      app.input = (step == Some(Step::Playlist)).then(|| LINKS.into());
      for (width, height) in [(1, 1), (10, 3), (30, 10), (60, 15), (200, 80)] {
        screen(&app, width, height);
      }
    }
    (app.setup, app.input) = (None, None);
    assert!(screen(&app, 40, 12).contains("› playlist/37i9dQZF1DX0XUsuxWHRQd"));
  }
}
