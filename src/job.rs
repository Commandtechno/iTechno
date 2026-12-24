//! The hourly background job, which launchd runs.

use std::fs;
use std::process::Command;

use librespot_core::SpotifyUri;

use crate::paths::Paths;
use crate::{Res, run};

pub const NAME: &str = "com.commandtechno.itechno";

fn launchd_domain() -> Res<String> {
  Ok(format!("gui/{}", run(Command::new("id").arg("-u"))?))
}

pub fn install(playlists: &[SpotifyUri], paths: &Paths) -> Res<()> {
  let exe = std::env::current_exe()?;
  let escape = |text: String| text.replace('&', "&amp;").replace('<', "&lt;");
  let mut arguments = vec![exe.display().to_string(), "sync".into()];
  for playlist in playlists {
    arguments.push(playlist.to_uri()?);
  }
  let arguments: String =
    arguments.into_iter().map(|argument| format!("<string>{}</string>", escape(argument))).collect();
  let log = escape(paths.log.display().to_string());
  let plist = format!(
    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{NAME}</string>
  <key>ProgramArguments</key><array>{arguments}</array>
  <key>RunAtLoad</key><true/>
  <key>StartInterval</key><integer>3600</integer>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict></plist>
"#
  );
  if paths.job.exists() {
    uninstall(paths)?;
  }
  fs::create_dir_all(paths.job.parent().ok_or("no parent folder")?)?;
  fs::write(&paths.job, plist)?;
  run(Command::new("launchctl").arg("bootstrap").arg(launchd_domain()?).arg(&paths.job))?;
  Ok(())
}

pub fn uninstall(paths: &Paths) -> Res<()> {
  // fails when the job is not loaded, which is just as well
  let _ = run(Command::new("launchctl").arg("bootout").arg(format!("{}/{NAME}", launchd_domain()?)));
  Ok(fs::remove_file(&paths.job)?)
}
