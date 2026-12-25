//! What the interface remembers.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::Res;
use crate::library::Order;

const FILE: &str = "settings.json";

/// The colors that the 7th generation iPod nano came in at first, in 2012.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Color {
  Slate,
  Silver,
  Purple,
  Pink,
  Yellow,
  Green,
  Blue,
  Red,
}

impl Color {
  pub const ALL: [Color; 8] = {
    use Color::*;
    [Slate, Silver, Purple, Pink, Yellow, Green, Blue, Red]
  };

  pub fn name(self) -> &'static str {
    match self {
      Color::Slate => "Slate",
      Color::Silver => "Silver",
      Color::Purple => "Purple",
      Color::Pink => "Pink",
      Color::Yellow => "Yellow",
      Color::Green => "Green",
      Color::Blue => "Blue",
      Color::Red => "(PRODUCT)RED",
    }
  }

  /// The color this many places further on, starting over at the end.
  pub fn step(self, by: isize) -> Color {
    let at = Color::ALL.iter().position(|color| *color == self).unwrap_or(0);
    Color::ALL[(at as isize + by).rem_euclid(Color::ALL.len() as isize) as usize]
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settings {
  /// None until one was chosen.
  pub color: Option<Color>,
  /// Whether the user has gone through the iPod instructions: nothing else tells.
  pub ipod: bool,
  /// Whether the first-time setup was finished or dismissed.
  pub set_up: bool,
  /// What the library is sorted by.
  pub order: Order,
}

/// Settings that are missing or unreadable are as good as new ones.
pub fn load(data: &Path) -> Settings {
  let text = fs::read_to_string(data.join(FILE)).unwrap_or_default();
  let saved: Value = serde_json::from_str(&text).unwrap_or_default();
  Settings {
    color: Color::ALL.into_iter().find(|color| saved["color"] == color.name()),
    ipod: saved["ipod"] == true,
    set_up: saved["set_up"] == true,
    order: Order::ALL.into_iter().find(|order| saved["order"] == order.name()).unwrap_or_default(),
  }
}

pub fn save(data: &Path, settings: &Settings) -> Res<()> {
  let saved = json!({
    "color": settings.color.map(Color::name),
    "ipod": settings.ipod,
    "set_up": settings.set_up,
    "order": settings.order.name(),
  });
  Ok(fs::write(data.join(FILE), format!("{saved:#}\n"))?)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::test_folder;

  #[test]
  fn remembers_every_color() {
    let data = test_folder("remembers_every_color");
    assert_eq!(load(&data), Settings::default());
    for color in Color::ALL {
      let settings = Settings { color: Some(color), ipod: true, set_up: true, order: Order::Creator };
      save(&data, &settings).unwrap();
      assert_eq!(load(&data), settings);
    }
    fs::write(data.join(FILE), "{ nonsense").unwrap();
    assert_eq!(load(&data), Settings::default());
  }

  #[test]
  fn colors_go_round() {
    assert_eq!(Color::Red.step(1), Color::Slate);
    assert_eq!(Color::Slate.step(-1), Color::Red);
  }
}
