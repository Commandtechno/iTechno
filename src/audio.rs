//! The audio files that Music gets.

use std::path::Path;
use std::process::Command;

use crate::{Res, run};

/// Converts to 256k AAC, as Music does not read Ogg.
pub fn convert(ogg: &Path, m4a: &Path) -> Res<()> {
  run(Command::new("afconvert").args(["-f", "m4af", "-d", "aac", "-b", "256000", "-q", "127"]).arg(ogg).arg(m4a))?;
  Ok(())
}
