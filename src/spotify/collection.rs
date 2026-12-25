//! What the user saved on Spotify, which its apps read in this form too. librespot has no code for it.

use http::header::{ACCEPT, CONTENT_TYPE};
use http::{HeaderMap, HeaderValue, Method};
use librespot_core::Session;
use protobuf::{CodedInputStream, CodedOutputStream};

use crate::Res;

pub struct Saved {
  pub uri: String,
  /// In seconds since 1970.
  pub at: i64,
}

/// Everything in one of the user's sets: "collection" has the liked tracks and saved albums.
pub async fn saved(session: &Session, set: &str) -> Res<Vec<Saved>> {
  let form = HeaderValue::from_static("application/vnd.collection-v2.spotify.proto");
  let headers = HeaderMap::from_iter([(CONTENT_TYPE, form.clone()), (ACCEPT, form)]);
  let (mut all, mut page) = (Vec::new(), String::new());
  loop {
    let request = request(&session.username(), set, &page)?;
    let path = "/collection/v2/paging";
    let reply = session.spclient().request(&Method::POST, path, Some(headers.clone()), Some(&request)).await?;
    page = read(&reply, &mut all)?;
    if page.is_empty() {
      return Ok(all);
    }
  }
}

fn request(user: &str, set: &str, page: &str) -> Res<Vec<u8>> {
  let mut request = Vec::new();
  let mut out = CodedOutputStream::vec(&mut request);
  out.write_string(1, user)?;
  out.write_string(2, set)?;
  out.write_string(3, page)?;
  out.write_int32(4, 300)?;
  out.flush()?;
  drop(out);
  Ok(request)
}

/// Adds what is on a page to `all`, and returns what the next one goes by, which is empty after the last.
fn read(reply: &[u8], all: &mut Vec<Saved>) -> Res<String> {
  let mut next = String::new();
  let mut input = CodedInputStream::from_bytes(reply);
  while let Some(tag) = input.read_raw_tag_or_eof()? {
    match tag {
      // field 1, with bytes in it
      0x0a => {
        let item = input.read_bytes()?;
        let mut input = CodedInputStream::from_bytes(&item);
        let (mut saved, mut removed) = (Saved { uri: String::new(), at: 0 }, false);
        while let Some(tag) = input.read_raw_tag_or_eof()? {
          match tag {
            0x0a => saved.uri = input.read_string()?,
            // field 2, with a number in it
            0x10 => saved.at = input.read_int64()?,
            0x18 => removed = input.read_bool()?,
            _ => protobuf::rt::skip_field_for_tag(tag, &mut input)?,
          }
        }
        if !removed {
          all.push(saved);
        }
      }
      0x12 => next = input.read_string()?,
      _ => protobuf::rt::skip_field_for_tag(tag, &mut input)?,
    }
  }
  Ok(next)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reads_a_page() {
    let item = |uri: &str, rest: &[u8]| {
      let item = [&[0x0a, uri.len() as u8], uri.as_bytes(), rest].concat();
      [&[0x0a, item.len() as u8], item.as_slice()].concat()
    };
    let reply = [
      item("spotify:track:a", &[0x10, 0xac, 0x02]),
      item("spotify:track:gone", &[0x10, 1, 0x18, 1]),
      item("spotify:album:b", &[0x10, 2, 0x22, 1, b'x']),
      vec![0x12, 2, b'g', b'o', 0x1a, 1, b's'],
    ];
    let mut all = Vec::new();
    assert_eq!(read(&reply.concat(), &mut all).unwrap(), "go");
    let all: Vec<_> = all.iter().map(|saved| (saved.uri.as_str(), saved.at)).collect();
    assert_eq!(all, [("spotify:track:a", 300), ("spotify:album:b", 2)]);
    assert_eq!(read(&[], &mut Vec::new()).unwrap(), "");
    assert!(read(&[0x0a, 9, 1], &mut Vec::new()).is_err());
  }

  #[test]
  fn asks_for_a_page() {
    assert_eq!(request("me", "x", "p").unwrap(), b"\x0a\x02me\x12\x01x\x1a\x01p\x20\xac\x02");
  }
}
