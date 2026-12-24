//! Pictures, in terminals that can show them: covers on the main screen, and an iPod in the setup. There is one at a
//! time, which is read, decoded and scaled in the background, so the interface never waits for it.

use std::io::{Write, stdout};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use image::{DynamicImage, Rgba, RgbaImage, imageops};
use ratatui::crossterm::style::Colored;
use ratatui::layout::Size;
use ratatui_image::picker::cap_parser::QueryStdioOptions;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::protocol::kitty::Kitty;
use ratatui_image::{FilterType, Resize};

use super::theme::{Theme, wallpaper};
use crate::settings::Color;
use crate::{Res, ipod};

/// Whether the terminal was given a picture to keep, by the Kitty protocol.
static KEPT: AtomicBool = AtomicBool::new(false);

#[derive(Clone, PartialEq)]
pub enum Picture {
  /// Of something on the list, in this file.
  Cover(PathBuf),
  /// Of the track being downloaded.
  Artwork(Arc<Vec<u8>>),
  Nano(Color),
}

impl Picture {
  /// In characters, which are about twice as high as wide.
  pub fn size(&self) -> Size {
    match self {
      Picture::Nano(_) => Size::new(12, 12),
      _ => Size::new(18, 9),
    }
  }

  fn load(&self) -> Res<DynamicImage> {
    Ok(match self {
      Picture::Cover(file) => image::load_from_memory(&std::fs::read(file)?)?,
      Picture::Artwork(jpeg) => image::load_from_memory(jpeg)?,
      Picture::Nano(color) => {
        let mut nano = image::load_from_memory(&ipod::picture(*color)?)?;
        // its screen is off in the picture
        let [r, g, b] = wallpaper(*color);
        imageops::replace(&mut nano, &RgbaImage::from_pixel(195, 350, Rgba([r, g, b, 255])), 158, 44);
        // without the empty space around it
        nano.crop_imm(128, 7, 254, 493)
      }
    })
  }
}

pub struct Pictures {
  /// How the terminal shows pictures, or None if it would not do them justice.
  picker: Option<Picker>,
  wanted: Option<Picture>,
  /// The last one that was loaded, and nothing in place of one that could not be.
  loaded: Option<(Picture, Option<Protocol>)>,
}

impl Pictures {
  pub fn none() -> Pictures {
    Pictures { picker: None, wanted: None, loaded: None }
  }

  /// Asks the terminal what it can show. Nothing else may be reading from it yet.
  pub fn detect(theme: &Theme) -> Pictures {
    // without colors, not even real pictures work: the Kitty protocol tells by them which one goes where
    if Colored::ansi_color_disabled_memoized() {
      return Pictures::none();
    }
    let options = QueryStdioOptions { timeout_ms: 1000, ..QueryStdioOptions::default() };
    let picker = match Picker::from_query_stdio_with_options(options) {
      Ok(picker) if picker.protocol_type() != ProtocolType::Halfblocks => Some(picker),
      // two pixels to a character, which takes all colors to be recognizable
      _ if theme.true_color => Some(Picker::halfblocks()),
      _ => None,
    };
    Pictures { picker, ..Pictures::none() }
  }

  pub fn on(&self) -> bool {
    self.picker.is_some()
  }

  /// Whether these are actual pictures, not ones made of characters.
  pub fn real(&self) -> bool {
    self.picker.as_ref().is_some_and(|picker| picker.protocol_type() != ProtocolType::Halfblocks)
  }

  /// Changes what should be on the screen, returning the work of loading it if that is new.
  pub fn want(&mut self, wanted: Option<Picture>) -> Option<impl FnOnce() -> (Picture, Option<Protocol>) + use<>> {
    let picker = self.picker.clone()?;
    if wanted == self.wanted {
      return None;
    }
    self.wanted = wanted.clone();
    let picture = wanted?;
    Some(move || {
      let protocol = picture.load().and_then(|image| encode(&image, picture.size(), &picker));
      (picture, protocol.ok())
    })
  }

  pub fn loaded(&mut self, picture: Picture, protocol: Option<Protocol>) {
    // another one may be wanted by now
    if self.wanted.as_ref() == Some(&picture) {
      self.loaded = Some((picture, protocol));
    }
  }

  /// What to draw. Until the wanted picture is loaded, that is the one before, or None if there was none like it.
  pub fn shown(&self) -> Option<&(Picture, Option<Protocol>)> {
    let nano = |picture: &Picture| matches!(picture, Picture::Nano(_));
    let wanted = self.wanted.as_ref()?;
    self.loaded.as_ref().filter(|(picture, _)| nano(picture) == nano(wanted))
  }
}

/// Scales a picture to fit into this many characters, and turns it into what the terminal takes.
fn encode(image: &DynamicImage, size: Size, picker: &Picker) -> Res<Protocol> {
  let image = Resize::Scale(Some(FilterType::Lanczos3)).resize(image, picker.font_size(), size, None);
  if picker.protocol_type() != ProtocolType::Kitty {
    return Ok(picker.new_protocol(image, size, Resize::Fit(None))?);
  }
  // under one number, so that the terminal only ever keeps the last picture
  let kitty = Kitty::new(image, size, std::process::id(), picker.tmux_detected(), false, false)?;
  KEPT.store(true, Ordering::Relaxed);
  Ok(Protocol::Kitty(kitty))
}

/// Has the terminal forget the picture it keeps.
pub fn forget() {
  if KEPT.swap(false, Ordering::Relaxed) {
    let _ = write!(stdout(), "\x1b_Ga=d,d=I,i={},q=2\x1b\\", std::process::id()).and_then(|()| stdout().flush());
  }
}

#[cfg(test)]
pub mod tests {
  use std::io::Cursor;

  use image::{ImageFormat, Rgb, RgbImage};

  use super::*;

  /// Made of characters, as a test has no terminal to ask.
  pub fn blocks() -> Pictures {
    Pictures { picker: Some(Picker::halfblocks()), ..Pictures::none() }
  }

  /// A picture that gets brighter from top to bottom.
  pub fn png(red: u8) -> Vec<u8> {
    let image = RgbImage::from_fn(64, 64, |_, y| Rgb([red, 4 * y as u8, 0]));
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).unwrap();
    png.into_inner()
  }

  #[test]
  fn shows_the_last_one_wanted() {
    let mut pictures = blocks();
    let [one, two, broken] = [png(1), png(2), b"nonsense".to_vec()].map(|file| Picture::Artwork(Arc::new(file)));
    let load_one = pictures.want(Some(one.clone())).unwrap();
    assert!(pictures.want(Some(one.clone())).is_none());
    let load_two = pictures.want(Some(two.clone())).unwrap();
    for load in [load_two(), load_one()] {
      pictures.loaded(load.0, load.1);
    }
    assert!(pictures.shown().is_some_and(|(picture, protocol)| *picture == two && protocol.is_some()));
    // the one before stays until the next is there, unless that is for another place
    let load_broken = pictures.want(Some(broken)).unwrap();
    assert!(pictures.shown().is_some());
    let (picture, nothing) = load_broken();
    pictures.loaded(picture, nothing);
    assert!(pictures.shown().is_some_and(|(_, protocol)| protocol.is_none()));
    assert!(pictures.want(Some(Picture::Nano(Color::Blue))).is_some() && pictures.shown().is_none());
    assert!(pictures.want(None).is_none() && pictures.shown().is_none());
  }

  #[test]
  fn fits_the_ipods_that_macos_has() {
    for color in Color::ALL {
      let picture = Picture::Nano(color);
      // they are Apple's, so they may be gone one day
      let Ok(image) = picture.load() else { continue };
      assert_eq!((image.width(), image.height()), (254, 493));
      assert_eq!(image.to_rgb8().get_pixel(127, 200).0, wallpaper(color));
      assert_eq!(encode(&image, picture.size(), &Picker::halfblocks()).unwrap().size(), picture.size());
    }
  }
}
