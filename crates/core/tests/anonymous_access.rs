//! Anonymous sweep: every route the Core registers, under every method, from a
//! same-origin browser that has no session. Nothing but the sign-in surface and
//! liveness probes may answer with content.
use aether_core::{auth::AuthState, identity::IdentityStore, node::Inventory, secure_app};
use axum::{
    body::Body,
    http::{Request, header},
};
use http_body_util::BodyExt;
use tower::ServiceExt;
use zeroize::Zeroizing;

const ORIGIN: &str = "http://127.0.0.1:3000";

/// Every literal path given to `.route(...)` in `crates/core/src` (DLNA excluded:
/// separate opt-in router, secret path, LAN only).
const ROUTES: &[&str] = &[
    "/api/v1/account/password",
    "/api/v1/account/local-credentials",
    "/api/v1/account/sessions",
    "/api/v1/account/sessions/{id}",
    "/api/v1/requests",
    "/api/v1/requests/search",
    "/api/v1/requests/discover",
    "/api/v1/requests/destinations",
    "/api/v1/requests/{id}",
    "/api/v1/requests/{id}/action",
    "/api/v1/admin/acquisition/locations",
    "/api/v1/admin/acquisition/settings",
    "/api/v1/admin/acquisition/servers",
    "/api/v1/admin/acquisition/servers/test",
    "/api/v1/admin/acquisition/servers/{id}",
    "/api/v1/admin/acquisition/servers/{id}/test",
    "/api/v1/admin/acquisition/servers/{id}/options",
    "/api/v1/requests/poster",
    "/api/v1/requests/policy",
    "/api/v1/admin/acquisition/policies",
    "/api/v1/admin/acquisition/policies/default",
    "/api/v1/admin/acquisition/policies/groups/{id}",
    "/api/v1/admin/acquisition/policies/users/{id}",
    "/api/v1/admin/acquisition/policies/users/{id}/effective",
    "/api/v1/admin/backups",
    "/api/v1/admin/backups/policy",
    "/api/v1/admin/backups/schedule",
    "/api/v1/admin/backups/{id}/download",
    "/api/v1/admin/users",
    "/api/v1/admin/users/{id}",
    "/api/v1/admin/users/{id}/password",
    "/api/v1/admin/users/{id}/avatar",
    "/api/v1/admin/api-keys",
    "/api/v1/admin/api-keys/{id}",
    "/api/v1/integrations/catalog",
    "/api/v1/extensions/features",
    "/api/v1/works/{work}/images",
    "/api/v1/works/{work}/images/order",
    "/api/v1/works/{work}/images/lock",
    "/api/v1/works/{work}/images/similar",
    "/api/v1/works/{work}/images/{id}/pin",
    "/api/v1/works/{work}/images/{id}",
    "/api/v1/auth/accounts",
    "/api/v1/auth/accounts/park",
    "/api/v1/auth/accounts/switch",
    "/api/v1/auth/accounts/forget",
    "/api/v1/auth/bootstrap/status",
    "/api/v1/auth/bootstrap",
    "/api/v1/auth/login",
    "/api/v1/auth/me",
    "/api/v1/auth/logout",
    "/api/v1/auth/token/refresh",
    "/api/v1/auth/session/extend",
    "/api/v1/auth/login/mfa",
    "/api/v1/account/security",
    "/api/v1/account/security/totp/setup",
    "/api/v1/account/security/totp/confirm",
    "/api/v1/account/security/totp/disable",
    "/api/v1/account/security/recovery-codes",
    "/api/v1/admin/users/{id}/security",
    "/api/v1/auth/passkey/options",
    "/api/v1/auth/passkey/login",
    "/api/v1/account/security/passkeys/options",
    "/api/v1/account/security/passkeys",
    "/api/v1/account/security/passkeys/{id}",
    "/api/v1/auth/device/start",
    "/api/v1/auth/device/poll",
    "/api/v1/auth/device/inspect",
    "/api/v1/auth/device/approve",
    "/api/v1/admin/tasks/automation/policies",
    "/api/v1/admin/tasks/automation/run",
    "/api/v1/admin/tasks/automation/results",
    "/api/v1/admin/tasks/automation/history",
    "/api/v1/account/avatar",
    "/api/v1/account/avatar/policy",
    "/api/v1/admin/avatar-policy",
    "/api/v1/admin/avatar-packs/upload",
    "/api/v1/admin/avatar-packs",
    "/api/v1/admin/avatar-packs/{pack}",
    "/api/v1/admin/avatar-packs/{pack}/images",
    "/api/v1/admin/avatar-packs/{pack}/images/{image}",
    "/api/v1/admin/avatars/assign-missing",
    "/api/v1/admin/avatars/migrate-legacy",
    "/api/v1/admin/extensions/{id}/avatar-packs/upload",
    "/api/v1/admin/extensions/{id}/avatar-packs",
    "/api/v1/admin/extensions/{id}/avatar-packs/{pack}",
    "/api/v1/admin/extensions/{id}/avatar-packs/{pack}/images",
    "/api/v1/admin/extensions/{id}/avatar-packs/{pack}/images/{image}",
    "/api/v1/admin/extensions/{id}/avatars/assign-missing",
    "/api/v1/account/avatar/gravatar",
    "/api/v1/account/avatar/collections",
    "/api/v1/account/avatar/collections/{pack}",
    "/api/v1/account/avatar/collections/{pack}/{image}",
    "/api/v1/admin/extensions/repositories",
    "/api/v1/admin/extensions/repositories/{id}",
    "/api/v1/admin/extensions/repositories/{id}/refresh",
    "/api/v1/admin/extensions/repositories/{id}/install",
    "/api/v1/admin/extensions/repositories/{id}/image/{extension}",
    "/api/v1/admin/extensions/catalogue",
    "/api/v1/admin/extensions",
    "/api/v1/admin/extensions/storage/health",
    "/api/v1/admin/extensions/publishers",
    "/api/v1/admin/extensions/publishers/{id}",
    "/api/v1/admin/extensions/runs",
    "/api/v1/admin/extensions/audit",
    "/api/v1/admin/extensions/images/collect",
    "/api/v1/admin/extensions/images/candidates",
    "/api/v1/admin/extensions/{id}/image-preview",
    "/api/v1/works/{work}/people/{key}/image",
    "/api/v1/admin/extensions/identify/search",
    "/api/v1/admin/extensions/identify/apply",
    "/api/v1/admin/artwork/rotate",
    "/api/v1/admin/artwork/jobs",
    "/api/v1/admin/artwork/jobs/{id}",
    "/api/v1/admin/artwork/collect-batch",
    "/api/v1/admin/artwork/works",
    "/api/v1/admin/extensions/{id}",
    "/api/v1/admin/extensions/{id}/upgrade",
    "/api/v1/admin/extensions/{id}/rollback",
    "/api/v1/admin/extensions/{id}/settings",
    "/api/v1/admin/extensions/{id}/run",
    "/api/v1/admin/extensions/{id}/apply",
    "/api/v1/admin/extensions/{id}/works",
    "/api/v1/admin/extensions/{id}/image",
    "/api/v1/account/avatar/extensions",
    "/api/v1/account/avatar/extensions/{id}",
    "/api/v1/admin/subtitles/{asset}",
    "/api/v1/admin/subtitles/{asset}/search",
    "/api/v1/admin/subtitles/{asset}/download",
    "/api/v1/admin/subtitles/{asset}/{id}",
    "/api/v1/feedback/{work}",
    "/api/v1/admin/groups",
    "/api/v1/admin/groups/{id}",
    "/api/v1/admin/groups/{id}/parental",
    "/api/v1/demo/media",
    "/api/v1/catalog",
    "/api/v1/catalog/{id}",
    "/api/v1/demo/subtitles/{name}",
    "/mse",
    "/shaka",
    "/audio-seek-policy.js",
    "/shaka.js",
    "/api/v1/experiment/shaka/{name}",
    "/mse.js",
    "/api/v1/experiment/mse/{name}",
    "/api/v1/assets",
    "/api/v1/assets/{id}/content",
    "/api/v1/assets/{id}/download",
    "/",
    "/bench",
    "/api/v1/assets/{id}/prepared/{component}",
    "/api/v1/assets/{id}/audio/{index}",
    "/api/v1/assets/{id}/subtitles/{index}",
    "/api/v1/media/{id}",
    "/api/v1/assets/{id}/details",
    "/api/v1/assets/{id}/trickplay",
    "/api/v1/assets/{id}/chapter-images",
    "/api/v1/assets/{id}/chapter-images/{index}",
    "/api/v1/assets/{id}/trickplay/{index}",
    "/api/v1/assets/{id}/image",
    "/api/v1/assets/{id}/hls",
    "/api/v1/assets/{id}/hls/{grant}/{component}",
    "/api/v1/health",
    "/internal/v1/health",
    "/internal/v1/ready",
    "/api/v1/config",
    "/setup",
    "/favicon.ico",
    "/favicon.svg",
    "/bench.js",
    "/ping",
    "/hop",
    "/api/v1/libraries",
    "/api/v1/libraries/{id}/images/{kind}",
    "/api/v1/admin/libraries",
    "/api/v1/admin/libraries/{id}",
    "/api/v1/admin/roots",
    "/api/v1/admin/filesystem/browse",
    "/api/v1/admin/filesystem/check",
    "/api/v1/admin/libraries/{id}/images/generate",
    "/api/v1/admin/libraries/{id}/images/{kind}",
    "/api/v1/admin/assets/{asset}/media-status",
    "/api/v1/admin/assets/{asset}/regenerate-trickplay",
    "/api/v1/admin/assets/{asset}/refresh-chapters",
    "/api/v1/music",
    "/api/v1/music/albums",
    "/api/v1/music/artists",
    "/api/v1/music/artists/image",
    "/api/v1/music/tracks/{id}",
    "/api/v1/music/tracks/{id}/favorite",
    "/api/v1/admin/music/metadata",
    "/api/v1/admin/music/cover",
    "/api/v1/admin/music/artists/image",
    "/api/v1/music/tracks/{id}/lyrics",
    "/api/v1/music/tracks/{id}/cover",
    "/api/v1/music/tracks/{id}/content",
    "/api/v1/music/tracks/{id}/download",
    "/api/v1/admin/nodes",
    "/internal/v1/core/music/tracks",
    "/api/v1/admin/nodes/enrollment-tokens",
    "/api/v1/admin/nodes/enrollment-tokens/{id}",
    "/api/v1/nodes/enroll",
    "/api/v1/admin/nodes/pair",
    "/api/v1/admin/nodes/{id}/reconnect",
    "/api/v1/admin/nodes/{id}/rotate-secret",
    "/api/v1/admin/nodes/{id}/revoke",
    "/internal/v1/core/heartbeat",
    "/internal/v1/core/nodes/{id}/channel",
    "/internal/v1/core/nodes/{id}/stream-uplink/{stream_id}",
    "/internal/v1/core/playback/authorize",
    "/internal/v1/core/tasks/{scan_id}/complete",
    "/internal/v1/core/scans/{scan_id}/batches",
    "/internal/v1/core/scans/{scan_id}/complete",
    "/internal/v1/core/scans/{scan_id}/fail",
    "/api/v1/admin/notifications/channels",
    "/api/v1/admin/notifications/channels/{id}",
    "/api/v1/admin/notifications/history",
    "/api/v1/account/notifications",
    "/api/v1/auth/oidc/status",
    "/api/v1/auth/oidc/complete.js",
    "/api/v1/admin/oidc",
    "/api/v1/auth/oidc/start",
    "/api/v1/auth/oidc/link",
    "/api/v1/auth/oidc/app/start",
    "/api/v1/auth/oidc/app/token",
    "/api/v1/auth/oidc/app/return.js",
    "/api/v1/auth/oidc/callback",
    "/api/v1/auth/oidc/logout",
    "/api/v1/parties",
    "/api/v1/parties/invites",
    "/api/v1/parties/invites/{token}/accept",
    "/api/v1/parties/eligible-users",
    "/api/v1/parties/{id}",
    "/api/v1/parties/{id}/join",
    "/api/v1/parties/{id}/leave",
    "/api/v1/parties/{id}/end",
    "/api/v1/parties/{id}/invites",
    "/api/v1/parties/{id}/invites/{invite_id}",
    "/api/v1/parties/{id}/ws",
    "/api/v1/playlists/policy",
    "/api/v1/admin/playlists/policy",
    "/api/v1/playlists/recipients",
    "/api/v1/playlists/{id}/settings",
    "/api/v1/playlists/{id}/music/{track}",
    "/api/v1/playlists/{id}/order",
    "/api/v1/preferences",
    "/api/v1/lists",
    "/api/v1/lists/{id}",
    "/api/v1/lists/{id}/items/{work}",
    "/api/v1/admin/works/{work}/metadata",
    "/api/v1/works/{work}/poster",
    "/api/v1/admin/users/{user}/parental",
    "/api/v1/admin/media-groups",
    "/api/v1/admin/media-groups/candidates",
    "/api/v1/admin/media-groups/candidates/{id}/confirm",
    "/api/v1/admin/media-groups/candidates/{id}/reject",
    "/api/v1/admin/media-groups/merges/{id}/undo",
    "/api/v1/admin/media-groups/{work}",
    "/api/v1/account/profiles",
    "/api/v1/account/profiles/{id}",
    "/api/v1/account/profiles/{id}/pin",
    "/api/v1/account/profiles/{id}/switch",
    "/api/v1/admin/activity",
    "/api/v1/admin/activity/{id}/command",
    "/api/v1/account/playback/{id}",
    "/api/v1/progress",
    "/api/v1/progress/{work}",
    "/api/v1/account/recommendations",
    "/api/v1/account/recommendations/preferences",
    "/api/v1/remote/ws",
    "/api/v1/reports",
    "/api/v1/reports/{id}",
    "/api/v1/reports/{id}/comments",
    "/api/v1/reports/{id}/status",
    "/api/v1/reports/{id}/priority",
    "/api/v1/admin/libraries/{id}/scan",
    "/api/v1/admin/tasks/schedules",
    "/api/v1/admin/tasks/schedules/{id}",
    "/api/v1/admin/logs",
    "/api/v1/admin/logs/settings",
    "/api/v1/admin/logs/files",
    "/api/v1/admin/logs/files/{name}",
    "/api/v1/admin/settings",
    "/api/v1/admin/network",
    "/api/v1/server",
    "/api/v1/playback/statistics",
    "/api/v1/playback/sessions",
    "/api/v1/playback/sessions/{id}/events",
    "/api/v1/admin/statistics/settings",
    "/api/v1/admin/statistics/purge",
    "/api/v1/admin/statistics",
    "/api/v1/account/statistics",
    "/api/v1/admin/statistics/export",
    "/api/v1/account/statistics/export",
    "/api/v1/admin/statistics/sessions/{id}",
    "/api/v1/account/statistics/sessions/{id}",
    "/api/v1/admin/statistics/insights",
    "/api/v1/account/statistics/insights",
    "/api/v1/admin/statistics/users/{id}",
    "/api/v1/account/statistics/wrapped",
    "/api/v1/admin/statistics/wrapped/{user}",
    "/api/v1/admin/statistics/wrapped-settings",
    "/api/v1/admin/system/memory",
    "/api/v1/admin/system/memory/trim",
    "/api/v1/admin/tasks/system",
    "/api/v1/admin/tasks/system/{id}/schedule",
    "/api/v1/admin/tasks/system/{id}/run",
    "/api/v1/admin/tasks/jobs",
    "/api/v1/admin/tasks/jobs/{id}",
    "/api/v1/admin/tasks/jobs/{id}/{action}",
    "/api/v1/admin/tasks",
    "/api/v1/admin/tasks/{id}",
    "/api/v1/admin/tasks/{id}/run",
    "/api/v1/admin/tasks/{id}/cancel",
    "/api/v1/admin/tasks/{id}/pause",
    "/api/v1/admin/tasks/{id}/resume",
    "/api/v1/admin/tasks/{id}/triggers",
    "/api/v1/admin/tasks/{id}/triggers/{trigger}",
    "/api/v1/admin/assets/{asset}/markers",
    "/api/v1/admin/assets/{asset}/markers/{kind}",
    "/api/v1/admin/assets/{asset}/segments",
    "/api/v1/admin/assets/{asset}/analyze-markers",
    "/api/v1/admin/seasons/{id}/markers",
    "/api/v1/admin/seasons/{id}/analyze-markers",
    "/api/v1/admin/works/{id}/analyze-markers",
    "/api/v1/admin/libraries/{id}/analyze-markers",
    "/api/v1/admin/maintenance/clear-fingerprint-cache",
    "/api/v1/me/media-policy",
    "/api/v1/admin/users/{id}/media-policy",
];

/// Answering an anonymous caller is the point of these routes: liveness, the
/// shell of the Web application and the sign-in surface (none returns data).
fn public(method: &str, path: &str) -> bool {
    let read = matches!(method, "GET" | "HEAD");
    match path {
        "/api/v1/health" | "/internal/v1/health" | "/internal/v1/ready" => read,
        "/" | "/setup" | "/favicon.ico" | "/favicon.svg" | "/api/v1/config" => read,
        "/api/v1/auth/bootstrap/status"
        | "/api/v1/auth/oidc/status"
        | "/api/v1/auth/oidc/complete.js"
        | "/api/v1/auth/oidc/app/return.js" => read,
        // Accounts parked in this browser's own cookie: none without one.
        "/api/v1/auth/accounts" => read,
        // Sign-in ceremonies: a passkey challenge, a device pairing code.
        "/api/v1/auth/passkey/options" | "/api/v1/auth/device/start" => method == "POST",
        _ => false,
    }
}

#[tokio::test]
async fn anonymous_requests_reach_nothing_but_the_sign_in_surface() {
    let temp = tempfile::tempdir().unwrap();
    let store = IdentityStore::open(&temp.path().join("anonymous.sqlite3"))
        .await
        .unwrap();
    store
        .bootstrap(
            "admin",
            Zeroizing::new("anonymous sweep admin password".into()),
        )
        .await
        .unwrap();
    let auth = AuthState::new(store.clone(), ORIGIN.into()).await.unwrap();
    let media = temp.path().join("media");
    std::fs::create_dir_all(&media).unwrap();
    let app = secure_app(Inventory::local(media).await.unwrap(), 3000, auth)
        .await
        .unwrap();
    let mut leaks = Vec::new();
    for route in ROUTES {
        let path = route
            .split('/')
            .map(|s| {
                if s.starts_with('{') {
                    "0000000000000000000000000000000000000000000000000000000000000000"
                } else {
                    s
                }
            })
            .collect::<Vec<_>>()
            .join("/");
        for method in ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(&path)
                        .header(header::HOST, "127.0.0.1:3000")
                        .header(header::ORIGIN, ORIGIN)
                        .header("sec-fetch-site", "same-origin")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            // Errors carry no data; content or a redirection must be intended.
            if !(status.is_success() || status.is_redirection()) || public(method, route) {
                continue;
            }
            let body = response.into_body().collect().await.unwrap().to_bytes();
            let text = String::from_utf8_lossy(&body[..body.len().min(160)]).replace('\n', " ");
            leaks.push(format!("{status} {method} {route} {text}"));
        }
    }
    store.close().await;
    assert!(leaks.is_empty(), "anonymous answers:\n{}", leaks.join("\n"));
}
