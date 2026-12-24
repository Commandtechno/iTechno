//! The iPod, which only Finder syncs. This just looks whether one is there, and opens Finder.

use std::path::PathBuf;
use std::process::Command;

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
