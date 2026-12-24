use std::time::Duration;

use librespot_core::error::ErrorKind;
use librespot_core::{Session, SpotifyUri};
use serde_json::Value;

use crate::Res;

/// The lyrics of a track as plain text, or None when Spotify has none.
pub async fn lyrics(session: &Session, uri: &SpotifyUri) -> Res<Option<String>> {
  let SpotifyUri::Track { id } = uri else { return Ok(None) };
  // librespot waits as long as Spotify tells it to when there were too many requests
  match tokio::time::timeout(Duration::from_secs(30), session.spclient().get_lyrics(id)).await? {
    Err(e) if e.kind == ErrorKind::NotFound => Ok(None),
    reply => text(&reply?),
  }
}

/// One line per line. iPods show lyrics unsynced, so the timings are dropped, and so are the "♪" that Spotify puts in
/// instrumental gaps. librespot has a type for this reply, but that fails on ones it does not fully know.
fn text(reply: &[u8]) -> Res<Option<String>> {
  let reply: Value = serde_json::from_slice(reply)?;
  let lines = reply["lyrics"]["lines"].as_array().ok_or("unexpected lyrics reply from Spotify")?;
  let mut text = String::new();
  for words in lines.iter().filter_map(|line| line["words"].as_str()) {
    let words = words.trim().trim_matches('♪').trim();
    // an empty line separates verses: keep one, wherever a gap was
    if !words.is_empty() || !text.ends_with("\n\n") {
      text.push_str(words);
      text.push('\n');
    }
  }
  let text = text.trim();
  Ok((!text.is_empty()).then(|| text.to_owned()))
}

#[cfg(test)]
mod tests {
  use super::text;

  fn reply(sync_type: &str, words: &[&str]) -> String {
    let lines: Vec<_> = words.iter().map(|words| serde_json::json!({ "startTimeMs": "960", "words": words })).collect();
    serde_json::json!({ "lyrics": { "syncType": sync_type, "lines": lines }, "hasVocalRemoval": false }).to_string()
  }

  #[test]
  fn plain_text() {
    let words = ["♪", "One line", " Another ", "♪", "", "Après la pause ♪", ""];
    for sync_type in ["LINE_SYNCED", "UNSYNCED", "SYLLABLE_SYNCED"] {
      let text = text(reply(sync_type, &words).as_bytes()).unwrap();
      assert_eq!(text.as_deref(), Some("One line\nAnother\n\nAprès la pause"));
    }
  }

  #[test]
  fn instrumentals_have_none() {
    assert_eq!(text(reply("LINE_SYNCED", &["♪", ""]).as_bytes()).unwrap(), None);
    assert_eq!(text(reply("UNSYNCED", &[]).as_bytes()).unwrap(), None);
  }

  #[test]
  fn surprises_are_errors() {
    assert!(text(b"<html>").is_err());
    assert!(text(b"{}").is_err());
  }
}
