//! The iPod, which only Finder syncs. This just looks whether one is there, and opens Finder.

use std::path::PathBuf;
use std::process::Command;

use crate::settings::Color;
use crate::{Res, run};

/// Whether an iPod is plugged in, going by what is on USB, as it need not be mounted.
pub fn connected() -> bool {
  run(Command::new("ioreg").args(["-p", "IOUSB", "-r", "-d", "1", "-n", "iPod"])).is_ok_and(|found| !found.is_empty())
}

/// Opens a Finder window, on the iPod if it is mounted. Finder offers no link to the page that syncs it.
pub fn open_finder() -> Res<()> {
  let volumes = std::fs::read_dir("/Volumes")?.filter_map(|volume| Some(volume.ok()?.path()));
  let ipod = volumes.into_iter().find(|volume| volume.join("iPod_Control").is_dir());
  run(Command::new("open").args(["-a", "Finder"]).arg(ipod.unwrap_or_else(|| PathBuf::from("/Volumes"))))?;
  Ok(())
}

/// Apple's picture of an iPod nano in this color, as a PNG. It is only read from where macOS has it for Finder.
pub fn picture(color: Color) -> Res<Vec<u8>> {
  let name = match color {
    Color::Slate => "DarkGray",
    Color::Red => "Red",
    _ => color.name(),
  };
  let file = format!("/System/Library/PrivateFrameworks/AMPDevices.framework/Resources/iPod18-{name}.icns");
  icon(&std::fs::read(file)?).map(<[u8]>::to_vec).ok_or_else(|| "no picture of 512 x 512".into())
}

/// The picture of 512 x 512 in an icon file: after 8 bytes, there is the type, length and data of each picture.
fn icon(file: &[u8]) -> Option<&[u8]> {
  let mut at = 8;
  loop {
    let (kind, length) = file.get(at..at + 8)?.split_at(4);
    // this counts the type and itself
    let length = u32::from_be_bytes(length.try_into().ok()?) as usize;
    if kind == b"ic09" {
      return file.get(at + 8..at + length);
    }
    at += length.max(8);
  }
}

#[cfg(test)]
mod tests {
  use super::icon;

  #[test]
  fn finds_the_picture() {
    let part = |kind: &[u8], data: &[u8]| [kind, &(data.len() as u32 + 8).to_be_bytes(), data].concat();
    let file = [part(b"icns", b""), part(b"ic07", b"small"), part(b"ic09", b"large"), part(b"ic08", b"")].concat();
    assert_eq!(icon(&file), Some(&b"large"[..]));
    assert_eq!(icon(&file[..30]), None);
    assert_eq!(icon(&[part(b"icns", b""), vec![0; 40]].concat()), None);
  }
}
