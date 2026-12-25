//! Two front ends over one core: `cli` parses arguments and prints, and `tui` is the interface. Everything else is the
//! core, which reports what it does to its caller and never prints or reads the terminal.

mod audio;
mod cli;
mod ipod;
mod job;
mod library;
mod link;
mod music;
mod paths;
mod settings;
mod sources;
mod spotify;
mod sync;
mod tui;

use std::error::Error;
use std::fs;
use std::io::IsTerminal;
use std::path::Path;
use std::process::Command;

use paths::Paths;

pub type Res<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[tokio::main]
async fn main() {
  let result = start().await;
  if let Err(e) = &result {
    eprintln!("{e}");
  }
  // without waiting for work in the background, such as a sync that the interface was closed on
  std::process::exit(result.is_err().into());
}

async fn start() -> Res<()> {
  let paths = Paths::new(Path::new(&std::env::var("HOME")?));
  fs::create_dir_all(&paths.data)?;
  let args: Vec<String> = std::env::args().skip(1).collect();
  if args.is_empty() && std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
    tui::start(paths).await
  } else {
    cli::start(&args, &paths).await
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
