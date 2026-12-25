//! Titles of an online service, for what the library does not hold (see `extensions::online_music`).
//!
//! They are never catalogued: no favourite, playlist, lyrics or statistics. The Core relays sound
//! and covers as they are, without storing or converting them.
use super::*;
use crate::extensions::online_music::{Provider, providers, valid_id};
use axum::http::{HeaderValue, header};

const MAX_COVER: usize = 5 * 1024 * 1024;
/// Longest silence of a service that was asked for more sound.
const STALLED: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Deserialize)]
pub(super) struct Search {
    #[serde(default)]
    q: String,
}

/// Music libraries the account can read. Without one, it has no access to online titles either.
async fn readable_libraries(
    auth: &AuthState,
    actor: &crate::auth::Authenticated,
) -> Result<Vec<String>, StatusCode> {
    let libraries: Vec<String> = query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT l.id {MUSIC_LIBRARY_ACCESS} ORDER BY l.id LIMIT 100"
    )))
    .bind(&actor.user.id)
    .bind(actor.user.role.as_str())
    .bind(&actor.user.id)
    .fetch_all(&auth.store.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if libraries.is_empty() {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(libraries)
}

/// `GET /api/v1/music/online?q=…`: what each online service knows. One that fails says so and
/// does not hide the others; no service at all is an empty list.
pub(super) async fn search(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(input): Query<Search>,
) -> Result<Json<Value>, StatusCode> {
    let actor = auth.authenticate(&headers).await?;
    let words = input.q.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.len() > 256 || words.chars().count() < 2 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let libraries = readable_libraries(&auth, &actor).await?;
    let user = &actor.user.id;
    let found = providers(&auth, user, &libraries, None)
        .await
        .map_err(|(status, _)| status)?;
    let answers = futures_util::future::join_all(found.iter().map(|provider| async {
        let (items, failed) = match provider.search(&auth, user, &words).await {
            Ok(tracks) => (tracks, false),
            Err((status, body)) => {
                eprintln!(
                    "Online music search failed: {} answered {status} ({})",
                    provider.id(),
                    body.0["error"].as_str().unwrap_or("unknown")
                );
                (Vec::new(), true)
            }
        };
        let items: Vec<Value> = items
            .into_iter()
            .map(|track| {
                let address = format!("/api/v1/music/online/{}/{}", provider.id(), track.id);
                json!({
                    "id": track.id,
                    "title": track.title,
                    "artist": track.artist,
                    "album": track.album,
                    "duration": track.duration,
                    "contentUrl": format!("{address}/content"),
                    "coverUrl": track.cover_url.map(|_| format!("{address}/cover")),
                    "pageUrl": track.page_url,
                })
            })
            .collect();
        json!({"id":provider.id(),"name":provider.name(),"failed":failed,"items":items})
    }))
    .await;
    Ok(Json(json!({"providers":answers})))
}

/// The service, checked at every request: disabling the extension stops its titles.
async fn provider(
    auth: &AuthState,
    actor: &crate::auth::Authenticated,
    provider: &str,
    id: &str,
) -> Result<Provider, StatusCode> {
    if !valid_id(provider) || !valid_id(id) {
        return Err(StatusCode::NOT_FOUND);
    }
    let libraries = readable_libraries(auth, actor).await?;
    providers(auth, &actor.user.id, &libraries, Some(provider))
        .await
        .map_err(|(status, _)| status)?
        .pop()
        .ok_or(StatusCode::NOT_FOUND)
}

pub(super) async fn content(
    State(auth): State<AuthState>,
    Path((service, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let actor = auth.authenticate(&headers).await?;
    let service = provider(&auth, &actor, &service, &id).await?;
    let answer = service
        .stream(&auth, &actor.user.id, &id, headers.get(header::RANGE))
        .await
        .map_err(|(status, _)| status)?;
    relay_sound(answer, STALLED)
}

/// The sound as the service sends it, partial answers included. It always leaves as audio: a page
/// or a script never comes out under the address of the Core.
fn relay_sound(
    answer: reqwest::Response,
    stalled: std::time::Duration,
) -> Result<Response, StatusCode> {
    let status = match answer.status().as_u16() {
        200 => StatusCode::OK,
        206 => StatusCode::PARTIAL_CONTENT,
        416 => return Err(StatusCode::RANGE_NOT_SATISFIABLE),
        401 | 403 | 404 | 410 | 451 => return Err(StatusCode::NOT_FOUND),
        429 | 503 => return Err(StatusCode::SERVICE_UNAVAILABLE),
        _ => return Err(StatusCode::BAD_GATEWAY),
    };
    let kind = answer
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let kind = match kind.split(';').next().unwrap_or_default().trim() {
        // Some storage hosts do not name what they hold. Players look at the sound itself.
        "application/octet-stream" | "binary/octet-stream" => "audio/mpeg",
        kind if kind.starts_with("audio/") => kind,
        _ => return Err(StatusCode::BAD_GATEWAY),
    };
    let mut response = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, kind);
    for name in [
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
    ] {
        if let Some(value) = answer.headers().get(&name) {
            response = response.header(name, value);
        }
    }
    // The clock only runs while the listener wants more: a paused title waits as long as needed.
    let sound = futures_util::stream::try_unfold(answer, move |mut answer| async move {
        let chunk = tokio::time::timeout(stalled, answer.chunk())
            .await
            .map_err(std::io::Error::other)?
            .map_err(std::io::Error::other)?;
        Ok::<_, std::io::Error>(chunk.map(|chunk| (chunk, answer)))
    });
    response
        .header(header::CACHE_CONTROL, "private, no-store")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(axum::body::Body::from_stream(sound))
        .map_err(|_| StatusCode::BAD_GATEWAY)
}

pub(super) async fn cover(
    State(auth): State<AuthState>,
    Path((service, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let actor = auth.authenticate(&headers).await?;
    let service = provider(&auth, &actor, &service, &id).await?;
    let answer = service
        .cover(&auth, &actor.user.id, &id)
        .await
        .map_err(|(status, _)| status)?;
    tokio::time::timeout(std::time::Duration::from_secs(20), relay_cover(answer))
        .await
        .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
}

async fn relay_cover(mut answer: reqwest::Response) -> Result<Response, StatusCode> {
    if !answer.status().is_success() {
        return Err(StatusCode::NOT_FOUND);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = answer.chunk().await.map_err(|_| StatusCode::BAD_GATEWAY)? {
        if chunk.len() > MAX_COVER - bytes.len() {
            return Err(StatusCode::BAD_GATEWAY);
        }
        bytes.extend_from_slice(&chunk);
    }
    // The bytes decide, not what the service calls them.
    let format = image::guess_format(&bytes)
        .ok()
        .filter(|format| {
            matches!(
                format,
                image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP
            )
        })
        .ok_or(StatusCode::BAD_GATEWAY)?;
    let mut response = Response::new(axum::body::Body::from(bytes));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(format.to_mime_type()),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;
    use http_body_util::BodyExt;

    /// A service on this machine: `open` only reaches public addresses, the relays do not care.
    async fn service() -> String {
        let png = {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(2, 2)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            bytes.into_inner()
        };
        let app = Router::new()
            .route(
                "/song",
                get(|headers: HeaderMap| async move {
                    if headers.contains_key(header::RANGE) {
                        (
                            StatusCode::PARTIAL_CONTENT,
                            [
                                ("content-type", "audio/mpeg"),
                                ("content-range", "bytes 2-4/10"),
                                ("accept-ranges", "bytes"),
                                ("set-cookie", "tracker=1"),
                            ],
                            "234",
                        )
                            .into_response()
                    } else {
                        ([("content-type", "audio/mpeg")], "0123456789").into_response()
                    }
                }),
            )
            .route(
                "/page",
                get(|| async { axum::response::Html("<script>alert(1)</script>") }),
            )
            .route(
                "/unnamed",
                get(|| async { ([("content-type", "application/octet-stream")], "ID3") }),
            )
            .route(
                "/slow",
                get(|| async {
                    let parts = futures_util::stream::unfold(0, |n| async move {
                        if n == 2 {
                            std::future::pending::<()>().await;
                        }
                        Some((Ok::<_, std::io::Error>("part"), n + 1))
                    });
                    (
                        [("content-type", "audio/mpeg")],
                        axum::body::Body::from_stream(parts),
                    )
                }),
            )
            .route("/gone", get(|| async { StatusCode::FORBIDDEN }))
            .route("/busy", get(|| async { StatusCode::TOO_MANY_REQUESTS }))
            .route(
                "/cover",
                get(move || async move { ([("content-type", "text/html")], png) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{address}")
    }

    async fn body(response: Response) -> Vec<u8> {
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec()
    }

    #[tokio::test]
    async fn sound_is_relayed_with_its_ranges_and_nothing_else() {
        let base = service().await;
        let whole = reqwest::get(format!("{base}/song")).await.unwrap();
        let whole = relay_sound(whole, STALLED).unwrap();
        assert_eq!(whole.status(), StatusCode::OK);
        assert_eq!(whole.headers()[header::CONTENT_LENGTH], "10");
        assert_eq!(body(whole).await, b"0123456789");

        let part = reqwest::Client::new()
            .get(format!("{base}/song"))
            .header(header::RANGE, "bytes=2-4")
            .send()
            .await
            .unwrap();
        let part = relay_sound(part, STALLED).unwrap();
        assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(part.headers()[header::CONTENT_RANGE], "bytes 2-4/10");
        assert_eq!(part.headers()[header::ACCEPT_RANGES], "bytes");
        assert!(part.headers().get(header::SET_COOKIE).is_none());
        assert_eq!(body(part).await, b"234");

        for (path, status) in [
            ("page", StatusCode::BAD_GATEWAY),
            ("gone", StatusCode::NOT_FOUND),
            ("busy", StatusCode::SERVICE_UNAVAILABLE),
        ] {
            let answer = reqwest::get(format!("{base}/{path}")).await.unwrap();
            assert_eq!(relay_sound(answer, STALLED).unwrap_err(), status, "{path}");
        }
        let unnamed = reqwest::get(format!("{base}/unnamed")).await.unwrap();
        let unnamed = relay_sound(unnamed, STALLED).unwrap();
        assert_eq!(unnamed.headers()[header::CONTENT_TYPE], "audio/mpeg");
    }

    #[tokio::test]
    async fn a_pause_never_cuts_the_sound_but_a_silent_service_does() {
        let limit = std::time::Duration::from_millis(300);
        let answer = reqwest::get(format!("{}/slow", service().await))
            .await
            .unwrap();
        let mut sound = relay_sound(answer, limit).unwrap().into_body();
        assert!(sound.frame().await.unwrap().is_ok());
        tokio::time::sleep(limit * 3).await;
        // Both parts may already have come as one.
        let mut heard = 0;
        let cut = loop {
            match sound.frame().await.unwrap() {
                Ok(_) => heard += 1,
                Err(error) => break error,
            }
        };
        assert!(heard <= 1, "{cut}");
    }

    #[tokio::test]
    async fn covers_are_pictures_whatever_the_service_calls_them() {
        let base = service().await;
        let cover = relay_cover(reqwest::get(format!("{base}/cover")).await.unwrap())
            .await
            .unwrap();
        assert_eq!(cover.headers()[header::CONTENT_TYPE], "image/png");
        for path in ["page", "gone"] {
            let answer = reqwest::get(format!("{base}/{path}")).await.unwrap();
            assert!(relay_cover(answer).await.is_err(), "{path}");
        }
    }
}
