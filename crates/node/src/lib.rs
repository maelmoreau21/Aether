//! Media Node (`media-node`): read-only local disk confinement, directory traversal,
//! bounded `ffprobe` analysis, NFO XML parsing, image decoding/validation, and
//! 64 KiB chunked HTTP `GET`/`HEAD`/`Range` streaming from confined file handles.
//!
//! This crate has zero dependency on `aether-core` (Core), `sqlx`, or Core users/sessions/permissions.

mod cache_dirs;
mod disk_cache;
pub mod end_credits;
pub mod external_audio;
pub mod files;
pub mod fingerprint;
pub mod hls;
mod image_preview;
pub mod images;
pub use image_preview::width as image_preview_width;

pub async fn serve_image_preview(
    opened: &OpenedFile,
    method: &http::Method,
    headers: &http::HeaderMap,
    width: u32,
    etag: &str,
) -> io::Result<Response<BoxStreamBody>> {
    let preview = image_preview::generate(opened, width).await?;
    image_preview::response(preview, method, headers, etag)
}
pub mod chapter_images;
pub mod inventory;
pub mod mp4_audio;
pub mod music;
pub mod nfo;
pub mod packaging;
pub mod probe;
pub mod resources;
pub mod scanner;
pub mod server;
mod sidecar_manifest;
pub mod stream;
pub mod subtitles;
pub mod tasks;
pub mod transcode;
pub mod transport;
pub mod trickplay;
pub mod video_stream;

/// Writable state directory shared with the rest of the deployment, used to resolve relative
/// cache defaults instead of the process working directory (read-only in hardened containers):
/// `MEDIA_NODE_DATA_DIR` (Media Node), else the directory of `MEDIA_DB_PATH` (Core, default
/// `data/core.sqlite3`), made absolute once.
pub fn default_data_dir() -> std::path::PathBuf {
    static DIR: std::sync::LazyLock<std::path::PathBuf> = std::sync::LazyLock::new(|| {
        let dir = std::env::var_os("MEDIA_NODE_DATA_DIR")
            .filter(|value| !value.is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                let db = std::path::PathBuf::from(
                    std::env::var_os("MEDIA_DB_PATH").unwrap_or_else(|| "data/core.sqlite3".into()),
                );
                db.parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .map(std::path::Path::to_path_buf)
                    .unwrap_or_else(|| std::path::PathBuf::from("."))
            });
        if dir.is_absolute() {
            dir
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(&dir))
                .unwrap_or(dir)
        }
    });
    DIR.clone()
}

/// The directory configured in `variable` (kept as given), or `default_data_dir()/<relative>`.
pub fn data_subdir(variable: &str, relative: &str) -> std::path::PathBuf {
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| default_data_dir().join(relative))
}

#[inline]
pub fn trim_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        let _ = malloc_trim(0);
    }
}

pub use files::{OpenedFile, confined_file, validate_library_root};
pub use inventory::{
    DEMO_FIXTURES, Descriptor, FIXTURES, Inventory, LanguageRemux, REMUX_FIXTURES,
    REPRESENTATIVE_FIXTURES, RepresentativeCase,
};
pub use stream::{
    BoxStreamBody, ByteRange, STREAM_CHUNK_BYTES, parse_single_range, serve_opened,
    serve_opened_parts,
};

use http::{HeaderValue, Request, Response, header};
use media_contracts::{
    errors::NodeErrorCode,
    ids::NodeId,
    inventory::{CachedFile, InventoryBatch, ReadGrant, ReadTarget, ScanReport},
    media::LocalImage,
};
use std::{collections::HashMap, io, path::Path, sync::atomic::AtomicBool};

/// In-process local Media Node service implementing the Core ↔ Node boundary for Milestone J1/P2.
#[derive(Debug, Clone, Default)]
pub struct LocalNode;

impl LocalNode {
    /// Execute a bounded batch-streaming read-only library scan with optional probe and poster caches.
    /// With a `scope`, only those top-level entries are read: publish the result as partial.
    #[allow(clippy::too_many_arguments)]
    pub async fn scan_library_streaming<F, Fut>(
        &self,
        root: &Path,
        kind: &str,
        scope: Option<&scanner::Scope>,
        cache: &HashMap<String, CachedFile>,
        image_cache: &HashMap<String, LocalImage>,
        cancel: &AtomicBool,
        batch_size: usize,
        excluded_patterns: &[String],
        on_batch: F,
    ) -> io::Result<ScanReport>
    where
        F: FnMut(InventoryBatch) -> Fut,
        Fut: std::future::Future<Output = Result<(), io::Error>>,
    {
        scanner::scan_streaming_in(
            root,
            kind,
            scope,
            cache,
            image_cache,
            cancel,
            batch_size,
            excluded_patterns,
            on_batch,
        )
        .await
    }

    /// Access the node's trickplay manager.
    pub fn trickplay(&self) -> std::sync::Arc<crate::trickplay::TrickplayManager> {
        crate::trickplay::global_manager()
    }

    /// Open a confined media file handle relative to `root`.
    pub async fn open_media(&self, root: &Path, relative: &Path) -> io::Result<OpenedFile> {
        OpenedFile::open_in_root(root, relative).await
    }

    /// Execute an authorized `ReadGrant` issued by Core for the local standalone Node.
    pub fn serve_grant<B>(
        &self,
        grant: &ReadGrant,
        req: &Request<B>,
    ) -> impl std::future::Future<Output = Result<Response<BoxStreamBody>, NodeErrorCode>> + Send + 'static
    {
        self.serve_grant_for_node(NodeId::local(), grant, req)
    }

    /// Execute an authorized `ReadGrant` for a specific `expected_node_id`, streaming directly
    /// from the confined `OpenedFile` handle without reopening by path.
    pub fn serve_grant_for_node<B>(
        &self,
        expected_node_id: NodeId,
        grant: &ReadGrant,
        req: &Request<B>,
    ) -> impl std::future::Future<Output = Result<Response<BoxStreamBody>, NodeErrorCode>> + Send + 'static
    {
        let grant = grant.clone();
        let method = req.method().clone();
        let headers = req.headers().clone();
        let image_width = image_preview::width(req.uri().query());
        let node = self.clone();
        async move {
            let root = Path::new(&grant.root_snapshot);
            let relative = Path::new(&grant.relative_path);
            match &grant.target {
                ReadTarget::Asset(_) => {
                    if grant.node_id != expected_node_id {
                        return Err(NodeErrorCode::UnknownAsset);
                    }
                    let opened = node
                        .open_media(root, relative)
                        .await
                        .map_err(|_| NodeErrorCode::UnavailableAsset)?;
                    serve_opened_parts(opened, &method, &headers, &grant.mime)
                        .await
                        .map_err(|_| NodeErrorCode::StreamError)
                }
                ReadTarget::Image {
                    expected_size,
                    expected_modified_ns,
                    ..
                } => {
                    if grant.node_id != expected_node_id {
                        return Err(NodeErrorCode::UnknownImage);
                    }
                    let opened = node
                        .open_media(root, relative)
                        .await
                        .map_err(|_| NodeErrorCode::UnavailableImage)?;
                    if opened.size() != *expected_size
                        || opened.modified_ns() != expected_modified_ns.as_str()
                    {
                        return Err(NodeErrorCode::ImageChangedRescanRequired);
                    }
                    if let Some(width) = image_width.map_err(|_| NodeErrorCode::InvalidImage)? {
                        let etag = format!(
                            "\"preview-v1-{}-{:x}-{width}\"",
                            opened.modified_ns(),
                            opened.size()
                        );
                        let unchanged = headers
                            .get(header::IF_NONE_MATCH)
                            .and_then(|v| v.to_str().ok())
                            .is_some_and(|condition| {
                                condition.split(',').any(|v| {
                                    let v = v.trim();
                                    v == "*" || v.strip_prefix("W/").unwrap_or(v) == etag
                                })
                            });
                        if unchanged && !headers.contains_key(header::RANGE) {
                            let res = Response::builder()
                                .status(axum::http::StatusCode::NOT_MODIFIED)
                                .header(header::ETAG, &etag)
                                .header(
                                    header::CACHE_CONTROL,
                                    HeaderValue::from_static("private, no-cache"),
                                )
                                .body(stream::empty_body())
                                .map_err(|_| NodeErrorCode::ImageStreamError)?;
                            return Ok(res);
                        }
                        let preview = image_preview::generate(&opened, width)
                            .await
                            .map_err(|_| NodeErrorCode::InvalidImage)?;
                        if preview.source_mime != grant.mime {
                            return Err(NodeErrorCode::ImageChangedRescanRequired);
                        }
                        return image_preview::response(preview, &method, &headers, &etag)
                            .map_err(|_| NodeErrorCode::ImageStreamError);
                    }
                    let checked = images::validate_opened(&opened)
                        .await
                        .map_err(|_| NodeErrorCode::InvalidImage)?;
                    if checked.size_bytes != *expected_size
                        || checked.modified_ns != *expected_modified_ns
                        || checked.mime != grant.mime
                    {
                        return Err(NodeErrorCode::ImageChangedRescanRequired);
                    }
                    let mut res = serve_opened_parts(opened, &method, &headers, checked.mime)
                        .await
                        .map_err(|_| NodeErrorCode::ImageStreamError)?;
                    // Reuse bytes only after Core/Node authorization and file validation.
                    let unchanged = headers
                        .get(header::IF_NONE_MATCH)
                        .and_then(|v| v.to_str().ok())
                        .zip(
                            res.headers()
                                .get(header::ETAG)
                                .and_then(|v| v.to_str().ok()),
                        )
                        .is_some_and(|(condition, etag)| {
                            condition.split(',').any(|v| {
                                let v = v.trim();
                                v == "*" || v.strip_prefix("W/").unwrap_or(v) == etag
                            })
                        });
                    if unchanged && !headers.contains_key(header::RANGE) {
                        *res.status_mut() = axum::http::StatusCode::NOT_MODIFIED;
                        res.headers_mut().remove(header::CONTENT_LENGTH);
                        *res.body_mut() = stream::empty_body();
                    }
                    res.headers_mut().insert(
                        header::CACHE_CONTROL,
                        HeaderValue::from_static("private, no-cache"),
                    );
                    Ok(res)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{Method, StatusCode};
    use http_body_util::BodyExt;
    use media_contracts::ids::{AssetId, ImageId, LibraryId};

    #[tokio::test]
    async fn local_node_serve_grant_streams_asset_and_validates_image_handle() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        tokio::fs::write(root.join("clip.mp4"), b"0123456789abcdef")
            .await
            .unwrap();
        let poster_path = root.join("poster.png");
        image::DynamicImage::new_rgb8(2, 2)
            .save(&poster_path)
            .unwrap();
        let poster_opened = OpenedFile::open_in_root(root, Path::new("poster.png"))
            .await
            .unwrap();
        let poster_size = poster_opened.size();
        let poster_modified = poster_opened.modified_ns().to_owned();
        drop(poster_opened);

        let node = LocalNode;
        let asset_grant = ReadGrant {
            target: ReadTarget::Asset(AssetId::from("asset-1")),
            library_id: LibraryId::from("lib-1"),
            node_id: NodeId::local(),
            root_snapshot: root.to_string_lossy().into_owned(),
            relative_path: "clip.mp4".into(),
            mime: "video/mp4".into(),
        };
        let req = Request::builder()
            .method(Method::GET)
            .uri("/api/v1/assets/asset-1/content")
            .header(header::RANGE, "bytes=4-7")
            .body(())
            .unwrap();
        let res = node.serve_grant(&asset_grant, &req).await.unwrap();
        assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body.as_ref(), b"4567");

        let image_grant = ReadGrant {
            target: ReadTarget::Image {
                id: ImageId::from("img-1"),
                expected_size: poster_size,
                expected_modified_ns: poster_modified,
            },
            library_id: LibraryId::from("lib-1"),
            node_id: NodeId::local(),
            root_snapshot: root.to_string_lossy().into_owned(),
            relative_path: "poster.png".into(),
            mime: "image/png".into(),
        };
        let img_req = Request::builder()
            .method(Method::GET)
            .uri("/api/v1/assets/img-1/image")
            .body(())
            .unwrap();
        let img_res = node.serve_grant(&image_grant, &img_req).await.unwrap();
        assert_eq!(img_res.status(), StatusCode::OK);
        assert_eq!(
            img_res.headers()[header::CACHE_CONTROL],
            "private, no-cache"
        );

        let etag = img_res.headers()[header::ETAG].clone();
        let conditional = Request::builder()
            .method(Method::GET)
            .header(header::IF_NONE_MATCH, etag)
            .body(())
            .unwrap();
        let cached = node.serve_grant(&image_grant, &conditional).await.unwrap();
        assert_eq!(cached.status(), StatusCode::NOT_MODIFIED);
        assert!(!cached.headers().contains_key(header::CONTENT_LENGTH));
        assert!(
            cached
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .is_empty()
        );

        // Mutate poster size -> must return ImageChangedRescanRequired
        image::DynamicImage::new_rgb8(6, 6)
            .save(&poster_path)
            .unwrap();
        assert_eq!(
            node.serve_grant(&image_grant, &img_req).await.unwrap_err(),
            NodeErrorCode::ImageChangedRescanRequired
        );
    }
}

pub mod image_encoding;
