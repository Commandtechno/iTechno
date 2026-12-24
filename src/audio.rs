//! The audio files that Music gets.

use std::path::Path;
use std::process::Command;

use mp4ameta::Tag;

use crate::{Res, run};

/// Converts to 256k AAC, as Music does not read Ogg.
pub fn convert(ogg: &Path, m4a: &Path) -> Res<()> {
  run(Command::new("afconvert").args(["-f", "m4af", "-d", "aac", "-b", "256000", "-q", "127"]).arg(ogg).arg(m4a))?;
  Ok(())
}

/// Writes lyrics into the file itself, which is where Music and iPods read them.
pub fn add_lyrics(m4a: &Path, lyrics: String) -> Res<()> {
  let mut tag = Tag::read_from_path(m4a)?;
  tag.set_lyrics(lyrics);
  Ok(tag.write_to_path(m4a)?)
}

#[cfg(test)]
mod tests {
  use std::fs;

  use super::*;
  use crate::test_folder;

  /// Two seconds of a tone, as a WAV file.
  fn tone() -> Vec<u8> {
    let sample = |n: u32| ((f64::from(n) * 0.0627).sin() * 9000.0) as i16;
    let samples: Vec<u8> = (0..88200).flat_map(|n| sample(n).to_le_bytes()).collect();
    let size = samples.len() as u32;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(44100u32.to_le_bytes());
    wav.extend(88200u32.to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(size.to_le_bytes());
    wav.extend(samples);
    wav
  }

  #[test]
  fn lyrics_leave_the_audio_alone() {
    let folder = test_folder("lyrics_leave_the_audio_alone");
    let [wav, m4a, before, after] = ["a.wav", "a.m4a", "before.wav", "after.wav"].map(|name| folder.join(name));
    fs::write(&wav, tone()).unwrap();
    convert(&wav, &m4a).unwrap();
    let decode = |to: &Path| {
      run(Command::new("afconvert").args(["-f", "WAVE", "-d", "LEI16"]).arg(&m4a).arg(to)).unwrap();
    };
    decode(&before);
    let lyrics = "Première ligne\n二行目 & <three>\n\n".to_owned() + &"A long song\n".repeat(2000);
    add_lyrics(&m4a, lyrics.clone()).unwrap();
    decode(&after);
    assert_eq!(Tag::read_from_path(&m4a).unwrap().lyrics(), Some(lyrics.as_str()));
    assert_eq!(fs::read(&before).unwrap(), fs::read(&after).unwrap());
  }
}
