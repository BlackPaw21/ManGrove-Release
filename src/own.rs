//! Mangrove's own updates, from the releases of its repository. Nothing here runs unless the user asks.

use crate::{
    core::{Res, Why, ext, newer, rename},
    flow::progress,
    net::{self, Net},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

/// Where the releases are. A fork that changes it in Cargo.toml updates from its own releases.
pub const PAGE: &str = env!("CARGO_PKG_REPOSITORY");

/// The GitHub profile that Mangrove comes from, and its name.
pub fn author() -> (&'static str, &'static str) {
    let page = PAGE.rsplit_once('/').map_or(PAGE, |x| x.0);
    (page, page.rsplit('/').next().unwrap_or(page))
}
pub const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
/// Tells the new version to wait until the old one has let go of the data folder.
pub const UPDATED: &str = "--updated";
/// The program was replaced: `main` opens the new one once the window is closed.
pub static RESTART: AtomicBool = AtomicBool::new(false);

/// Mangrove's other page, in case the one on GitHub is ever gone. Nothing is installed from there by itself.
pub const SPARE: &str = "https://git.gtahub.st/BlackPaw21/Mangrove-Official";
pub const GONE: &str = "Mangrove's page on GitHub is gone. Settings links its other page.";

fn repo() -> &'static str {
    PAGE.trim_start_matches("https://github.com/")
}

/// The version there is to update to, if any.
pub fn newest(net: &Net) -> Res<Option<String>> {
    match net.newest("github", repo()) {
        Ok(tag) => Ok(newer(&tag, VERSION).then_some(tag)),
        Err(e) if e.ends_with("answered 404") => Err(GONE.into()),
        Err(e) if e.ends_with("has no release") => Err("There is no published Mangrove release yet.".into()),
        Err(e) => Err(e),
    }
}

/// Fetches, checks and tries the newest version, then puts it in this one's place.
pub fn update(net: &Net, home: &Path, defender: bool, say: &dyn Fn(String)) -> Res<()> {
    let r = net.release("github", repo())?;
    if !newer(&r.tag, VERSION) {
        return Err("The new version cannot be read yet. Try again in a while.".into());
    }
    let zip = r.assets.iter().find(|a| ext(&a.name) == "zip").ok_or("The new version has no download yet. Try again in a while.")?;
    if zip.sha.is_none() {
        return Err("The new version has no published checksum, so it was not installed.".into());
    }
    let (dir, x) = (home.join("tmp/own"), home.join("tmp/own/x"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).why("Could not create a work folder")?;
    let file = dir.join("Mangrove.zip");
    net.download(zip, &file, &|n, all| say(progress("Mangrove", n, all)))?;
    let files = net::unpack(&file, &x)?;
    if defender {
        say("Defender is checking Mangrove".into());
        net::scan(&dir)?;
    }
    let new = files.iter().find(|f| f.eq_ignore_ascii_case("Mangrove.exe")).ok_or("The new version's download has no Mangrove.exe in it.")?;
    // One that does not start would lock the user out. One with another number would be offered again and again.
    if version_of(&x.join(new)).as_deref() != Some(&r.tag) {
        return Err(format!("Mangrove {} does not start on this computer, so yours was kept.", r.tag));
    }
    let exe = exe(home);
    swap(&x.join(new), &exe)?;
    // The licence texts that come with it.
    for f in files.iter().filter(|f| *f != new && !f.contains('/')) {
        let _ = fs::copy(x.join(f), exe.with_file_name(f));
    }
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

/// Windows lets a running program be renamed, but not overwritten.
fn swap(new: &Path, exe: &Path) -> Res<()> {
    let (next, old) = (exe.with_extension("new"), exe.with_extension("old"));
    let _ = fs::remove_file(&old);
    let r = fs::copy(new, &next).and_then(|_| rename(exe, &old)).and_then(|_| rename(&next, exe).inspect_err(|_| drop(rename(&old, exe))));
    r.inspect_err(|_| drop(fs::remove_file(&next))).why("Mangrove could not replace itself, so yours was kept")
}

/// Takes away the version that was replaced. While it still runs, the next start does.
pub fn tidy(home: &Path) {
    let _ = fs::remove_file(exe(home).with_extension("old"));
}

#[cfg(not(test))]
fn exe(_: &Path) -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}
#[cfg(not(test))]
fn version_of(exe: &Path) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new(exe).arg("version").creation_flags(net::NO_WINDOW).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().into())
}

/// Tests replace a text file instead of the test program. Its words are its version.
#[cfg(test)]
fn exe(home: &Path) -> PathBuf {
    home.join("Mangrove.exe")
}
#[cfg(test)]
fn version_of(exe: &Path) -> Option<String> {
    fs::read_to_string(exe).ok()
}
