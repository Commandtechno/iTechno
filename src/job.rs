//! The hourly background job, which launchd runs. It syncs whatever playlists are on the list by then.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use crate::paths::Paths;
use crate::{Res, run};

pub const NAME: &str = "com.commandtechno.itechno";

fn launchd_domain() -> Res<String> {
  Ok(format!("gui/{}", run(Command::new("id").arg("-u"))?))
}

/// What tells launchd to run `exe` with the `sync` command, now and every hour.
fn definition(exe: &Path, log: &Path) -> String {
  let escape = |path: &Path| path.display().to_string().replace('&', "&amp;").replace('<', "&lt;");
  let [exe, log] = [exe, log].map(escape);
  format!(
    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{NAME}</string>
  <key>ProgramArguments</key><array><string>{exe}</string><string>sync</string></array>
  <key>RunAtLoad</key><true/>
  <key>StartInterval</key><integer>3600</integer>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict></plist>
"#
  )
}

pub fn installed(paths: &Paths) -> bool {
  paths.job.exists()
}

pub fn install(paths: &Paths) -> Res<()> {
  if installed(paths) {
    uninstall(paths)?;
  }
  let domain = launchd_domain()?;
  fs::create_dir_all(paths.job.parent().ok_or("no parent folder")?)?;
  fs::write(&paths.job, definition(&std::env::current_exe()?, &paths.log))?;
  let loaded = run(Command::new("launchctl").arg("bootstrap").arg(domain).arg(&paths.job));
  if loaded.is_err() {
    // the file is what tells that the job is there
    let _ = fs::remove_file(&paths.job);
  }
  loaded.map(|_| ())
}

pub fn uninstall(paths: &Paths) -> Res<()> {
  let job = format!("{}/{NAME}", launchd_domain()?);
  // this also fails when the job is not loaded, which is just as well
  if let Err(e) = run(Command::new("launchctl").arg("bootout").arg(&job))
    && run(Command::new("launchctl").arg("print").arg(&job)).is_ok()
  {
    return Err(e);
  }
  match fs::remove_file(&paths.job) {
    Err(e) if e.kind() == ErrorKind::NotFound => Err("The hourly sync is not installed".into()),
    removed => Ok(removed?),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::test_folder;

  #[test]
  fn definition_runs_sync_without_playlists() {
    let file = test_folder("definition_runs_sync_without_playlists").join("job.plist");
    let exe = "/Users/someone/R&D <tools>/itechno";
    fs::write(&file, definition(Path::new(exe), Path::new("/tmp/a&b.log"))).unwrap();
    let read = |key: &str| {
      run(Command::new("plutil").args(["-extract", key, "json", "-o", "-"]).arg(&file)).unwrap().replace("\\/", "/")
    };
    run(Command::new("plutil").arg("-lint").arg(&file)).unwrap();
    assert_eq!(read("ProgramArguments"), format!(r#"["{exe}","sync"]"#));
    let log = |key: &str| run(Command::new("plutil").args(["-extract", key, "raw", "-o", "-"]).arg(&file)).unwrap();
    assert_eq!([log("StandardOutPath"), log("StandardErrorPath")], ["/tmp/a&b.log"; 2]);
    assert_eq!([log("StartInterval"), log("Label")], ["3600", NAME]);
  }
}
