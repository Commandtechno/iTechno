//! Looks up many things with one request, as Spotify's own apps do. Asked one by one, it soon refuses to answer.

use std::collections::HashMap;
use std::error::Error;

use futures_util::{StreamExt, TryStreamExt, stream};
use librespot_core::error::ErrorKind;
use librespot_core::{Session, SpotifyUri};
use librespot_metadata::Metadata;
use librespot_protocol::extended_metadata::{
  BatchedEntityRequest, BatchedExtensionResponse, EntityRequest, ExtensionQuery,
};
use librespot_protocol::extension_kind::ExtensionKind;
use protobuf::Message;

use crate::Res;

/// Whether this is Spotify refusing to answer for now, because it was asked too much.
pub fn is_refusal(error: &(dyn Error + Send + Sync + 'static)) -> bool {
  error.downcast_ref::<librespot_core::Error>().is_some_and(|e| e.kind == ErrorKind::ResourceExhausted)
}

/// Albums, artists, tracks, shows or episodes, in the order of `uris`, with nothing for those that Spotify has nothing
/// on.
pub async fn batch<M: Metadata + Clone>(session: &Session, uris: &[SpotifyUri]) -> Res<Vec<Option<M>>> {
  let ask = |request| async move { session.spclient().get_extended_metadata(request).await };
  let requests = uris.chunks(50).map(request).collect::<Res<Vec<_>>>()?;
  let replies: Vec<_> = stream::iter(requests).map(ask).buffered(2).try_collect().await?;
  let found: HashMap<String, M> = replies.iter().flat_map(read).collect();
  // what is left out of the reply is asked for once more, which tells whether it is not there or did not work
  let look_up = |uri: &SpotifyUri| {
    let (found, uri) = (uri.to_uri().ok().and_then(|uri| found.get(&uri).cloned()), uri.clone());
    async move {
      match found {
        Some(found) => Ok(Some(found)),
        None => match M::get(session, &uri).await {
          Ok(found) => Ok(Some(found)),
          Err(e) if is_nothing(e.kind) => Ok(None),
          Err(e) => Err(e.into()),
        },
      }
    }
  };
  let all: Vec<_> = uris.iter().map(look_up).collect();
  stream::iter(all).buffered(4).try_collect().await
}

/// Whether this is how librespot says that Spotify does not have something, or not for this account.
pub fn is_nothing(kind: ErrorKind) -> bool {
  use ErrorKind::*;
  matches!(kind, NotFound | FailedPrecondition | InvalidArgument | OutOfRange)
}

fn request(uris: &[SpotifyUri]) -> Res<BatchedEntityRequest> {
  let mut request = BatchedEntityRequest::new();
  for uri in uris {
    let kind = match uri {
      SpotifyUri::Album { .. } => ExtensionKind::ALBUM_V4,
      SpotifyUri::Artist { .. } => ExtensionKind::ARTIST_V4,
      SpotifyUri::Track { .. } => ExtensionKind::TRACK_V4,
      SpotifyUri::Show { .. } => ExtensionKind::SHOW_V4,
      SpotifyUri::Episode { .. } => ExtensionKind::EPISODE_V4,
      _ => return Err("cannot be looked up with others".into()),
    };
    request.entity_request.push(EntityRequest {
      entity_uri: uri.to_uri()?,
      query: vec![ExtensionQuery { extension_kind: kind.into(), ..Default::default() }],
      ..Default::default()
    });
  }
  Ok(request)
}

/// Whatever of the reply can be read, by its URI.
fn read<M: Metadata>(reply: &BatchedExtensionResponse) -> Vec<(String, M)> {
  let mut all = Vec::new();
  for data in reply.extended_metadata.iter().flat_map(|all| &all.extension_data) {
    let Some(content) = data.extension_data.as_ref() else { continue };
    let (Ok(message), Ok(uri)) = (M::Message::parse_from_bytes(&content.value), SpotifyUri::from_uri(&data.entity_uri))
    else {
      continue;
    };
    all.extend(M::parse(&message, &uri).ok().map(|metadata| (data.entity_uri.clone(), metadata)));
  }
  all
}

#[cfg(test)]
mod tests {
  use librespot_metadata::{Album, Track};
  use librespot_protocol::entity_extension_data::EntityExtensionData;
  use librespot_protocol::extended_metadata::EntityExtensionDataArray;
  use librespot_protocol::metadata as proto;
  use protobuf::MessageField;
  use protobuf::well_known_types::any::Any;

  use super::*;

  const ID: &str = "37i9dQZF1DXcBWIGoYBM5M";

  #[test]
  fn asks_for_many_at_once() {
    let uris = ["album", "track", "artist", "show", "episode"]
      .map(|kind| SpotifyUri::from_uri(&format!("spotify:{kind}:{ID}")).unwrap());
    let request = request(&uris).unwrap();
    let asked =
      request.entity_request.iter().map(|one| (one.entity_uri.as_str(), one.query[0].extension_kind.unwrap()));
    let wanted = [
      (format!("spotify:album:{ID}"), ExtensionKind::ALBUM_V4),
      (format!("spotify:track:{ID}"), ExtensionKind::TRACK_V4),
      (format!("spotify:artist:{ID}"), ExtensionKind::ARTIST_V4),
      (format!("spotify:show:{ID}"), ExtensionKind::SHOW_V4),
      (format!("spotify:episode:{ID}"), ExtensionKind::EPISODE_V4),
    ];
    assert!(asked.eq(wanted.iter().map(|(uri, kind)| (uri.as_str(), *kind))));
    assert!(super::request(&[SpotifyUri::from_uri(&format!("spotify:playlist:{ID}")).unwrap()]).is_err());
  }

  #[test]
  fn reads_what_is_there() {
    let mut album = proto::Album::new();
    album.set_gid(vec![7; 16]);
    album.set_name("Slow Tide".into());
    let uri = format!("spotify:album:{ID}");
    let data = |value: Option<Vec<u8>>| EntityExtensionData {
      entity_uri: uri.clone(),
      extension_data: match value {
        Some(value) => MessageField::some(Any { value, ..Default::default() }),
        None => MessageField::none(),
      },
      ..Default::default()
    };
    let extension_data = vec![data(None), data(Some(vec![0xff])), data(Some(album.write_to_bytes().unwrap()))];
    let array = EntityExtensionDataArray { extension_data, ..Default::default() };
    let reply = BatchedExtensionResponse { extended_metadata: vec![array], ..Default::default() };
    let albums: Vec<(String, Album)> = read(&reply);
    assert_eq!(albums.iter().map(|(uri, album)| (uri, album.name.as_str())).collect::<Vec<_>>(), [(&uri, "Slow Tide")]);
    assert!(read::<Track>(&BatchedExtensionResponse::new()).is_empty());
  }

  #[test]
  fn knows_a_refusal() {
    let error = |e: librespot_core::Error| -> Box<dyn Error + Send + Sync> { e.into() };
    assert!(is_refusal(&*error(librespot_core::Error::resource_exhausted("429"))));
    assert!(!is_refusal(&*error(librespot_core::Error::unavailable("no network"))));
    assert!(!is_refusal(&*Box::<dyn Error + Send + Sync>::from("another")));
  }
}
