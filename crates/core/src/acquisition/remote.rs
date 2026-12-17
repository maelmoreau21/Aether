//! REST adapters; no remote API key or filesystem path originates in a user request.
use super::*;

fn array(value: &Value) -> Result<&Vec<Value>, Error> {
    value
        .as_array()
        .ok_or_else(|| err(StatusCode::BAD_GATEWAY, "invalid_remote_response"))
}
fn external(v: &Value, kind: &str) -> Option<String> {
    match kind {
        "film" => v["tmdbId"].as_i64().map(|v| v.to_string()),
        "series" => v["tvdbId"].as_i64().map(|v| v.to_string()),
        "artist" => v["foreignArtistId"].as_str().map(str::to_owned),
        "album" => v["foreignAlbumId"].as_str().map(str::to_owned),
        _ => None,
    }
}
pub fn title<'a>(v: &'a Value, kind: &str) -> Option<&'a str> {
    if kind == "artist" {
        v["artistName"].as_str()
    } else {
        v["title"].as_str()
    }
}
fn endpoint(kind: &str) -> &str {
    match kind {
        "film" => "movie",
        "series" => "series",
        "artist" => "artist",
        _ => "album",
    }
}
pub async fn search(server: &Server, kind: &str, q: &str) -> Result<Vec<Value>, Error> {
    if kind == "track" {
        let connection = transport::configure("https://musicbrainz.org/", "").await?;
        let result = transport::request(
            &connection,
            "GET",
            "ws/2/recording",
            &[
                ("query", q.into()),
                ("fmt", "json".into()),
                ("limit", "25".into()),
            ],
            None,
        )
        .await?;
        let values = result["recordings"]
            .as_array()
            .ok_or_else(|| err(StatusCode::BAD_GATEWAY, "invalid_remote_response"))?;
        return Ok(values.iter().filter_map(|v|{
            let runtime = v["length"].as_u64().filter(|ms| *ms > 0).map(|ms| (ms / 60_000).max(1) as i64);
            Some(json!({"kind":"track","title":v["title"].as_str()?,"externalId":v["id"].as_str()?,"externalProvider":"musicbrainz","serverId":server.id,"artist":v["artist-credit"][0]["name"],"album":v["releases"][0]["title"],"year":v["first-release-date"].as_str().and_then(|d|d.get(..4)).and_then(|y|y.parse::<i64>().ok()),"runtime":runtime,"acquisitionSupported":true}))
        }).collect());
    }
    let results = server
        .call(
            "GET",
            &format!("{}/lookup", endpoint(kind)),
            &[("term", q.into())],
            None,
        )
        .await?;
    Ok(array(&results)?
        .iter()
        .take(50)
        .filter_map(|v| {
            let mut result = json!({"kind":kind,"title":title(v,kind)?,"externalId":external(v,kind)?,
                "externalProvider":match kind{"film"=>"tmdb","series"=>"tvdb",_=>"musicbrainz"},
                "serverId":server.id});
            describe(&mut result, v, kind);
            Some(result)
        })
        .collect())
}
/// Lists an artist's albums from Lidarr (when already tracked) or MusicBrainz release-groups.
pub async fn artist_albums(server: &Server, external_id: &str) -> Result<Vec<Value>, Error> {
    if uuid::Uuid::parse_str(external_id).is_err() {
        return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "invalid_external_id"));
    }
    let existing = server
        .call(
            "GET",
            "artist",
            &[("foreignArtistId", external_id.into())],
            None,
        )
        .await
        .ok()
        .and_then(|v| v.as_array().cloned())
        .and_then(|arr| {
            arr.into_iter()
                .find(|a| a["foreignArtistId"].as_str() == Some(external_id))
        })
        .and_then(|a| a["id"].as_i64().filter(|id| *id > 0));
    let mut items: Vec<Value> = if let Some(lidarr_id) = existing {
        let albums = server
            .call("GET", "album", &[("artistId", lidarr_id.to_string())], None)
            .await?;
        array(&albums)?
            .iter()
            .filter_map(|a| {
                let id = a["foreignAlbumId"]
                    .as_str()
                    .filter(|s| uuid::Uuid::parse_str(s).is_ok())?;
                let title = a["title"].as_str().filter(|s| !s.trim().is_empty())?;
                let year = a["releaseDate"]
                    .as_str()
                    .and_then(|d| d.get(..4)?.parse::<i64>().ok())
                    .filter(|y| (1800..=3000).contains(y));
                let album_type = a["albumType"].as_str().unwrap_or("Album");
                Some(json!({
                    "id": id,
                    "title": title,
                    "year": year,
                    "albumType": album_type,
                    "onServer": true,
                    "monitored": a["monitored"].as_bool().unwrap_or(false),
                }))
            })
            .collect()
    } else {
        let connection = transport::configure("https://musicbrainz.org/", "").await?;
        let result = transport::request(
            &connection,
            "GET",
            "ws/2/release-group",
            &[
                ("artist", external_id.into()),
                ("fmt", "json".into()),
                ("limit", "100".into()),
            ],
            None,
        )
        .await?;
        let groups = result["release-groups"]
            .as_array()
            .ok_or_else(|| err(StatusCode::BAD_GATEWAY, "invalid_remote_response"))?;
        groups
            .iter()
            .filter_map(|rg| {
                let id = rg["id"]
                    .as_str()
                    .filter(|s| uuid::Uuid::parse_str(s).is_ok())?;
                let title = rg["title"].as_str().filter(|s| !s.trim().is_empty())?;
                let year = rg["first-release-date"]
                    .as_str()
                    .and_then(|d| d.get(..4)?.parse::<i64>().ok())
                    .filter(|y| (1800..=3000).contains(y));
                let album_type = rg["primary-type"].as_str().unwrap_or("Album");
                Some(json!({
                    "id": id,
                    "title": title,
                    "year": year,
                    "albumType": album_type,
                    "onServer": false,
                    "monitored": false,
                }))
            })
            .collect()
    };
    items.sort_by(|a, b| {
        let ya = a["year"].as_i64().unwrap_or(0);
        let yb = b["year"].as_i64().unwrap_or(0);
        yb.cmp(&ya).then_with(|| {
            a["title"]
                .as_str()
                .unwrap_or("")
                .cmp(b["title"].as_str().unwrap_or(""))
        })
    });
    Ok(items)
}
/// A poster path that can only name an image file on a fixed artwork host.
pub fn valid_poster_path(path: &str) -> bool {
    path.len() <= 200
        && path.starts_with('/')
        && !path.contains("..")
        && !path.contains("//")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))
        && path.rsplit('.').next().is_some_and(|ext| {
            ext.eq_ignore_ascii_case("jpg")
                || ext.eq_ignore_ascii_case("jpeg")
                || ext.eq_ignore_ascii_case("png")
                || ext.eq_ignore_ascii_case("webp")
        })
}
/// The artwork source and path of a lookup result's poster, when it is hosted by one of the
/// fixed providers (TMDB for films, TheTVDB for series).
pub(super) fn poster_source(v: &Value) -> Option<(&'static str, String)> {
    let address = v["remotePoster"].as_str().or_else(|| {
        let images = v["images"].as_array()?;
        let poster = images
            .iter()
            .find(|image| {
                image["coverType"].as_str().is_some_and(|c| {
                    c.eq_ignore_ascii_case("poster") || c.eq_ignore_ascii_case("cover")
                })
            })
            .or_else(|| {
                images.iter().find(|image| {
                    image["coverType"]
                        .as_str()
                        .is_some_and(|c| c.eq_ignore_ascii_case("fanart"))
                })
            })?;
        poster["remoteUrl"]
            .as_str()
            .or_else(|| poster["url"].as_str())
    })?;
    let url = url::Url::parse(address).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let found = match url.host_str()? {
        "image.tmdb.org" => {
            let (_size, rest) = url.path().strip_prefix("/t/p/")?.split_once('/')?;
            ("tmdb", format!("/{rest}"))
        }
        "artworks.thetvdb.com" | "thetvdb.com" => {
            let path = url.path().strip_prefix("/banners").unwrap_or(url.path());
            ("tvdb", path.to_owned())
        }
        "assets.fanart.tv" => ("fanart", url.path().to_owned()),
        _ => return None,
    };
    valid_poster_path(&found.1).then_some(found)
}
/// Bounded, display-only facts from a lookup result. Remote image URLs are not
/// forwarded: the interface only loads images served by Aether. A poster is reduced to a fixed
/// artwork source and a plain path that `GET /requests/poster` can fetch and re-serve.
fn describe(result: &mut Value, v: &Value, kind: &str) {
    let text = |value: &Value, max: usize| {
        value.as_str().map(|s| {
            s.chars()
                .filter(|c| !c.is_control() || *c == '\n')
                .take(max)
                .collect::<String>()
        })
    };
    let year = v["year"]
        .as_i64()
        .filter(|y| (1800..=3000).contains(y))
        .or_else(|| {
            v["releaseDate"]
                .as_str()
                .and_then(|d| d.get(..4)?.parse().ok())
                .filter(|y: &i64| (1800..=3000).contains(y))
        });
    result["year"] = json!(year);
    result["summary"] = json!(text(&v["overview"], 600));
    let genres: Vec<String> = v["genres"]
        .as_array()
        .map(|g| g.iter().filter_map(|g| text(g, 40)).take(3).collect())
        .unwrap_or_default();
    result["genres"] = json!(genres);
    result["runtime"] = json!(v["runtime"].as_i64().filter(|m| (1..=2000).contains(m)));
    // A positive id means the item is already tracked by this server.
    result["onServer"] = json!(v["id"].as_i64().is_some_and(|id| id > 0));
    if matches!(kind, "film" | "series" | "artist" | "album")
        && let Some((source, path)) = poster_source(v)
    {
        result["poster"] = json!({"src":source,"path":path});
    }
    match kind {
        "series" => {
            let mut seasons: Vec<Value> = v["seasons"]
                .as_array()
                .map(|seasons| {
                    seasons
                        .iter()
                        .filter_map(|s| {
                            let number = s["seasonNumber"]
                                .as_i64()
                                .filter(|n| (0..=10000).contains(n))?;
                            let episodes = s["statistics"]["totalEpisodeCount"]
                                .as_i64()
                                .filter(|n| *n > 0 && *n <= 100000);
                            Some(json!({"number":number,"episodes":episodes}))
                        })
                        .take(200)
                        .collect()
                })
                .unwrap_or_default();
            seasons.sort_by_key(|s| s["number"].as_i64());
            result["seasons"] = json!(seasons);
            result["network"] = json!(text(&v["network"], 80));
            result["ended"] = json!(v["ended"].as_bool());
        }
        "album" => {
            result["artist"] = json!(text(&v["artist"]["artistName"], 200));
            result["albumType"] = json!(text(&v["albumType"], 40));
        }
        "artist" => {
            result["artistType"] = json!(text(&v["artistType"], 40));
        }
        _ => {}
    }
}
pub async fn lookup(server: &Server, input: &RequestInput) -> Result<Value, Error> {
    if input.kind == "track" {
        if uuid::Uuid::parse_str(&input.external_id).is_err() {
            return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "invalid_external_id"));
        }
        let connection = transport::configure("https://musicbrainz.org/", "").await?;
        return transport::request(
            &connection,
            "GET",
            &format!("ws/2/recording/{}", input.external_id),
            &[("fmt", "json".into())],
            None,
        )
        .await;
    }
    let prefix = if matches!(input.kind.as_str(), "artist" | "album") {
        "lidarr"
    } else {
        input.external_provider.as_str()
    };
    let result = server
        .call(
            "GET",
            &format!("{}/lookup", endpoint(&input.kind)),
            &[("term", format!("{prefix}:{}", input.external_id))],
            None,
        )
        .await?;
    array(&result)?
        .iter()
        .find(|v| {
            if input.kind == "series" && input.external_provider == "tmdb" {
                v["tmdbId"]
                    .as_i64()
                    .is_some_and(|n| n.to_string() == input.external_id)
            } else {
                external(v, &input.kind).as_deref() == Some(input.external_id.as_str())
            }
        })
        .cloned()
        .ok_or_else(|| err(StatusCode::UNPROCESSABLE_ENTITY, "remote_content_not_found"))
}

fn remote_id(value: &Value) -> Result<String, Error> {
    value["id"]
        .as_i64()
        .filter(|v| *v > 0)
        .map(|v| v.to_string())
        .ok_or_else(|| err(StatusCode::BAD_GATEWAY, "invalid_remote_id"))
}
/// A connection can have been reconfigured after a terminal failure. Never reuse
/// its numeric object id without checking the external identity at that endpoint.
pub async fn verify_identity(server: &Server, input: &RequestInput, id: &str) -> Result<(), Error> {
    let number = id
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| err(StatusCode::BAD_GATEWAY, "invalid_remote_id"))?;
    let value = server
        .call(
            "GET",
            &format!("{}/{number}", endpoint(&input.kind)),
            &[],
            None,
        )
        .await?;
    let identity = if input.kind == "series" && input.external_provider == "tmdb" {
        value["tmdbId"].as_i64().map(|id| id.to_string())
    } else {
        external(&value, &input.kind)
    };
    if identity.as_deref() != Some(input.external_id.as_str()) {
        return Err(err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "remote_content_identity_changed",
        ));
    }
    Ok(())
}
pub async fn find(
    server: &Server,
    input: &RequestInput,
    canonical: &Value,
) -> Result<Option<Value>, Error> {
    let query = match input.kind.as_str() {
        "film" => vec![("tmdbId", input.external_id.clone())],
        "series" => vec![("tvdbId", canonical["tvdbId"].to_string())],
        "artist" => vec![("foreignArtistId", input.external_id.clone())],
        "album" => vec![("foreignAlbumId", input.external_id.clone())],
        _ => return Ok(None),
    };
    let result = server
        .call("GET", endpoint(&input.kind), &query, None)
        .await?;
    Ok(array(&result)?
        .iter()
        .find(|v| {
            if input.kind == "series" {
                v["tvdbId"] == canonical["tvdbId"]
            } else {
                external(v, &input.kind) == external(canonical, &input.kind)
            }
        })
        .cloned())
}
/// Ensure one remote object, first reconciling by canonical identity after an uncertain response.
pub async fn ensure(
    server: &Server,
    input: &RequestInput,
    canonical: &Value,
) -> Result<String, Error> {
    if let Some(existing) = find(server, input, canonical).await? {
        return remote_id(&existing);
    }
    let mut body = canonical.clone();
    let single = body["_singleRecordingId"].is_string();
    let single_release = body["_singleReleaseId"].as_str().map(str::to_owned);
    body.as_object_mut()
        .ok_or_else(|| err(StatusCode::BAD_GATEWAY, "invalid_remote_response"))?
        .remove("id");
    if let Some(object) = body.as_object_mut() {
        object.remove("_singleRecordingId");
        object.remove("_singleReleaseId");
    }
    let settings = server.settings();
    let is_anime = input.kind == "series"
        && (settings.series_type == "anime"
            || canonical["seriesType"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("anime"))
            || canonical["genres"].as_array().is_some_and(|genres| {
                genres
                    .iter()
                    .any(|g| g.as_str().is_some_and(|s| s.eq_ignore_ascii_case("anime")))
            }));
    let quality_profile_id = input.quality_profile_id.unwrap_or_else(|| {
        if is_anime {
            settings
                .anime_quality_profile_id
                .unwrap_or(server.quality_profile_id)
        } else {
            server.quality_profile_id
        }
    });
    let root_folder = if is_anime {
        settings
            .anime_root_folder
            .as_deref()
            .unwrap_or(&server.root_folder)
    } else {
        &server.root_folder
    };
    body["rootFolderPath"] = json!(root_folder);
    body["qualityProfileId"] = json!(quality_profile_id);
    body["monitored"] = json!(!single);
    if single {
        body["anyReleaseOk"] = json!(false);
        if let Some(releases) = body["releases"].as_array_mut() {
            for release in releases {
                release["monitored"] =
                    json!(release["foreignReleaseId"].as_str() == single_release.as_deref());
            }
        }
    }
    match input.kind.as_str() {
        "film" => {
            body["minimumAvailability"] = json!(settings.minimum_availability);
            if !settings.tags.is_empty() {
                body["tags"] = json!(settings.tags);
            }
            body["addOptions"] = json!({"searchForMovie":false});
        }
        "series" => {
            body["seasonFolder"] = json!(settings.season_folder);
            body["seriesType"] = json!(if is_anime {
                "anime"
            } else {
                settings.series_type.as_str()
            });
            let lang_id = if is_anime {
                settings
                    .anime_language_profile_id
                    .or(settings.language_profile_id)
            } else {
                settings.language_profile_id
            };
            if let Some(lang_id) = lang_id {
                body["languageProfileId"] = json!(lang_id);
            }
            let tags = if is_anime && !settings.anime_tags.is_empty() {
                &settings.anime_tags
            } else {
                &settings.tags
            };
            if !tags.is_empty() {
                body["tags"] = json!(tags);
            }
            body["monitorNewItems"] = json!(if input.monitor_future { "all" } else { "none" });
            body["addOptions"] = json!({"monitor":"none","searchForMissingEpisodes":false,"searchForCutoffUnmetEpisodes":false});
            if let Some(seasons) = body["seasons"].as_array_mut() {
                for season in seasons {
                    season["monitored"] = json!(false);
                }
            }
        }
        "artist" => {
            body["metadataProfileId"] = json!(server.metadata_profile_id);
            body["monitorNewItems"] = json!(if input.monitor_future {
                "all"
            } else {
                settings.monitor_new_items.as_str()
            });
            if !settings.tags.is_empty() {
                body["tags"] = json!(settings.tags);
            }
            body["addOptions"] = json!({"monitor":"none","albumsToMonitor":input.album_ids,"searchForMissingAlbums":false});
        }
        "album" => {
            let mut artist = body["artist"].clone();
            artist["rootFolderPath"] = json!(server.root_folder);
            artist["qualityProfileId"] = json!(quality_profile_id);
            artist["metadataProfileId"] = json!(server.metadata_profile_id);
            artist["monitored"] = json!(true);
            artist["monitorNewItems"] = json!(settings.monitor_new_items.as_str());
            if !settings.tags.is_empty() {
                artist["tags"] = json!(settings.tags);
            }
            artist["addOptions"] = json!({"monitor":"none","albumsToMonitor":[input.external_id],"searchForMissingAlbums":false});
            body["artist"] = artist;
            body["addOptions"] = json!({"searchForNewAlbum":false});
        }
        _ => return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "track_not_supported")),
    }
    let result = server
        .call("POST", endpoint(&input.kind), &[], Some(body))
        .await?;
    remote_id(&result)
}

/// Invoked once after a durable search-intent marker; a lost response is never blindly replayed.
pub async fn monitor_future(server: &Server, input: &RequestInput, id: &str) -> Result<(), Error> {
    if input.monitor_future && matches!(input.kind.as_str(), "series" | "artist") {
        let mut value = server
            .call("GET", &format!("{}/{id}", endpoint(&input.kind)), &[], None)
            .await?;
        value["monitored"] = json!(true);
        value["monitorNewItems"] = json!("all");
        server
            .call(
                "PUT",
                &format!("{}/{id}", endpoint(&input.kind)),
                &[],
                Some(value),
            )
            .await?;
    }
    Ok(())
}
/// Invoked once after a durable search-intent marker; a lost response is never blindly replayed.
pub async fn search_missing(server: &Server, input: &RequestInput, id: &str) -> Result<(), Error> {
    let number = id
        .parse::<i64>()
        .map_err(|_| err(StatusCode::BAD_GATEWAY, "invalid_remote_id"))?;
    let should_search = server.settings().search_on_add;
    match input.kind.as_str() {
        "film" => {
            if should_search {
                server
                    .call(
                        "POST",
                        "command",
                        &[],
                        Some(json!({"name":"MoviesSearch","movieIds":[number]})),
                    )
                    .await?;
            }
        }
        "series" => {
            let mut series = server
                .call("GET", &format!("series/{number}"), &[], None)
                .await?;
            if let Some(seasons) = series["seasons"].as_array_mut() {
                for season in seasons {
                    let n = season["seasonNumber"].as_i64().unwrap_or(-1);
                    let selected = input.seasons.contains(&n)
                        || (input.seasons.is_empty() && input.episodes.is_empty());
                    if selected {
                        season["monitored"] = json!(true);
                    }
                }
            }
            series["monitored"] = json!(true);
            if input.monitor_future {
                series["monitorNewItems"] = json!("all");
            }
            server
                .call("PUT", &format!("series/{number}"), &[], Some(series))
                .await?;
            if !input.episodes.is_empty() {
                let episodes = server
                    .call("GET", "episode", &[("seriesId", id.into())], None)
                    .await?;
                let ids: Vec<_> = array(&episodes)?
                    .iter()
                    .filter(|e| {
                        input.episodes.iter().any(|s| {
                            e["seasonNumber"].as_i64() == Some(s.season)
                                && e["episodeNumber"].as_i64() == Some(s.episode)
                        })
                    })
                    .filter_map(|e| e["id"].as_i64())
                    .collect();
                if ids.len() != input.episodes.len() {
                    return Err(err(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "requested_episode_not_found",
                    ));
                }
                server
                    .call(
                        "PUT",
                        "episode/monitor",
                        &[],
                        Some(json!({"episodeIds":ids,"monitored":true})),
                    )
                    .await?;
                if should_search {
                    server
                        .call(
                            "POST",
                            "command",
                            &[],
                            Some(json!({"name":"EpisodeSearch","episodeIds":ids})),
                        )
                        .await?;
                }
            }
            if should_search && input.seasons.is_empty() && input.episodes.is_empty() {
                server
                    .call(
                        "POST",
                        "command",
                        &[],
                        Some(json!({"name":"SeriesSearch","seriesId":number})),
                    )
                    .await?;
            }
            if should_search {
                for season in &input.seasons {
                    server
                        .call(
                            "POST",
                            "command",
                            &[],
                            Some(
                                json!({"name":"SeasonSearch","seriesId":number,"seasonNumber":season}),
                            ),
                        )
                        .await?;
                }
            }
        }
        "album" => {
            server
                .call(
                    "PUT",
                    "album/monitor",
                    &[],
                    Some(json!({"albumIds":[number],"monitored":true})),
                )
                .await?;
            if should_search {
                server
                    .call(
                        "POST",
                        "command",
                        &[],
                        Some(json!({"name":"AlbumSearch","albumIds":[number]})),
                    )
                    .await?;
            }
        }
        "artist" => {
            let mut artist = server
                .call("GET", &format!("artist/{number}"), &[], None)
                .await?;
            artist["monitored"] = json!(true);
            if input.monitor_future {
                artist["monitorNewItems"] = json!("all");
            }
            server
                .call("PUT", &format!("artist/{number}"), &[], Some(artist))
                .await?;
            if !input.album_ids.is_empty() {
                let albums = server
                    .call("GET", "album", &[("artistId", id.into())], None)
                    .await?;
                let ids: Vec<_> = array(&albums)?
                    .iter()
                    .filter(|a| {
                        a["foreignAlbumId"]
                            .as_str()
                            .is_some_and(|s| input.album_ids.iter().any(|id| id == s))
                    })
                    .filter_map(|a| a["id"].as_i64())
                    .collect();
                if ids.len() != input.album_ids.len() {
                    return Err(err(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "requested_album_not_found",
                    ));
                }
                server
                    .call(
                        "PUT",
                        "album/monitor",
                        &[],
                        Some(json!({"albumIds":ids,"monitored":true})),
                    )
                    .await?;
                if should_search {
                    server
                        .call(
                            "POST",
                            "command",
                            &[],
                            Some(json!({"name":"AlbumSearch","albumIds":ids})),
                        )
                        .await?;
                }
            }
        }
        _ => return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "track_not_supported")),
    }
    Ok(())
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub percent: f64,
    pub total_bytes: u64,
    pub remaining_bytes: u64,
    pub status: String,
    pub timeleft: Option<String>,
    pub items: usize,
}
pub struct Progress {
    pub paths: Vec<String>,
    pub expected: usize,
    pub imported: bool,
    pub download: Option<DownloadProgress>,
}
async fn queue_progress(server: &Server, kind: &str, id: &str) -> Option<DownloadProgress> {
    let param = match kind {
        "film" => ("movieId", id.to_owned()),
        "series" => ("seriesId", id.to_owned()),
        "artist" => ("artistId", id.to_owned()),
        "album" => ("albumIds", id.to_owned()),
        _ => return None,
    };
    let value = server
        .call("GET", "queue/details", &[param], None)
        .await
        .ok()?;
    let items = value.as_array()?;
    if items.is_empty() {
        return None;
    }
    let mut total_bytes: u64 = 0;
    let mut remaining_bytes: u64 = 0;
    let mut status = String::new();
    let mut timeleft = None;
    for item in items {
        let size = item["size"].as_f64().unwrap_or(0.0).max(0.0) as u64;
        let left = item["sizeleft"].as_f64().unwrap_or(0.0).max(0.0) as u64;
        total_bytes = total_bytes.saturating_add(size);
        remaining_bytes = remaining_bytes.saturating_add(left);
        if status.is_empty() {
            status = item["trackedDownloadState"]
                .as_str()
                .or_else(|| item["status"].as_str())
                .unwrap_or("downloading")
                .to_owned();
        }
        if timeleft.is_none()
            && let Some(t) = item["timeleft"].as_str().filter(|s| !s.trim().is_empty())
        {
            timeleft = Some(t.to_owned());
        }
    }
    let percent = if total_bytes > 0 {
        let done = total_bytes.saturating_sub(remaining_bytes) as f64;
        ((done / total_bytes as f64) * 1000.0).round() / 10.0
    } else {
        0.0
    };
    Some(DownloadProgress {
        percent: percent.clamp(0.0, 100.0),
        total_bytes,
        remaining_bytes,
        status: if status.is_empty() {
            "downloading".into()
        } else {
            status
        },
        timeleft,
        items: items.len(),
    })
}
fn paths_from(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v["path"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}
pub async fn progress(server: &Server, input: &RequestInput, id: &str) -> Result<Progress, Error> {
    let number = id
        .parse::<i64>()
        .map_err(|_| err(StatusCode::BAD_GATEWAY, "invalid_remote_id"))?;
    match input.kind.as_str() {
        "film" => {
            let movie = server
                .call("GET", &format!("movie/{number}"), &[], None)
                .await?;
            let paths = movie["movieFile"]["path"]
                .as_str()
                .map(|s| vec![s.into()])
                .unwrap_or_default();
            let imported = movie["hasFile"] == true;
            let download = if imported {
                None
            } else {
                queue_progress(server, "film", id).await
            };
            Ok(Progress {
                paths,
                expected: 1,
                imported,
                download,
            })
        }
        "series" => {
            let episodes = server
                .call("GET", "episode", &[("seriesId", id.into())], None)
                .await?;
            let selected: Vec<_> = array(&episodes)?
                .iter()
                .filter(|e| {
                    input
                        .seasons
                        .contains(&e["seasonNumber"].as_i64().unwrap_or(-1))
                        || input.episodes.iter().any(|s| {
                            e["seasonNumber"].as_i64() == Some(s.season)
                                && e["episodeNumber"].as_i64() == Some(s.episode)
                        })
                        || (input.seasons.is_empty() && input.episodes.is_empty())
                })
                .collect();
            let files = server
                .call("GET", "episodefile", &[("seriesId", id.into())], None)
                .await?;
            let paths = array(&files)?
                .iter()
                .filter(|file| selected.iter().any(|e| e["episodeFileId"] == file["id"]))
                .filter_map(|v| v["path"].as_str().map(str::to_owned))
                .collect();
            let imported = !selected.is_empty()
                && selected.iter().all(|e| {
                    e["hasFile"] == true && e["episodeFileId"].as_i64().is_some_and(|id| id > 0)
                });
            let expected = if imported {
                selected
                    .iter()
                    .filter_map(|e| e["episodeFileId"].as_i64())
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
            } else {
                selected.len()
            };
            let download = if imported {
                None
            } else {
                queue_progress(server, "series", id).await
            };
            Ok(Progress {
                paths,
                expected: expected.max(1),
                imported,
                download,
            })
        }
        "album" => {
            let album = server
                .call("GET", &format!("album/{number}"), &[], None)
                .await?;
            let files = server
                .call("GET", "trackfile", &[("albumId", id.into())], None)
                .await?;
            let expected = album["statistics"]["trackCount"].as_u64().unwrap_or(0) as usize;
            let paths = paths_from(&files);
            let imported = expected > 0 && paths.len() >= expected;
            let download = if imported {
                None
            } else {
                queue_progress(server, "album", id).await
            };
            Ok(Progress {
                imported,
                expected: expected.max(1),
                paths,
                download,
            })
        }
        "artist" => {
            let albums = server
                .call("GET", "album", &[("artistId", id.into())], None)
                .await?;
            let selected: Vec<_> = array(&albums)?
                .iter()
                .filter(|a| {
                    a["foreignAlbumId"]
                        .as_str()
                        .is_some_and(|s| input.album_ids.iter().any(|id| id == s))
                })
                .collect();
            let mut paths = vec![];
            let mut expected = 0;
            for album in selected {
                let album_id = album["id"]
                    .as_i64()
                    .ok_or_else(|| err(StatusCode::BAD_GATEWAY, "invalid_remote_id"))?;
                let files = server
                    .call(
                        "GET",
                        "trackfile",
                        &[("albumId", album_id.to_string())],
                        None,
                    )
                    .await?;
                paths.extend(paths_from(&files));
                expected += album["statistics"]["trackCount"].as_u64().unwrap_or(0) as usize;
            }
            let imported = expected > 0 && paths.len() >= expected;
            let download = if imported {
                None
            } else {
                queue_progress(server, "artist", id).await
            };
            Ok(Progress {
                imported,
                expected: expected.max(1),
                paths,
                download,
            })
        }
        _ => Err(err(StatusCode::UNPROCESSABLE_ENTITY, "track_not_supported")),
    }
}
