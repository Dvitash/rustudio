//! Linux headless visual assets. This is not an account session: only a numeric
//! asset descriptor request gets the key. Never log headers, URLs or bodies.
use super::{AssetRef, Duration, LazyLock};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use ureq::http::{HeaderValue, Uri};

const MAX_BYTES: u64 = 32 << 20;
const SHARDS: u64 = 64;
const ENTRIES: usize = 128;

fn owner_only(meta: &fs::Metadata) -> bool {
    // SAFETY: geteuid takes no arguments and always succeeds.
    meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0
}

fn key(path: &Path) -> Option<HeaderValue> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || !owner_only(&meta) {
        return None;
    }
    for line in io::BufReader::new(file).lines() {
        let line = line.ok()?;
        let line = line.trim();
        let Some(value) = line
            .strip_prefix("export ")
            .unwrap_or(line)
            .strip_prefix("ROBLOX_ASSET_KEY=")
        else {
            continue;
        };
        let value = value.trim().trim_matches(['\'', '"']);
        if value.is_empty() {
            return None;
        }
        let mut header = HeaderValue::from_str(value).ok()?;
        header.set_sensitive(true);
        return Some(header);
    }
    None
}

fn cdn(url: &str) -> Option<Uri> {
    let uri: Uri = url.parse().ok()?;
    let host = uri.host()?;
    if uri.scheme_str() != Some("https")
        || uri.authority()?.as_str() != host
        || !(host.ends_with(".rbxcdn.com") || host == "contentdelivery.roblox.com")
        || host.starts_with('.')
    {
        return None;
    }
    Some(uri)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Descriptor {
    asset_type_id: u32,
    location: String,
}

/// Roblox AssetType ids: Image, TShirt, Mesh, Shirt, Pants and Decal. Classic
/// clothing is a one-instance wrapper around an image, as a Decal is, and
/// `valid` holds it to that. Never import a private model, place or script.
fn visual_type(id: u32) -> bool {
    matches!(id, 1 | 2 | 4 | 11 | 12 | 13)
}

fn fetch(a: AssetRef) -> Result<Vec<u8>, String> {
    #[cfg(test)]
    if let Some(answer) = super::test_delivery::keyed(a.id) {
        return answer;
    }
    static KEY: LazyLock<Option<HeaderValue>> =
        LazyLock::new(|| key(&crate::paths::config().join("roblox/credentials.env")));
    let Some(key) = KEY.as_ref() else {
        let why = "asset delivery key missing or not private";
        if a.version.is_none() {
            super::note_refused(a.id, why);
        }
        return Err(why.into());
    };
    let mut url = format!(
        "https://apis.roblox.com/asset-delivery-api/v1/assetId/{}",
        a.id
    );
    if let Some(version) = a.version {
        url.push_str(&format!("/version/{version}"));
    }
    // A redirect on the authenticated request must never carry the key elsewhere.
    static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_global(Some(Duration::from_secs(12)))
            .build()
            .into()
    });
    static LIMIT: LazyLock<super::AssetDownloads> =
        LazyLock::new(|| super::AssetDownloads::new(super::ASSET_BACKOFF));
    let mut permit = LIMIT.acquire(super::Instant::now(), 8);
    let mut response = AGENT
        .get(url)
        .header("x-api-key", key.clone())
        .call()
        .map_err(|_| "asset delivery connection failed")?;
    if response.status() != 200 {
        let status = response.status().as_u16();
        if status == 429 {
            let pause = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| super::retry_after_delay(v, super::SystemTime::now()))
                .unwrap_or(super::ASSET_BACKOFF[0]);
            permit.pause_until = Some(super::Instant::now() + pause);
        }
        let why = format!("asset delivery HTTP {status}");
        if a.version.is_none() && matches!(status, 400 | 401 | 403 | 404) {
            super::note_refused(a.id, &why);
        }
        return Err(why);
    }
    let descriptor = response
        .body_mut()
        .with_config()
        .limit(64 << 10)
        .read_to_vec()
        .map_err(|_| "asset descriptor read failed")?;
    let desc: Descriptor =
        serde_json::from_slice(&descriptor).map_err(|_| "invalid asset descriptor")?;
    if !visual_type(desc.asset_type_id) {
        let why = format!("not a visual asset (type {})", desc.asset_type_id);
        if a.version.is_none() {
            super::note_refused(a.id, &why);
        }
        return Err(why);
    }
    // The descriptor can name the content delivery gateway instead of the CDN.
    // Follow at most one hop, with a fresh anonymous GET and the same host policy.
    let get = |url: &str| {
        let location = cdn(url).ok_or("invalid asset CDN location")?;
        AGENT
            .get(location)
            .call()
            .map_err(|_| "asset CDN connection failed")
    };
    let mut response = get(&desc.location)?;
    if response.status().is_redirection() {
        let next = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .ok_or("invalid asset CDN redirect")?;
        response = get(next)?;
    }
    if response.status() != 200 {
        return Err(format!("asset CDN HTTP {}", response.status().as_u16()));
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_vec()
        .map_err(|_| "asset CDN read failed or exceeded 32 MiB")?;
    if !valid(&bytes) {
        return Err("invalid visual asset data".into());
    }
    Ok(bytes)
}

fn valid(bytes: &[u8]) -> bool {
    bytes.starts_with(b"version ")
        || super::image_magic(bytes)
        || (super::is_texture_wrapper(bytes) && super::wrapper_xml_image(bytes, true).is_ok())
}

// Separate from the public cache, even with a permissive umask. Shard the
// eviction scan and writer lock so cache hits never wait behind downloads.
fn path(a: AssetRef) -> PathBuf {
    let public = super::cache_path(a);
    super::cache_dir()
        .join("private-visuals")
        .join(format!("{:02x}", a.id % SHARDS))
        .join(public.file_name().unwrap())
}

pub(super) fn cached(a: AssetRef) -> bool {
    path(a)
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && owner_only(&m) && (1..=MAX_BYTES).contains(&m.len()))
}

pub(super) fn read(a: AssetRef) -> Option<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path(a))
        .ok()?;
    let meta = file.metadata().ok()?;
    if !owner_only(&meta) || !meta.is_file() || !(1..=MAX_BYTES).contains(&meta.len()) {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.read_to_end(&mut bytes).ok()?;
    valid(&bytes).then_some(bytes)
}

fn store(path: &Path, bytes: &[u8], capacity: u64, entries: usize) -> io::Result<()> {
    let dir = path.parent().unwrap();
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    for folder in [dir.parent().unwrap(), dir] {
        let meta = folder.symlink_metadata()?;
        if !meta.is_dir() || !owner_only(&meta) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    let lock = File::open(dir)?;
    lock.lock()?;
    let tmp = dir.join("incoming");
    if tmp.exists() {
        fs::remove_file(&tmp)?;
    }
    let mut old = Vec::new();
    let mut size = bytes.len() as u64;
    for item in fs::read_dir(dir)? {
        let item = item?;
        let name = item.path();
        if name.extension().is_some_and(|e| e == "bin") && item.file_type()?.is_file() {
            let meta = item.metadata()?;
            size += meta.len();
            old.push((meta.modified()?, name, meta.len()));
        }
    }
    if old.len() >= entries || size > capacity {
        old.sort_unstable_by_key(|e| e.0);
        let mut count = old.len();
        for (_, file, len) in old {
            if count < entries && size <= capacity {
                break;
            }
            fs::remove_file(file)?;
            count -= 1;
            size -= len;
        }
    }
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(bytes)?;
    fs::rename(tmp, path)
}

/// Respect Retry-After without sleeping through the shot. While the public
/// endpoint cools down, use the separate Open Cloud quota for visual assets.
pub(super) fn public_single(id: u64) -> super::DownloadResult {
    use super::{AssetDownloadError, Instant, SystemTime, ASSET_DOWNLOADS, MAX_ASSET_DOWNLOADS};
    static RESUME: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    let _permit = ASSET_DOWNLOADS.acquire(Instant::now(), MAX_ASSET_DOWNLOADS);
    if RESUME
        .lock()
        .unwrap()
        .is_some_and(|until| Instant::now() < until)
    {
        return Err(AssetDownloadError::Other(rustudio_account::Error::new(
            "anonymous delivery cooling down",
        )));
    }
    let result = super::public_asset_typed(id);
    if let Err(AssetDownloadError::Transient {
        status: 429,
        retry_after,
        ..
    }) = &result
    {
        let pause = retry_after
            .as_ref()
            .and_then(|v| v.to_str().ok())
            .and_then(|v| super::retry_after_delay(v, SystemTime::now()))
            .unwrap_or(super::ASSET_BACKOFF[0]);
        let mut resume = RESUME.lock().unwrap();
        *resume = (*resume).max(Some(Instant::now() + pause));
    }
    result
}

const CACHE_WRITE_FAILED: &str = "public asset cache write failed";

/// Anonymous delivery only. All a sound or an animation can have here (the
/// keyed endpoint's answer for them is always refused, see `visual_type`),
/// and the first half of `download`. Shared per asset apart from the whole
/// download: a sound waits for these bytes, never for the keyed request (and
/// its Retry-After) of someone who asked for the same id as an image.
pub(super) fn anonymous(a: AssetRef) -> Result<super::Arc<Vec<u8>>, String> {
    static INFLIGHT: super::InflightMap = LazyLock::new(Default::default);
    if a.version.is_some() {
        return Err("anonymous delivery serves no asset versions".into());
    }
    super::download_shared_in(&INFLIGHT, a, || {
        let file = super::cache_path(a);
        if let Some(bytes) = super::read_cache_file(&file) {
            return Ok(bytes);
        }
        let bytes = super::download_public_batched(a.id).map_err(|error| {
            let why = error.to_string();
            // A 429, a cooldown or a broken link is not a refusal.
            if matches!(error, super::AssetDownloadError::Refused(_)) {
                super::note_refused_for(a.id, super::AssetUse::SoundOrAnimation, &super::not_visual(&why));
            }
            why
        })?;
        super::write_cache_file(&file, &bytes).map_err(|_| CACHE_WRITE_FAILED)?;
        Ok(bytes)
    })
}

pub(super) fn download(a: AssetRef) -> Result<Vec<u8>, String> {
    if a.version.is_none() {
        match anonymous(a) {
            Ok(bytes) => return Ok(super::Arc::unwrap_or_clone(bytes)),
            Err(why) if why == CACHE_WRITE_FAILED => return Err(why),
            Err(_) => {}
        }
    }
    let bytes = fetch(a)?;
    store(&path(a), &bytes, MAX_BYTES, ENTRIES).map_err(|_| "private visual cache write failed")?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn only_roblox_cdn_descriptors() {
        assert!(cdn("https://fts.rbxcdn.com/item?signature=x").is_some());
        assert!(cdn("https://contentdelivery.roblox.com/item").is_some());
        for bad in [
            "http://fts.rbxcdn.com/i",
            "https://evilrbxcdn.com/i",
            "https://contentdelivery.roblox.com.evil.org/i",
            "https://x.rbxcdn.com.evil.org/i",
            "https://evil.org@x.rbxcdn.com/i",
            "https://x.rbxcdn.com:8080/i",
            "file:///tmp/i",
        ] {
            assert!(cdn(bad).is_none());
        }
        assert!(!valid(b"{\"errors\":[]}"));
        assert!(!valid(b"<html>Access denied</html>"));
    }

    #[test]
    fn classic_clothing_wrappers_are_visual_assets() {
        for id in [1, 2, 4, 11, 12, 13] {
            assert!(visual_type(id));
        }
        // Audio, Lua, Place, Model, Animation, MeshPart.
        for id in [3, 5, 9, 10, 24, 40] {
            assert!(!visual_type(id));
        }
        let item = |class: &str, field: &str| {
            format!(
                r#"<Item class="{class}"><Properties><Content name="{field}"><url>http://www.roblox.com/asset/?id=1</url></Content></Properties></Item>"#
            )
        };
        let file = |items: &str| format!(r#"<roblox version="4">{items}</roblox>"#);
        for (class, field) in [
            ("Shirt", "ShirtTemplate"),
            ("Pants", "PantsTemplate"),
            ("ShirtGraphic", "Graphic"),
        ] {
            let one = item(class, field);
            assert!(valid(file(&one).as_bytes()), "{class}");
            assert!(!valid(file(&one.repeat(2)).as_bytes()), "two {class}");
        }
        assert!(!valid(file(r#"<Item class="Script"></Item>"#).as_bytes()));
    }

    #[test]
    fn private_files_and_cache_limits() {
        let root = std::env::temp_dir().join(format!("visual-test-{}", std::process::id()));
        let dir = root.join("private/01");
        store(&dir.join("1.bin"), b"12345", 8, 2).unwrap();
        store(&dir.join("2.bin"), b"67890", 8, 2).unwrap();
        assert!(!dir.join("1.bin").exists());
        assert_eq!(fs::read(dir.join("2.bin")).unwrap(), b"67890");
        store(&dir.join("3.bin"), b"x", 8, 2).unwrap();
        store(&dir.join("4.bin"), b"y", 8, 2).unwrap();
        assert_eq!(dir.read_dir().unwrap().count(), 2);
        assert!(owner_only(&dir.metadata().unwrap()));
        let path = dir.join("4.bin");
        assert!(owner_only(&path.metadata().unwrap()));
        fs::write(&path, "OTHER=ignore\nexport ROBLOX_ASSET_KEY='example'\n").unwrap();
        assert!(key(&path).unwrap().is_sensitive());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(key(&path).is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
