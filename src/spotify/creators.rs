//! The names of those who made the playlists. Spotify only has them one by one and soon refuses to answer, so they are
//! looked up once and then kept in a file.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

use futures_util::{StreamExt, stream};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};

use librespot_core::Session;
use librespot_core::error::ErrorKind;

use super::is_refusal;
use crate::Res;

const FILE: &str = "creators.json";
/// How long to ask for no more names after a refusal, in seconds.
const PAUSE: i64 = 60;

#[derive(Default, Debug, PartialEq)]
pub struct Creators {
  /// By account, with an empty one for accounts that have none.
  names: HashMap<String, String>,
  /// In seconds since 1970.
  wait_until: i64,
}

impl Creators {
  /// A file that is missing or unreadable is as good as an empty one.
  pub fn load(data: &Path) -> Creators {
    let saved: Value =
      serde_json::from_str(&fs::read_to_string(data.join(FILE)).unwrap_or_default()).unwrap_or_default();
    let names = saved["names"].as_object().into_iter().flatten();
    let names = names.filter_map(|(account, name)| Some((account.clone(), name.as_str()?.to_owned()))).collect();
    Creators { names, wait_until: saved["wait_until"].as_i64().unwrap_or(0) }
  }

  fn save(&self, data: &Path) -> Res<()> {
    let new = data.join(format!("{FILE}.new"));
    fs::write(&new, format!("{:#}\n", json!({ "names": self.names, "wait_until": self.wait_until })))?;
    Ok(fs::rename(&new, data.join(FILE))?)
  }

  /// The name to show, which is never the account.
  pub fn name(&self, account: &str) -> Option<&str> {
    self.names.get(account).map(String::as_str).filter(|name| !name.is_empty())
  }

  /// Looks up the names that are not known yet, and returns whether all are now.
  pub async fn look_up(&mut self, session: &Session, accounts: HashSet<String>, data: &Path) -> bool {
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_secs() as i64);
    let before = (self.names.len(), self.wait_until);
    let all = self.ask(accounts, now, |account| async move { name(session, &account).await }).await;
    if before != (self.names.len(), self.wait_until) {
      // only for show, so no reason to fail
      let _ = self.save(data);
    }
    all
  }

  /// Stops at the first refusal, as asking on only makes it last longer. What is left is for another time.
  async fn ask<F: Future<Output = Res<Option<String>>>>(
    &mut self,
    accounts: HashSet<String>,
    now: i64,
    ask: impl Fn(String) -> F,
  ) -> bool {
    let unknown: Vec<String> = accounts.into_iter().filter(|account| !self.names.contains_key(account)).collect();
    // one that is far off comes from a clock that was wrong
    let waiting = self.wait_until > now && self.wait_until <= now + PAUSE;
    if unknown.is_empty() || waiting {
      return unknown.is_empty();
    }
    let asked = unknown.len();
    let ask = |account: String| {
      let name = ask(account.clone());
      async move { (account, name.await) }
    };
    let mut answers = stream::iter(unknown).map(ask).buffer_unordered(4);
    let (names, wait_until) = (&mut self.names, &mut self.wait_until);
    let mut found = 0;
    let collect = async {
      while let Some((account, name)) = answers.next().await {
        match name {
          Ok(name) => {
            names.insert(account, name.unwrap_or_default());
            found += 1;
          }
          Err(e) if is_refusal(&*e) => {
            *wait_until = now + PAUSE;
            break;
          }
          Err(_) => (),
        }
      }
    };
    // the library waits for this
    let _ = tokio::time::timeout(Duration::from_secs(8), collect).await;
    found == asked
  }
}

/// What someone calls themselves, or nothing if there is no such name or account.
async fn name(session: &Session, account: &str) -> Res<Option<String>> {
  let account = utf8_percent_encode(account, NON_ALPHANUMERIC).to_string();
  let profile: Value = match session.spclient().get_user_profile(&account, None, None).await {
    Ok(reply) => serde_json::from_slice(&reply)?,
    Err(e) if e.kind == ErrorKind::NotFound => return Ok(None),
    Err(e) => return Err(e.into()),
  };
  Ok(profile["name"].as_str().map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned))
}

#[cfg(test)]
mod tests {
  use std::cell::RefCell;

  use super::*;
  use crate::test_folder;

  fn accounts(names: &str) -> HashSet<String> {
    names.split(' ').map(str::to_owned).collect()
  }

  #[tokio::test]
  async fn asks_only_for_new_names() {
    let data = test_folder("asks_only_for_new_names");
    let asked = RefCell::new(Vec::new());
    let ask = |account: String| {
      asked.borrow_mut().push(account.clone());
      async move {
        match account.as_str() {
          "nameless" => Ok(None),
          "offline" => Err("no network".into()),
          account => Ok(Some(account.to_uppercase())),
        }
      }
    };
    let mut creators = Creators::load(&data);
    assert!(creators.ask(accounts("robin nameless"), 0, ask).await);
    assert_eq!((creators.name("robin"), creators.name("nameless"), creators.name("alex")), (Some("ROBIN"), None, None));
    creators.save(&data).unwrap();
    // also after a restart
    let mut again = Creators::load(&data);
    assert_eq!(again, creators);
    asked.borrow_mut().clear();
    assert!(again.ask(accounts("robin nameless"), 0, ask).await);
    assert!(asked.borrow().is_empty());
    assert!(again.ask(accounts("robin alex"), 0, ask).await);
    assert!(!again.ask(accounts("offline"), 0, ask).await);
    assert_eq!((*asked.borrow()).join(" "), "alex offline");
    assert_eq!(again.name("offline"), None);
    fs::write(data.join(FILE), "nonsense").unwrap();
    assert_eq!(Creators::load(&data), Creators::default());
  }

  #[tokio::test]
  async fn waits_after_a_refusal() {
    let count = RefCell::new(0);
    let refuse = |_| {
      *count.borrow_mut() += 1;
      async { Err(librespot_core::Error::resource_exhausted("429").into()) }
    };
    let many: HashSet<String> = (0..50).map(|n| n.to_string()).collect();
    let mut creators = Creators::default();
    assert!(!creators.ask(many.clone(), 1000, refuse).await);
    // those that were already on their way, and no more
    assert!(*count.borrow() <= 4, "{count:?}");
    let before = *count.borrow();
    assert!(!creators.ask(many.clone(), 1059, refuse).await);
    assert_eq!(*count.borrow(), before);
    assert!(creators.ask(many, 1060, |account| async { Ok(Some(account)) }).await);
  }
}
