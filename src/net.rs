//! Downloads: what the newest release is, fetching it, and checking it before anything opens it.

use crate::core::{Res, Why, clean, ext, hash, hex, now, read_json, walk, write_json};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub const NO_WINDOW: u32 = 0x0800_0000;
const MOST: u64 = 2 << 30;
const MOST_UNPACKED: u64 = 6 << 30;

#[derive(Clone)]
pub struct Net {
    agent: ureq::Agent,
    cache: PathBuf,
    /// Set to break off the running download.
    pub stop: Arc<AtomicBool>,
    /// Tests answer all addresses themselves, from this one.
    #[cfg(any(test, debug_assertions))]
    fake: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub sha: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Release {
    pub tag: String,
    pub assets: Vec<Asset>,
}

#[derive(Serialize, Deserialize, Default)]
struct Meta {
    etag: String,
    at: u64,
}

/// Several lists ask for the same page at once. Saved answers are read and written one at a time, or a save fails and a
/// reader finds half a file. Nobody waits for the internet with this.
fn my_turn() -> MutexGuard<'static, ()> {
    static SAVED: Mutex<()> = Mutex::new(());
    SAVED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn host(forge: &str) -> Res<&'static str> {
    match forge {
        "github" => Ok("github.com"),
        "codeberg" => Ok("codeberg.org"),
        "codefloe" => Ok("codefloe.com"),
        _ => Err("This mod has no download page Mangrove can read.".into()),
    }
}

/// `owner/name`, and nothing that could turn into another address.
pub fn repo_ok(r: &str) -> bool {
    r.split('/').count() == 2 && r.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
}

impl Net {
    pub fn new(cache: PathBuf) -> Net {
        // For trying a whole update against a server on this computer. Not in the released program.
        #[cfg(debug_assertions)]
        if let Ok(base) = std::env::var("MANGROVE_WEB") {
            return Net::faked(cache, &base);
        }
        Net::with(cache, true)
    }

    /// For tests: `https://` in every address becomes `base`.
    #[cfg(any(test, debug_assertions))]
    pub fn faked(cache: PathBuf, base: &str) -> Net {
        Net { fake: Some(base.into()), ..Net::with(cache, false) }
    }

    fn with(cache: PathBuf, https_only: bool) -> Net {
        let _ = fs::create_dir_all(&cache);
        let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
        let conf = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(https_only)
            .http_status_as_error(false)
            .user_agent(concat!("mangrove-mod-manager/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(12)))
            .timeout_recv_response(Some(Duration::from_secs(25)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .build();
        Net {
            agent: conf.into(),
            cache,
            stop: Arc::default(),
            #[cfg(any(test, debug_assertions))]
            fake: None,
        }
    }

    fn at(&self, url: &str) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
        #[cfg(any(test, debug_assertions))]
        if let Some(f) = &self.fake {
            return self.agent.get(url.replacen("https://", f, 1));
        }
        self.agent.get(url)
    }

    /// The saved answer while it is younger than `ttl` seconds, else a fresh one, else the saved one again.
    pub fn get(&self, url: &str, ttl: u64) -> Res<Vec<u8>> {
        self.saved_or_fresh(url, ttl, true)
    }

    /// `old_too`: an answer past its time is better than none. Not so for releases, where it hides an update.
    fn saved_or_fresh(&self, url: &str, ttl: u64, old_too: bool) -> Res<Vec<u8>> {
        let file = self.cache.join(&hex(&Sha256::digest(url))[..24]);
        let (meta, old): (Meta, _) = {
            let _turn = my_turn();
            (read_json(&file.with_extension("json")).unwrap_or_default(), fs::read(&file).ok())
        };
        if let Some(b) = old.as_ref().filter(|_| now().saturating_sub(meta.at) < ttl) {
            return Ok(b.clone());
        }
        match self.ask(url, if old.is_some() { &meta.etag } else { "" }) {
            Ok((None, etag)) => {
                let _turn = my_turn();
                write_json(&file.with_extension("json"), &Meta { etag, at: now() })?;
                old.ok_or("Empty answer".into())
            }
            Ok((Some(b), etag)) => {
                let _turn = my_turn();
                fs::write(&file, &b).why("cache")?;
                write_json(&file.with_extension("json"), &Meta { etag, at: now() })?;
                Ok(b)
            }
            Err(e) => old.filter(|_| old_too).ok_or(e),
        }
    }

    fn ask(&self, url: &str, etag: &str) -> Res<(Option<Vec<u8>>, String)> {
        let mut req = self.at(url);
        if !etag.is_empty() {
            req = req.header("If-None-Match", etag);
        }
        let mut r = req.call().why(url)?;
        let tag = r.headers().get("etag").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        match r.status().as_u16() {
            304 => Ok((None, etag.into())),
            200 => Ok((Some(r.body_mut().with_config().limit(24 << 20).read_to_vec().why(url)?), tag)),
            403 | 429 if url.starts_with("https://api.github.com/") => Err("GitHub answers only so many questions an hour, and those are used up. Try again in an hour.".into()),
            c => Err(format!("{url} answered {c}")),
        }
    }

    /// A copy of the last good one of something, for when a new one cannot be trusted.
    pub fn keep(&self, name: &str, b: &[u8]) {
        let _ = fs::write(self.cache.join(name), b);
    }
    pub fn kept(&self, name: &str) -> Option<Vec<u8>> {
        fs::read(self.cache.join(name)).ok()
    }

    /// One small file, not kept.
    pub fn raw(&self, url: &str, most: u64) -> Res<Vec<u8>> {
        let mut r = self.at(url).call().why(url)?;
        if r.status() != 200 {
            return Err(format!("{url} answered {}", r.status()));
        }
        r.body_mut().with_config().limit(most).read_to_vec().why(url)
    }

    /// The newest release's tag. For GitHub this is the page's own redirect, which has no hourly limit.
    pub fn newest(&self, forge: &str, repo: &str) -> Res<String> {
        if forge == "github"
            && let Some(tag) = self.latest(repo)?
        {
            return Ok(tag);
        }
        Ok(self.release(forge, repo)?.tag)
    }

    /// None when GitHub answers but names no release, which is so while there are only previews.
    fn latest(&self, repo: &str) -> Res<Option<String>> {
        let url = format!("https://github.com/{repo}/releases/latest");
        let r = self.at(&url).config().max_redirects(0).build().call().why(&url)?;
        if r.status().as_u16() >= 400 {
            return Err(format!("{url} answered {}", r.status().as_u16()));
        }
        let to = r.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or_default();
        Ok(to.split_once("/releases/tag/").map(|x| unescape(x.1)))
    }

    pub fn release(&self, forge: &str, repo: &str) -> Res<Release> {
        if !repo_ok(repo) {
            return Err(format!("{repo} is not a repository name."));
        }
        if forge != "github" {
            let url = format!("https://{}/api/v1/repos/{repo}/releases?limit=5&draft=false&pre-release=false", host(forge)?);
            return newest_of(&self.saved_or_fresh(&url, 300, false)?, host(forge)?, repo);
        }
        let api = format!("https://api.github.com/repos/{repo}/releases");
        if let Ok(b) = self.saved_or_fresh(&format!("{api}/latest"), 300, false)
            && let Ok(r) = newest_of(&b, "github.com", repo)
        {
            return Ok(r);
        }
        // Out of anonymous API calls: the release page names the same files and checksums.
        if let Some(tag) = self.latest(repo)? {
            let page = self.saved_or_fresh(&format!("https://github.com/{repo}/releases/expanded_assets/{}", escape(&tag)), 300, false)?;
            return Ok(Release { assets: page_assets(&String::from_utf8_lossy(&page), repo), tag });
        }
        // Only previews so far.
        newest_of(&self.saved_or_fresh(&format!("{api}?per_page=5"), 300, false)?, "github.com", repo)
    }

    /// Fetches one file and returns its SHA-256. Whatever goes wrong, nothing of it stays behind.
    pub fn download(&self, a: &Asset, to: &Path, tick: &dyn Fn(u64, u64)) -> Res<String> {
        self.fetch(a, to, tick).inspect_err(|_| drop(fs::remove_file(to)))
    }

    fn fetch(&self, a: &Asset, to: &Path, tick: &dyn Fn(u64, u64)) -> Res<String> {
        let mut r = self.at(&a.url).call().why("Download failed")?;
        if r.status() == 404 {
            return Err("The author has taken this file down. Open the mod's page to see what is there now.".into());
        }
        if r.status() != 200 {
            return Err(format!("Download failed: the server answered {}", r.status()));
        }
        let size = r.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0u64);
        let mut from = r.body_mut().with_config().limit(MOST).reader();
        let mut f = fs::File::create(to).why(to.display())?;
        let (mut h, mut buf, mut n) = (Sha256::new(), vec![0; 1 << 16], 0u64);
        loop {
            let k = from.read(&mut buf).why("Download stopped")?;
            if k == 0 {
                break;
            }
            if self.stop.load(Relaxed) {
                return Err("Stopped. Nothing was changed.".into());
            }
            h.update(&buf[..k]);
            f.write_all(&buf[..k]).why(to.display())?;
            n += k as u64;
            tick(n, size);
        }
        let sha = hex(&h.finalize());
        if size > 0 && n != size {
            return Err(format!("The download is incomplete ({n} of {size} bytes)."));
        }
        match a.sha.as_ref().filter(|w| !w.eq_ignore_ascii_case(&sha)) {
            Some(w) => Err(format!("The file does not match its published checksum, so it was deleted. Expected {w}, got {sha}.")),
            None => Ok(sha),
        }
    }
}

fn escape(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        match s.get(i + 1..i + 3).filter(|_| b[i] == b'%').and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(x) => {
                out.push(x);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn newest_of(json: &[u8], host: &str, repo: &str) -> Res<Release> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct R {
        tag_name: String,
        draft: bool,
        assets: Vec<A>,
    }
    #[derive(Deserialize)]
    struct A {
        name: String,
        browser_download_url: String,
        digest: Option<String>,
    }
    let v: serde_json::Value = serde_json::from_slice(json).why("Unreadable answer")?;
    let one = if v.is_array() { v.as_array().unwrap().iter().find(|r| r["draft"] != true).cloned() } else { Some(v) };
    let r: R = serde_json::from_value(one.ok_or(format!("{repo} has no release"))?).why("Unreadable answer")?;
    if r.draft || r.tag_name.is_empty() {
        return Err(format!("{repo} has no release"));
    }
    let start = format!("https://{host}/");
    let assets = r.assets.into_iter().filter(|a| a.browser_download_url.starts_with(&start));
    let assets = assets.map(|a| Asset { sha: a.digest.and_then(|d| Some(d.strip_prefix("sha256:")?.to_string())), name: a.name, url: a.browser_download_url });
    Ok(Release { tag: r.tag_name, assets: assets.collect() })
}

/// The file links of a GitHub release page, each followed by its checksum.
fn page_assets(html: &str, repo: &str) -> Vec<Asset> {
    let link = "href=\"/";
    let mut out = vec![];
    for part in html.split(link).skip(1) {
        let Some((path, rest)) = part.split_once('"') else { continue };
        let ours = path.to_lowercase().starts_with(&format!("{}/releases/download/", repo.to_lowercase()));
        if !ours {
            continue;
        }
        let sha = rest.split_once("sha256:").and_then(|x| x.1.get(..64)).filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()));
        out.push(Asset { name: unescape(path.rsplit('/').next().unwrap()), url: format!("https://github.com/{path}"), sha: sha.map(Into::into) });
    }
    out
}

/// Unpacks a zip, or copies a single file, into `dir`. Refuses anything that reaches outside it.
pub fn unpack(file: &Path, dir: &Path) -> Res<Vec<String>> {
    fs::create_dir_all(dir).why(dir.display())?;
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    if ext(&name) != "zip" {
        if !["dll", "asi", "luau", "lua"].contains(&&*ext(&name)) {
            return Err(format!("{name} is not something Mangrove can open. It takes .zip, .dll, .asi, .luau and .lua files."));
        }
        fs::copy(file, dir.join(&name)).why(&name)?;
        return Ok(vec![name]);
    }
    let mut z = zip::ZipArchive::new(fs::File::open(file).why(&name)?).why("This zip file is damaged")?;
    let mut total = 0;
    for i in 0..z.len() {
        let mut e = z.by_index(i).why("This zip file is damaged")?;
        let rel = e.name().why("This zip file is damaged")?.replace('\\', "/");
        let rel = rel.trim_start_matches("./").to_string();
        if e.is_dir() || rel.ends_with('/') {
            continue;
        }
        if !clean(&rel) || e.is_symlink() {
            return Err(format!("This zip has an unsafe entry ({rel}), so it was not opened."));
        }
        let to = dir.join(&rel);
        fs::create_dir_all(to.parent().unwrap()).why(&rel)?;
        let mut out = fs::File::create(&to).why(&rel)?;
        // The size in the header can lie, so count what really comes out.
        total += std::io::copy(&mut e.by_ref().take(MOST_UNPACKED - total + 1), &mut out).why(&rel)?;
        if total > MOST_UNPACKED {
            return Err("This zip unpacks to more than 6 GB, so it was stopped.".into());
        }
    }
    Ok(walk(dir))
}

/// Microsoft Defender's verdict on a folder. Anything but a clear "clean" is an error.
pub fn scan(dir: &Path) -> Res<()> {
    let platform = PathBuf::from(std::env::var_os("ProgramData").unwrap_or_default()).join(r"Microsoft\Windows Defender\Platform");
    let mut found: Vec<_> = fs::read_dir(platform).into_iter().flatten().flatten().map(|e| e.path().join("MpCmdRun.exe")).filter(|p| p.is_file()).collect();
    found.sort();
    let tool = found.pop().unwrap_or_else(|| PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_default()).join(r"Windows Defender\MpCmdRun.exe"));
    let before = walk(dir);
    let out = Command::new(tool).args(["-Scan", "-ScanType", "3", "-File"]).arg(dir).creation_flags(NO_WINDOW).output();
    let out = out.map_err(|_| "Microsoft Defender is not available, so this download could not be checked. You can switch the check off in Settings.")?;
    verdict(out.status.code(), &String::from_utf8_lossy(&out.stdout), before == walk(dir))
}

/// Defender answers 0 when it found nothing, but also when it removed the threat: then files are gone.
/// Its answer 2 means a threat or a failed scan.
fn verdict(code: Option<i32>, said: &str, untouched: bool) -> Res<()> {
    let threat = said.lines().find_map(|l| Some(l.strip_prefix("Threat")?.trim_start().strip_prefix(':')?.trim()));
    let skipped = said.to_lowercase().contains("skipped");
    match (code, threat) {
        (Some(0), None) if untouched && !skipped => Ok(()),
        (_, Some(t)) => Err(format!("Microsoft Defender found {t} in this download. Nothing was installed.")),
        _ if skipped => Err("Microsoft Defender skipped this download, probably because Mangrove's folder is on its list of exclusions. Take it off that list, or switch the check off in Settings.".into()),
        _ if !untouched => Err("Microsoft Defender removed a file from this download. Nothing was installed.".into()),
        _ => Err(format!("Microsoft Defender could not finish its check: {}", said.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("no answer"))),
    }
}

/// Checksum of a file the user brought, for the record.
pub fn local(file: &Path, dir: &Path) -> Res<(PathBuf, String)> {
    if file.is_dir() {
        return Err("That is a folder. Drop the mod's .zip, or its .asi, .dll or .luau file.".into());
    }
    let to = dir.join(file.file_name().ok_or("That is not a file.")?);
    fs::copy(file, &to).why(file.display())?;
    let sha = hash(&to)?;
    Ok((to, sha))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_answer_counts_as_clean() {
        assert!(verdict(Some(0), "Scanning found no threats.", true).is_ok());
        assert!(verdict(Some(0), "Scanning found no threats.", false).is_err());
        assert!(verdict(Some(2), "CmdTool: Failed with hr = 0x80508023", true).unwrap_err().contains("could not finish"));
        assert!(verdict(Some(2), "Threat                  : Trojan:Win32/X", true).unwrap_err().contains("Trojan:Win32/X"));
        assert!(verdict(None, "", true).is_err());
        assert!(verdict(Some(0), "Scanning C:\\x was skipped.", true).unwrap_err().contains("exclusions"));
    }

    #[test]
    fn reads_the_release_page() {
        let sha = "f2".repeat(32);
        let html = format!(
            r#"<a href="/O/R/releases/download/v1/My%20Mod.zip"><span>sha256:{sha}</span><a href="/O/R/archive/refs/tags/v1.zip">sha256:{sha}<a href="/evil/x/releases/download/v1/a.zip">"#
        );
        assert_eq!(page_assets(&html, "o/r"), [Asset { name: "My Mod.zip".into(), url: "https://github.com/O/R/releases/download/v1/My%20Mod.zip".into(), sha: Some(sha) }]);
        assert!(newest_of(br#"{"tag_name":"v1","assets":[{"name":"a","browser_download_url":"https://evil/a"}]}"#, "github.com", "o/r").unwrap().assets.is_empty());
        assert!(repo_ok("a/b.c") && !repo_ok("a/../b") && !repo_ok("a/..") && !repo_ok("a/b?x"));
    }
}
