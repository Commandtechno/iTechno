//! Artists are a lot of music, so the interface says how much before it adds one.

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Stylize;
use ratatui::text::Line;

use super::{App, Message};
use crate::link::Link;
use crate::{sources, sync};

pub struct Offer {
  /// Tells it from another offer of the same artist, which this one may have been cancelled before.
  pub id: usize,
  link: Link,
  /// The name and how many tracks that is, once known.
  size: Option<(String, usize)>,
}

/// What to show, and the keys that answer it with what they do.
pub type Question = (Vec<Line<'static>>, &'static [(&'static str, &'static str)]);

impl App {
  /// Finds out how much this is, and then asks whether to add it.
  pub fn offer(&mut self, link: Link) {
    if !self.logged_in {
      return self.fail("Log in to Spotify first, to see how much music this is.".into());
    }
    if self.offers.iter().any(|offer| offer.link == link) {
      return;
    }
    self.offered += 1;
    let id = self.offered;
    self.offers.push_back(Offer { id, link: link.clone(), size: None });
    let data = self.paths.data.clone();
    self.spawn(async move { sync::size(&data, &link).await }, move |size| Message::Sized(id, size));
  }

  pub fn sized(&mut self, id: usize, size: Result<(String, usize), String>) {
    // unless it was cancelled
    let Some(at) = self.offers.iter().position(|offer| offer.id == id) else { return };
    match size {
      Ok(size) => self.offers[at].size = Some(size),
      Err(e) => {
        self.offers.remove(at);
        self.fail(format!("Could not look the artist up on Spotify: {e}"));
      }
    }
  }

  /// Takes the keys that answer the question, and returns whether this was one.
  pub fn offer_key(&mut self, key: KeyEvent) -> bool {
    let Some(offer) = self.offers.front() else { return false };
    match (key.code, &offer.size) {
      (KeyCode::Char('y'), Some((name, _))) => {
        let (link, name) = (offer.link.clone(), name.clone());
        let added =
          sources::add(&self.paths.data, &link).and_then(|_| sources::set_name(&self.paths.data, &link, &name));
        self.offers.pop_front();
        self.added(&link, added);
      }
      (KeyCode::Esc, _) | (KeyCode::Char('n'), Some(_)) => _ = self.offers.pop_front(),
      // nothing else, so that typing on while this comes up neither adds nor drops it
      (_, size) => return size.is_some(),
    }
    true
  }

  pub fn offer_text(&self) -> Option<Question> {
    let Some((name, tracks)) = &self.offers.front()?.size else {
      let text = vec![Line::raw(format!("{} Counting the tracks of this artist", self.spinner()))];
      return Some((text, &[("esc", "cancel")]));
    };
    let time = match sync::hours(*tracks) {
      0 => String::new(),
      1 => " That can take an hour.".into(),
      hours => format!(" That can take {hours} hours."),
    };
    let text = vec![
      Line::raw(format!("Add {name}, with {}?", sync::count(*tracks))).bold(),
      Line::raw(format!("Albums, singles and EPs, also new ones.{time}")).dim(),
    ];
    Some((text, &[("y", "add"), ("n", "do not add")]))
  }
}
