//! Image bytes on disk and in Rune's decoder.
//!
//! Rune's `ImageCache` decodes on its own worker, but it does not fetch: on native, a URL is a
//! local path. The app therefore fetches the server's image URL on its image worker, keys the
//! file by the server's immutable image tag, and hands the bytes to `ImageCache::load`. A second
//! visit to a screen reads the disk and never touches the network.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use crate::net::ImageSource;

/// The blurred poster placeholder size from design §5. Small enough to decode cheaply and
/// upscale into a soft wash behind the full image while it fades in.
pub const PLACEHOLDER_WIDTH: u32 = 27;
pub const PLACEHOLDER_HEIGHT: u32 = 17;

/// One fetched image and its small blurred reveal wash, when the caller wants it.
pub struct LoadedImage {
    pub bytes: Vec<u8>,
    pub placeholder: Option<Vec<u8>>,
}

/// The cache key for one image. The tag is what makes the server's bytes immutable, so a tag
/// change is a new file and a missing tag is not cached under the old one.
pub fn key(server_url: &str, item_id: &str, kind: &str, tag: Option<&str>, width: u32) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    server_url.hash(&mut hasher);
    item_id.hash(&mut hasher);
    tag.hash(&mut hasher);
    let tag = tag.map_or_else(|| "untagged".to_string(), |tag| format!("t{}", safe(tag)));
    format!(
        "{:016x}-{}-{kind}-{tag}-{width}",
        hasher.finish(),
        safe(item_id)
    )
}

/// `$XDG_CACHE_HOME/runefin/images`, or `~/.cache/runefin/images`.
pub fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("runefin").join("images"))
}

/// `$XDG_CACHE_HOME/runefin/images/<key>.img`, or `~/.cache/runefin/images/<key>.img`.
pub fn cache_path(key: &str) -> Option<PathBuf> {
    Some(cache_dir()?.join(format!("{key}.img")))
}

/// The cached 27×17 RGBA reveal wash beside the full image (`<key>.ph`). Kept small so a later
/// launch can draw the wash without decoding the full JPEG on a worker.
fn placeholder_cache_path(key: &str) -> Option<PathBuf> {
    Some(cache_dir()?.join(format!("{key}.ph")))
}

const PLACEHOLDER_BYTES: usize = (PLACEHOLDER_WIDTH * PLACEHOLDER_HEIGHT * 4) as usize;

/// Remove every cached poster. Runs on the image worker, never the UI thread.
pub fn clear_cache() -> Result<usize, String> {
    let Some(dir) = cache_dir() else {
        return Err("no cache directory".into());
    };
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let extension = path.extension();
        if extension.is_some_and(|extension| extension == "ph") {
            let _ = std::fs::remove_file(path);
        } else if extension.is_some_and(|extension| extension == "img")
            && std::fs::remove_file(&path).is_ok()
        {
            let _ = std::fs::remove_file(path.with_extension("ph"));
            removed += 1;
        }
    }
    Ok(removed)
}

/// Downscale fetched poster bytes to the 27×17 placeholder on the image worker. A decode
/// failure is not an image failure: the card keeps its initial-letter fallback.
pub fn placeholder(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use ::image::ImageDecoder;
    let error = |e: ::image::ImageError| e.to_string();
    let mut reader = ::image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = ::image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().map_err(error)?;
    limits.reserve(decoder.total_bytes()).map_err(error)?;
    decoder.set_limits(limits).map_err(error)?;
    let image = ::image::DynamicImage::from_decoder(decoder).map_err(error)?;
    let image = image.into_rgba8();
    let small = ::image::imageops::resize(
        &image,
        PLACEHOLDER_WIDTH,
        PLACEHOLDER_HEIGHT,
        ::image::imageops::FilterType::Triangle,
    );
    Ok(small.into_raw())
}

/// Downscale an oversized trickplay sprite sheet so it fits inside GPU `GL_MAX_TEXTURE_SIZE`
/// (4096 px on Mali-G51; capped at 2048 px on Tizen so a 640×360 10×10 sheet — 6400×3600, 92 MB
/// decoded — never fails `glTexImage2D` as a black texture or stalls the GPU upload).
fn clamp_trickplay_sprite(bytes: Vec<u8>) -> (Vec<u8>, bool) {
    use ::image::ImageDecoder;
    let max_dim: u32 = if cfg!(feature = "tizen") { 2048 } else { 4096 };
    let dims = ::image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_dimensions().ok());
    let Some((w, h)) = dims else {
        return (bytes, false);
    };
    if w <= max_dim && h <= max_dim {
        return (bytes, false);
    }
    let scale = (max_dim as f32 / w.max(h) as f32).min(1.0);
    let new_w = ((w as f32 * scale).round() as u32).max(1);
    let new_h = ((h as f32 * scale).round() as u32).max(1);
    let resized: Option<Vec<u8>> = (|| {
        let mut reader = ::image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .ok()?;
        let mut limits = ::image::Limits::default();
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        limits.max_alloc = Some(256 * 1024 * 1024);
        reader.limits(limits.clone());
        let mut decoder = reader.into_decoder().ok()?;
        limits.reserve(decoder.total_bytes()).ok()?;
        decoder.set_limits(limits).ok()?;
        let decoded = ::image::DynamicImage::from_decoder(decoder).ok()?;
        let small = ::image::imageops::resize(
            &decoded.to_rgb8(),
            new_w,
            new_h,
            ::image::imageops::FilterType::Triangle,
        );
        let mut out = std::io::Cursor::new(Vec::new());
        ::image::DynamicImage::ImageRgb8(small)
            .write_to(&mut out, ::image::ImageFormat::Jpeg)
            .ok()?;
        Some(out.into_inner())
    })();
    match resized {
        Some(shrunk) => (shrunk, true),
        None => (bytes, false),
    }
}

/// Whether bytes are a real image. `full` decodes the whole thing (a truncated JPEG has a
/// valid header); a trickplay sprite is only header-checked because decoding a 30 MB sprite to
/// 27x17 would waste the very worker the sprite needs.
pub fn valid_image(bytes: &[u8], full: bool) -> bool {
    if full {
        return placeholder(bytes).is_ok();
    }
    match ::image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format() {
        Ok(reader) => reader.into_dimensions().is_ok(),
        Err(_) => false,
    }
}

/// Whether cached bytes are complete enough to hand to Rune's decoder without a second full
/// decode on the worker. Only cache entries written after a successful validation are trusted
/// with the header check; the end marker catches a truncated file (the old failure mode) at
/// constant cost.
fn valid_cached_image(bytes: &[u8]) -> bool {
    let complete = if bytes.starts_with(&[0xFF, 0xD8]) {
        bytes.ends_with(&[0xFF, 0xD9])
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        bytes.len() >= 12
            && bytes[bytes.len() - 12..]
                == [0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        bytes.ends_with(&[0x3B])
    } else {
        true
    };
    complete && valid_image(bytes, false)
}

fn read_cached_placeholder(key: &str) -> Option<Vec<u8>> {
    let path = placeholder_cache_path(key)?;
    let bytes = std::fs::read(path).ok()?;
    (bytes.len() == PLACEHOLDER_BYTES).then_some(bytes)
}

fn write_cached_placeholder(key: &str, bytes: &[u8]) {
    if bytes.len() != PLACEHOLDER_BYTES {
        return;
    }
    let Some(path) = placeholder_cache_path(key) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, bytes);
}

fn remove_cached_image(key: &str) {
    if let Some(path) = cache_path(key) {
        let _ = std::fs::remove_file(path);
    }
    if let Some(path) = placeholder_cache_path(key) {
        let _ = std::fs::remove_file(path);
    }
}

/// Disk first, then the source. The caller runs this on the image worker; nothing here blocks
/// the UI thread. Jellyfin images use the session client; TMDB posters are public.
///
/// A cached entry is handed straight to Rune when its header and end marker look complete;
/// only a freshly fetched image is fully decoded (once, into the reveal wash). That removes the
/// two full JPEG decodes per cached poster the workers used to do every launch. Returned bytes
/// are decoded by Rune's own cache, which already retries a broken image.
pub fn load_or_fetch(
    source: &ImageSource,
    url: &str,
    fallback: Option<&str>,
    key: &str,
    want_placeholder: bool,
) -> Result<LoadedImage, String> {
    let path = cache_path(key);
    if let Some(path) = &path
        && let Ok(bytes) = std::fs::read(path)
        && !bytes.is_empty()
    {
        if valid_cached_image(&bytes) {
            let (bytes, shrunk) = if !want_placeholder {
                clamp_trickplay_sprite(bytes)
            } else {
                (bytes, false)
            };
            if shrunk {
                let _ = std::fs::write(path, &bytes);
            }
            let placeholder = if want_placeholder {
                read_cached_placeholder(key)
            } else {
                None
            };
            return Ok(LoadedImage { bytes, placeholder });
        }
        remove_cached_image(key);
    }
    let fetch = |url: &str| -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
        let bytes = match source {
            ImageSource::Jellyfin(client) => client.fetch_bytes(url).map_err(|e| e.user_message()),
            ImageSource::Public => seerr_api::fetch_image(url),
        }?;
        if bytes.is_empty() {
            return Err("the server returned an empty image".into());
        }
        if want_placeholder {
            // One full decode validates the bytes and builds the tiny wash together.
            let small = placeholder(&bytes).map_err(|_| {
                "the server returned something that is not a decodable image".to_string()
            })?;
            Ok((bytes, Some(small)))
        } else if !valid_image(&bytes, false) {
            Err("the server returned something that is not a decodable image".into())
        } else {
            let (bytes, _) = clamp_trickplay_sprite(bytes);
            Ok((bytes, None))
        }
    };
    let (bytes, placeholder) = match fetch(url) {
        Ok(loaded) => Ok(loaded),
        Err(first) => match fallback {
            Some(fallback) => fetch(fallback).map_err(|_| first),
            None => Err(first),
        },
    }?;
    if let Some(path) = path {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // A failed cache write is not worth failing the image for; it will be fetched next time.
        let _ = std::fs::write(&path, &bytes);
        if let Some(small) = placeholder.as_deref() {
            write_cached_placeholder(key, small);
        }
        if TRIM_COUNTER
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .is_multiple_of(32)
            && let Ok(_guard) = TRIM_LOCK.try_lock()
            && let Some(dir) = cache_dir()
        {
            trim_cache(&dir, CACHE_MAX_ENTRIES, CACHE_MAX_BYTES);
        }
    }
    Ok(LoadedImage { bytes, placeholder })
}

static TRIM_COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static TRIM_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The disk cache's ceiling. Entries keep the listing cheap; bytes keep a few trickplay sprites
/// (one 640 sprite is 2.3 MB, ten times a poster) from crowding out a library's art.
#[cfg(all(feature = "tizen", not(feature = "desktop")))]
const CACHE_MAX_ENTRIES: usize = 200;
#[cfg(not(all(feature = "tizen", not(feature = "desktop"))))]
const CACHE_MAX_ENTRIES: usize = 400;

#[cfg(all(feature = "tizen", not(feature = "desktop")))]
const CACHE_MAX_BYTES: u64 = 128 * 1024 * 1024;
#[cfg(not(all(feature = "tizen", not(feature = "desktop"))))]
const CACHE_MAX_BYTES: u64 = 512 * 1024 * 1024;

/// Keep the image cache bounded, oldest first. It runs after a write, on the image worker, and
/// stops as soon as both ceilings hold, so trimming everything at once is not the common case.
fn trim_cache(dir: &Path, max_entries: usize, max_bytes: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "img")
        })
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            Some((metadata.modified().ok()?, metadata.len(), entry.path()))
        })
        .collect();
    let mut over_entries = files.len().saturating_sub(max_entries);
    let mut total: u64 = files.iter().map(|(_, bytes, _)| *bytes).sum();
    if over_entries == 0 && total <= max_bytes {
        return;
    }
    files.sort_by_key(|(modified, _, _)| *modified);
    for (_, bytes, path) in files {
        if over_entries == 0 && total <= max_bytes {
            break;
        }
        let placeholder = path.with_extension("ph");
        if std::fs::remove_file(&path).is_ok() {
            let _ = std::fs::remove_file(placeholder);
            total = total.saturating_sub(bytes);
            over_entries = over_entries.saturating_sub(1);
        }
    }
}

fn safe(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_placeholder_is_a_tiny_rgba_image() {
        let image = ::image::RgbaImage::from_pixel(60, 90, ::image::Rgba([20, 40, 80, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut png, ::image::ImageFormat::Png)
            .expect("encode png");
        let rgb = placeholder(png.get_ref()).expect("decode placeholder");
        assert_eq!(
            rgb.len(),
            (PLACEHOLDER_WIDTH * PLACEHOLDER_HEIGHT * 4) as usize
        );
        assert_eq!(&rgb[..4], &[20, 40, 80, 255]);
    }

    #[test]
    fn rune_decodes_a_fetched_jpeg() {
        use ::image::ImageEncoder;
        let mut rgb = vec![0u8; 16 * 16 * 3];
        for (i, byte) in rgb.iter_mut().enumerate() {
            *byte = if (i / 3) % 2 == 0 { 200 } else { 40 };
        }
        let mut bytes = Vec::new();
        ::image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .write_image(&rgb, 16, 16, ::image::ExtendedColorType::Rgb8)
            .expect("encode jpeg");
        let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
        let image = cache.load(bytes);
        assert_eq!(
            image.wait(),
            Ok([16, 16]),
            "Jellyfin serves posters as JPEG; Rune must have its jpeg feature enabled"
        );
    }

    #[test]
    fn an_html_error_or_truncated_jpeg_is_not_an_image() {
        assert!(!valid_image(b"<html><body>Bad gateway</body></html>", true));
        let image = ::image::RgbaImage::from_pixel(12, 18, ::image::Rgba([1, 2, 3, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut png, ::image::ImageFormat::Png)
            .expect("encode png");
        assert!(valid_image(png.get_ref(), true));
        let truncated = &png.get_ref()[..png.get_ref().len() / 2];
        assert!(!valid_image(truncated, true));
    }

    #[test]
    fn the_key_is_stable_and_separates_servers_items_and_tags() {
        let a = key("http://a", "item-1", "Primary", Some("tag-1"), 360);
        assert_eq!(a, key("http://a", "item-1", "Primary", Some("tag-1"), 360));
        assert_ne!(a, key("http://b", "item-1", "Primary", Some("tag-1"), 360));
        assert_ne!(a, key("http://a", "item-1", "Primary", Some("tag-2"), 360));
        assert_ne!(a, key("http://a", "item-1", "Primary", Some("tag-1"), 720));
    }

    #[test]
    fn a_key_without_a_tag_does_not_collide_with_a_tagged_one() {
        assert_ne!(
            key("http://a", "item-1", "Primary", None, 360),
            key("http://a", "item-1", "Primary", Some("no-tag"), 360)
        );
    }

    #[test]
    fn the_disk_cache_trims_by_bytes_not_only_entries() {
        let dir = std::env::temp_dir().join(format!(
            "runefin-cache-test-{}-{}",
            std::process::id(),
            rune::time::SystemTime::now()
                .duration_since(rune::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("a temp cache dir");
        for index in 0..6u8 {
            let path = dir.join(format!("tile-{index}.img"));
            std::fs::write(&path, vec![index; 1024]).expect("a cache file");
            // Force a distinct, increasing mtime so the trim order is deterministic; a coarse
            // filesystem clock would otherwise leave the oldest file ambiguous.
            let stamp = rune::time::UNIX_EPOCH
                + std::time::Duration::from_secs(1_700_000_000 + u64::from(index));
            let _ = std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|file| file.set_modified(stamp));
        }
        // Six 1 KiB files against a 2.5 KiB ceiling: two must survive, the newest ones.
        trim_cache(&dir, 400, 2_560);
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .expect("list the cache dir")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2, "bytes bound the cache: {names:?}");
        assert!(names.contains(&"tile-4.img".to_string()));
        assert!(names.contains(&"tile-5.img".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_cache_path_ends_in_img_and_stays_under_the_cache_dir() {
        let path = cache_path("abc-1").expect("HOME is set in the test environment");
        assert!(
            path.ends_with("runefin/images/abc-1.img"),
            "{}",
            path.display()
        );
    }

    #[test]
    fn cached_image_validation_rejects_truncated_files_without_decoding() {
        use ::image::ImageEncoder;
        let image = ::image::RgbaImage::from_pixel(12, 18, ::image::Rgba([1, 2, 3, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut png, ::image::ImageFormat::Png)
            .expect("encode png");
        assert!(valid_cached_image(png.get_ref()));
        let truncated = &png.get_ref()[..png.get_ref().len() / 2];
        assert!(!valid_cached_image(truncated));

        let mut rgb = vec![0u8; 16 * 16 * 3];
        rgb.fill(120);
        let mut jpeg = Vec::new();
        ::image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .write_image(&rgb, 16, 16, ::image::ExtendedColorType::Rgb8)
            .expect("encode jpeg");
        assert!(valid_cached_image(&jpeg));
        let truncated = &jpeg[..jpeg.len() - 2];
        assert!(!valid_cached_image(truncated));
    }

    #[test]
    fn the_reveal_wash_is_stored_as_tiny_rgba() {
        let image = ::image::RgbaImage::from_pixel(60, 90, ::image::Rgba([20, 40, 80, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut png, ::image::ImageFormat::Png)
            .expect("encode png");
        let wash = placeholder(png.get_ref()).expect("decode wash");
        assert_eq!(wash.len(), PLACEHOLDER_BYTES);
    }
}
