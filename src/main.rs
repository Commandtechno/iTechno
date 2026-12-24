//! Two front ends over one core: `cli` parses arguments and prints. Everything else is the core, which reports what it does
//! to its caller and never prints or reads the terminal.

mod audio;
mod cli;
mod job;
mod music;
mod paths;
mod playlists;
mod spotify;
mod sync;

use std::error::Error;
use std::process::Command;

pub type Res<T> = Result<T, Box<dyn Error>>;

#[tokio::main]
async fn main() {
  if let Err(e) = cli::start().await {
    eprintln!("{e}");
    std::process::exit(1);
  }
}

/// An empty folder for a test to use.
#[cfg(test)]
fn test_folder(test: &str) -> std::path::PathBuf {
  let folder = std::env::temp_dir().join("itechno-tests").join(test);
  let _ = std::fs::remove_dir_all(&folder);
  std::fs::create_dir_all(&folder).unwrap();
  folder
}

/// Runs a program that comes with macOS, returning what it prints.
fn run(command: &mut Command) -> Res<String> {
  let output = command.output()?;
  if !output.status.success() {
    let program = command.get_program().to_string_lossy();
    return Err(format!("{program}: {}", String::from_utf8_lossy(&output.stderr).trim()).into());
  }
  Ok(String::from_utf8(output.stdout)?.trim_end_matches('\n').to_owned())
}
