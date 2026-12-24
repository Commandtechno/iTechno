//! Where things are kept, all of it under a home folder that the caller chooses.

use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Paths {
  /// Holds the Spotify login, and downloads until Music has them.
  pub data: PathBuf,
  pub log: PathBuf,
  /// What tells launchd about the background job.
  pub job: PathBuf,
}

impl Paths {
  pub fn new(home: &Path) -> Paths {
    let library = home.join("Library");
    Paths {
      data: library.join("Application Support/iTechno"),
      log: library.join("Logs/iTechno.log"),
      job: library.join(format!("LaunchAgents/{}.plist", crate::job::NAME)),
    }
  }
}
