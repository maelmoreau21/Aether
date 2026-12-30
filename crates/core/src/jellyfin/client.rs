//! The few Jellyfin calls this needs, since version 10.9: Quick Connect, the library and the member's
//! own opinion. Aether calls the address chosen by the administrator and nothing else
//! (`acquisition::transport` pins it); it never sees a Jellyfin password.

use super::rules::{Change, Opinion};
use crate::acquisition::transport::{self, Connection};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const PAGE: usize = 200;
/// A home library is smaller. Bounds the memory a broken server could make us use.
const MAX_ITEMS: usize = 200_000;
/// Identifiers per call: they travel in the address.
const IDS_PER_CALL: usize = 40;
const TICKS: f64 = 10_000_000.0;

#[derive(Debug, PartialEq)]
pub(super) enum Failure {
    /// Unreachable, or an answer that makes no sense: worth trying again later.
    Down,
    /// The link was removed over there: only the member can make it again.
    Denied,
    /// The title is no longer there.
    Gone,
}

impl From<crate::applications::Error> for Failure {
    fn from((_, body): crate::applications::Error) -> Self {
        match body.0["error"].as_str() {
            Some("connection_auth_failed") => Self::Denied,
            Some("remote_content_not_found") => Self::Gone,
            _ => Self::Down,
        }
    }
}

pub(super) struct Server {
    pub(super) connection: Connection,
    /// Names this link in the member's Jellyfin devices.
    pub(super) device: String,
    pub(super) token: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Film,
    Series,
    Episode,
}

/// A title of the member's Jellyfin.
#[derive(Clone, Debug)]
pub(super) struct Item {
    pub(super) id: String,
    pub(super) kind: Kind,
    pub(super) title: String,
    pub(super) year: Option<i64>,
    pub(super) ids: BTreeMap<String, String>,
    pub(super) series: Option<String>,
    pub(super) number: Option<(i64, i64)>,
    pub(super) duration: f64,
    pub(super) opinion: Opinion,
    pub(super) played_at: Option<i64>,
}

pub(super) struct About {
    pub(super) id: String,
    pub(super) name: String,
}

pub(super) struct Grant {
    pub(super) token: String,
    pub(super) user: String,
    pub(super) account: String,
}

/// Received identifiers enter addresses and headers: letters, digits and dashes only.
fn plain(id: &str) -> bool {
    (1..=200).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn text(value: &Value, otherwise: &str) -> String {
    let text: String = value
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    if text.trim().is_empty() {
        otherwise.to_owned()
    } else {
        text.trim().to_owned()
    }
}

impl Server {
    async fn call(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<Value, Failure> {
        let token = self
            .token
            .as_ref()
            .map_or(String::new(), |t| format!(", Token=\"{t}\""));
        let headers = [
            // Since version 12 the case of the fields depends on this header.
            (
                "accept",
                "application/json; profile=\"PascalCase\"".to_owned(),
            ),
            (
                "authorization",
                format!(
                    "MediaBrowser Client=\"Aether\", Device=\"Aether\", DeviceId=\"{}\", Version=\"1\"{token}",
                    self.device
                ),
            ),
        ];
        Ok(transport::send(&self.connection, method, path, query, &headers, body).await?)
    }

    /// Who answers at this address, if it is a Jellyfin recent enough.
    pub(super) async fn about(&self) -> Result<Result<About, &'static str>, Failure> {
        let info = self.call("GET", "System/Info/Public", &[], None).await?;
        let product = info["ProductName"].as_str().unwrap_or_default();
        let Some(id) = info["Id"].as_str().filter(|id| plain(id)) else {
            return Ok(Err("not_jellyfin"));
        };
        if !product.contains("Jellyfin") {
            return Ok(Err("not_jellyfin"));
        }
        if !recent(info["Version"].as_str().unwrap_or_default()) {
            return Ok(Err("jellyfin_too_old"));
        }
        Ok(Ok(About {
            id: id.to_owned(),
            name: text(&info["ServerName"], "Jellyfin"),
        }))
    }

    /// A code to type in Jellyfin, and the secret that will tell whether it was; `None` when the
    /// administrator of that Jellyfin turned Quick Connect off.
    pub(super) async fn ask(&self) -> Result<Option<(String, String)>, Failure> {
        if self.call("GET", "QuickConnect/Enabled", &[], None).await? != true {
            return Ok(None);
        }
        let start = self
            .call("POST", "QuickConnect/Initiate", &[], None)
            .await?;
        match (start["Code"].as_str(), start["Secret"].as_str()) {
            (Some(code), Some(secret)) if plain(code) && code.len() <= 20 && plain(secret) => {
                Ok(Some((code.to_owned(), secret.to_owned())))
            }
            _ => Err(Failure::Down),
        }
    }

    /// `None` until the member types the code. `Failure::Gone` once the code is over.
    pub(super) async fn collect(&self, secret: &str) -> Result<Option<Grant>, Failure> {
        let query = [("secret", secret.to_owned())];
        let state = self
            .call("GET", "QuickConnect/Connect", &query, None)
            .await?;
        if state["Authenticated"] != true {
            return Ok(None);
        }
        let granted = self
            .call(
                "POST",
                "Users/AuthenticateWithQuickConnect",
                &[],
                Some(json!({"Secret": secret})),
            )
            .await?;
        match (
            granted["AccessToken"].as_str(),
            granted["User"]["Id"].as_str(),
        ) {
            (Some(token), Some(user)) if plain(token) && plain(user) => Ok(Some(Grant {
                token: token.to_owned(),
                user: user.to_owned(),
                account: text(&granted["User"]["Name"], "Jellyfin"),
            })),
            _ => Err(Failure::Down),
        }
    }

    /// Gives the access back.
    pub(super) async fn leave(&self) -> Result<(), Failure> {
        self.call("POST", "Sessions/Logout", &[], None)
            .await
            .map(|_| ())
    }

    async fn items(
        &self,
        user: &str,
        limit: usize,
        more: &[(&str, String)],
    ) -> Result<(usize, Vec<Item>), Failure> {
        let mut query = vec![
            ("userId", user.to_owned()),
            ("recursive", "true".to_owned()),
            ("includeItemTypes", "Movie,Series,Episode".to_owned()),
            ("fields", "ProviderIds".to_owned()),
            ("enableUserData", "true".to_owned()),
            ("enableImages", "false".to_owned()),
            ("enableTotalRecordCount", "false".to_owned()),
            ("limit", limit.to_string()),
        ];
        query.extend(more.iter().map(|(k, v)| (*k, v.clone())));
        let answer = self.call("GET", "Items", &query, None).await?;
        let items = answer["Items"]
            .as_array()
            .filter(|items| items.len() <= limit)
            .ok_or(Failure::Down)?;
        Ok((items.len(), items.iter().filter_map(read).collect()))
    }

    /// Every film, series and episode the member sees there.
    pub(super) async fn library(&self, user: &str) -> Result<Vec<Item>, Failure> {
        let mut found = BTreeMap::new();
        let mut order = vec![];
        for page in 0..MAX_ITEMS / PAGE {
            let (count, items) = self
                .items(
                    user,
                    PAGE,
                    &[
                        ("sortBy", "SortName".to_owned()),
                        ("startIndex", (page * PAGE).to_string()),
                    ],
                )
                .await?;
            for item in items {
                if !found.contains_key(&item.id) {
                    order.push(item.id.clone());
                    found.insert(item.id.clone(), item);
                }
            }
            if count < PAGE {
                break;
            }
        }
        Ok(order.iter().filter_map(|id| found.remove(id)).collect())
    }

    /// The titles played last.
    pub(super) async fn recent(&self, user: &str) -> Result<Vec<Item>, Failure> {
        let more = [
            ("sortBy", "DatePlayed".to_owned()),
            ("sortOrder", "Descending".to_owned()),
        ];
        Ok(self.items(user, 50, &more).await?.1)
    }

    pub(super) async fn some(&self, user: &str, ids: &[String]) -> Result<Vec<Item>, Failure> {
        let mut found = vec![];
        for ids in ids.chunks(IDS_PER_CALL) {
            let more = [("ids", ids.join(","))];
            found.extend(self.items(user, IDS_PER_CALL, &more).await?.1);
        }
        Ok(found)
    }

    /// `at`: when it was watched, in seconds.
    pub(super) async fn send(
        &self,
        user: &str,
        item: &str,
        change: &Change,
        at: Option<i64>,
    ) -> Result<(), Failure> {
        let mut query = vec![("userId", user.to_owned())];
        let date = at.and_then(|at| jiff::Timestamp::from_second(at).ok());
        if let Some(watched) = change.watched {
            let mut query = query.clone();
            if watched && let Some(date) = date {
                query.push(("datePlayed", date.to_string()));
            }
            let method = if watched { "POST" } else { "DELETE" };
            self.call(method, &format!("UserPlayedItems/{item}"), &query, None)
                .await?;
        }
        let mut body = json!({});
        if let Some(rating) = change.rating {
            body["Rating"] = json!(rating);
        }
        if let Some(favorite) = change.favorite {
            body["IsFavorite"] = json!(favorite);
        }
        if let Some(position) = change.position {
            body["PlaybackPositionTicks"] = json!((position * TICKS) as i64);
            if position > 0.0
                && let Some(date) = date
            {
                body["LastPlayedDate"] = json!(date.to_string());
            }
        }
        if body != json!({}) {
            let path = format!("UserItems/{item}/UserData");
            self.call("POST", &path, &std::mem::take(&mut query), Some(body))
                .await?;
        }
        Ok(())
    }
}

/// The addresses used here exist since version 10.9.
fn recent(version: &str) -> bool {
    let mut numbers = version.split('.').map(|n| n.parse::<u32>().unwrap_or(0));
    (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0)) >= (10, 9)
}

fn read(value: &Value) -> Option<Item> {
    let int = |name: &str| value[name].as_i64();
    let id = value["Id"].as_str().filter(|id| plain(id))?.to_owned();
    let (kind, series, number) = match value["Type"].as_str()? {
        "Movie" => (Kind::Film, None, None),
        "Series" => (Kind::Series, None, None),
        "Episode" => (
            Kind::Episode,
            Some(
                value["SeriesId"]
                    .as_str()
                    .filter(|id| plain(id))?
                    .to_owned(),
            ),
            // Not recognised yet over there: it will be next time.
            Some((int("ParentIndexNumber")?, int("IndexNumber")?)),
        ),
        _ => return None,
    };
    let ids: BTreeMap<String, String> = value["ProviderIds"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(source, id)| Some((source.to_ascii_lowercase(), id.as_str()?.to_owned())))
        .collect();
    let data = &value["UserData"];
    let seconds = |v: &Value| v.as_f64().filter(|t| *t > 0.0).map_or(0.0, |t| t / TICKS);
    Some(Item {
        id,
        kind,
        title: text(&value["Name"], "?"),
        year: int("ProductionYear"),
        ids: crate::consolidation::normalize_external_ids(&ids),
        series,
        number,
        duration: seconds(&value["RunTimeTicks"]),
        opinion: Opinion {
            // A series is watched through its episodes.
            watched: kind != Kind::Series && data["Played"] == true,
            favorite: data["IsFavorite"] == true,
            rating: data["Rating"]
                .as_f64()
                .map(|r| r.round() as i64)
                .filter(|r| (1..=10).contains(r)),
            position: seconds(&data["PlaybackPositionTicks"]),
        },
        played_at: data["LastPlayedDate"]
            .as_str()
            .and_then(|date| date.parse::<jiff::Timestamp>().ok())
            .map(|date| date.as_second()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_jellyfin_12_answers() {
        let item = read(&json!({
            "Type": "Movie", "Id": "b4439f45b9cdd0127a29fbe8fa7370c4", "Name": "Aurore Boreale", "ProductionYear": 2021,
            "ProviderIds": {"Tmdb": "900001"}, "RunTimeTicks": 9000080000i64,
            "UserData": {"Rating": 7, "PlaybackPositionTicks": 3000000000i64, "IsFavorite": true, "Played": false,
                "LastPlayedDate": "2026-12-01T10:00:00.0000000Z"}
        }))
        .unwrap();
        assert_eq!((item.kind, item.year), (Kind::Film, Some(2021)));
        assert_eq!(item.ids["tmdb"], "900001");
        assert_eq!(item.opinion.position, 300.0);
        assert_eq!(
            (item.opinion.rating, item.opinion.favorite),
            (Some(7), true)
        );
        assert_eq!(item.played_at, Some(1_796_119_200));
        // A removed rating reads 0; an episode without its number cannot be told apart.
        let zero = json!({"Type": "Series", "Id": "a", "UserData": {"Rating": 0, "Played": true}});
        let zero = read(&zero).unwrap();
        assert_eq!((zero.opinion.rating, zero.opinion.watched), (None, false));
        assert!(read(&json!({"Type": "Episode", "Id": "a", "SeriesId": "b"})).is_none());
        assert!(read(&json!({"Type": "Movie", "Id": "../Users"})).is_none());
    }

    #[test]
    fn versions() {
        assert!(recent("10.9.0") && recent("12.4.0") && recent("10.11.6"));
        assert!(!recent("10.8.13") && !recent("4.8") && !recent(""));
    }
}
