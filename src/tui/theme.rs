//! Colors. Text is in the terminal's own color, dimmed or bold, or in black or white on the accent: the accents alone
//! would not all be readable on both light and dark terminals.

use ratatui::style::{Color, Style};

use crate::settings;

pub type Rgb = [u8; 3];

pub const BLACK: Rgb = [0; 3];
pub const WHITE: Rgb = [255; 3];

/// The front of the frame in the pictures of each iPod nano that macOS has for Finder.
fn accent(color: settings::Color) -> Rgb {
  use settings::Color::*;
  let rgb: u32 = match color {
    Slate => 0x494b51,
    Silver => 0xe2e4e4,
    Purple => 0xe57dcb,
    Pink => 0xe8686c,
    Yellow => 0xd2d530,
    Green => 0x66e089,
    Blue => 0x18b7d9,
    Red => 0xe51826,
  };
  let [_, rgb @ ..] = rgb.to_be_bytes();
  rgb
}

/// The home screen of each iPod nano, as its firmware has it.
pub fn wallpaper(color: settings::Color) -> Rgb {
  use settings::Color::*;
  let rgb: u32 = match color {
    Slate => 0x3b3b3b,
    Silver => 0xababa1,
    Purple => 0xbf6d93,
    Pink => 0xf76a52,
    Yellow => 0xbfbf00,
    Green => 0x5bad53,
    Blue => 0x008a96,
    Red => 0xc70007,
  };
  let [_, rgb @ ..] = rgb.to_be_bytes();
  rgb
}

pub struct Theme {
  pub true_color: bool,
}

impl Theme {
  /// Terminals that show 24-bit color say so. The others get the closest of the 256 that all of them have.
  pub fn detect() -> Theme {
    Theme { true_color: std::env::var("COLORTERM").is_ok_and(|colors| ["truecolor", "24bit"].contains(&&*colors)) }
  }

  pub fn color(&self, [r, g, b]: Rgb) -> Color {
    if self.true_color { Color::Rgb(r, g, b) } else { Color::Indexed(closest([r, g, b])) }
  }

  pub fn accent(&self, color: settings::Color) -> Color {
    self.color(accent(color))
  }

  /// Small marks and bars. The two grays would hardly show on some terminals, which their own text color does.
  pub fn mark(&self, color: settings::Color) -> Style {
    match color {
      settings::Color::Slate | settings::Color::Silver => Style::new(),
      _ => Style::new().fg(self.accent(color)),
    }
  }

  /// Text on the accent.
  pub fn filled(&self, color: settings::Color) -> Style {
    Style::new().bg(self.accent(color)).fg(self.color(ink(accent(color))))
  }
}

/// Black or white, whichever is easier to see on this.
pub fn ink(background: Rgb) -> Rgb {
  if contrast(BLACK, background) > contrast(WHITE, background) { BLACK } else { WHITE }
}

/// The contrast ratio of WCAG, from 1 to 21.
fn contrast(a: Rgb, b: Rgb) -> f64 {
  let luminance = |rgb: Rgb| {
    let [r, g, b] = rgb.map(|part| {
      let part = f64::from(part) / 255.0;
      if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
  };
  let [a, b] = [a, b].map(luminance);
  a.max(b) / a.min(b)
}

/// The xterm colors from 16 on: a cube of 6 x 6 x 6 and a ramp of grays. The first 16 look different everywhere.
fn indexed() -> impl Iterator<Item = (u8, Rgb)> {
  let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
  let cube = (0..216).map(move |n| (16 + n, [level(n / 36), level(n / 6 % 6), level(n % 6)]));
  cube.chain((0..24).map(|n| (232 + n, [8 + 10 * n; 3])))
}

fn closest(rgb: Rgb) -> u8 {
  let distance = |other: Rgb| (0..3).map(|i| i32::from(rgb[i].abs_diff(other[i])).pow(2)).sum::<i32>();
  indexed().min_by_key(|(_, other)| distance(*other)).map_or(16, |(index, _)| index)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn text_on_every_accent_is_readable() {
    for color in settings::Color::ALL {
      let shown = indexed().find(|(index, _)| *index == closest(accent(color))).unwrap().1;
      let [full, reduced] = [accent(color), shown].map(|background| contrast(ink(accent(color)), background));
      let [on_black, on_white] = [BLACK, WHITE].map(|terminal| contrast(accent(color), terminal));
      let text = format!("text {full:.1}, in 256 colors {reduced:.1}");
      println!("{:12} {text}, fill on black {on_black:.1}, on white {on_white:.1}", color.name());
      assert!(full >= 4.5 && reduced >= 4.5, "{color:?}");
    }
  }

  #[test]
  fn icons_show_on_every_wallpaper() {
    for color in settings::Color::ALL {
      let shown = indexed().find(|(index, _)| *index == closest(wallpaper(color))).unwrap().1;
      let contrasts = [wallpaper(color), shown].map(|background| contrast(ink(wallpaper(color)), background));
      println!("{:12} {contrasts:.1?}", color.name());
      assert!(contrasts.iter().all(|contrast| *contrast >= 4.5), "{color:?}");
    }
  }

  #[test]
  fn accents_differ_in_256_colors() {
    let mut indexes = settings::Color::ALL.map(|color| closest(accent(color)));
    indexes.sort();
    assert!(indexes.windows(2).all(|pair| pair[0] != pair[1]), "{indexes:?}");
  }
}
