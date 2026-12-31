//! Everything that changes the runner's folders: install, switch, remove, undo, save copies.

use crate::runner::Runner;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt::Display,
    fs,
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub type Res<T> = Result<T, String>;

pub trait Why<T> {
    fn why(self, what: impl Display) -> Res<T>;
}
impl<T, E: Display> Why<T> for Result<T, E> {
    fn why(self, what: impl Display) -> Res<T> {
        self.map_err(|e| format!("{what}: {e}"))
    }
}

pub const VISE: &str = "github:letilav0/vise";
const VISE_LIST: &str = ".vise-install-manifest.json";
/// VISE's own trainer. Nothing else in VISE needs it.
const VISE_MENU: &str = "plugins/vise-menu.asi";
pub const FLAMINGO: &str = "github:blackpaw21/flamingo";
const OFF: &str = ".disabled";
/// While this file exists, some runners load nothing from their mods folder.
const ALL_OFF: &str = "mods/all-off.txt";
const LOADED: [&str; 3] = ["mods", "plugins", "scripts"];
const KEEP_UNDO: usize = 3;
const KEEP_SAVES: usize = 10;

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Mod {
    pub name: String,
    pub author: String,
    /// github, codeberg or codefloe. Empty for a mod without a known home.
    pub forge: String,
    pub repo: String,
    pub page: String,
    pub tag: String,
    pub asset: String,
    /// Path below the runner's folder, as when switched on, and the SHA-256 it was shipped with.
    pub files: BTreeMap<String, String>,
    /// Settings files that updates must leave alone once edited.
    pub keep: BTreeSet<String>,
    pub hold: bool,
    /// Switched off when it was last whole. Where its files lie says so too, but those can get lost.
    pub off: bool,
    /// Its own installer places the files. We switch it and report updates, nothing more.
    pub own_installer: bool,
    /// Keys that Mangrove changed in its settings, by the key its author chose.
    pub keys: BTreeMap<String, String>,
    pub at: u64,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Other {
    pub runner: Runner,
    pub mods: BTreeMap<String, Mod>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct State {
    /// The runner that `mods` belong to.
    pub runner: Runner,
    /// The other runners on this PC, each with its own mods.
    pub others: Vec<Other>,
    pub launcher: PathBuf,
    pub mods: BTreeMap<String, Mod>,
    pub latest: BTreeMap<String, String>,
    pub ask_before_updates: bool,
    /// Microsoft Defender looks at every download.
    pub scan: bool,
    pub day: bool,
    /// My mods as a list instead of the cover.
    pub list: bool,
    /// Runners that the search finds and the user does not want to see.
    pub ignored: Vec<PathBuf>,
    /// Only warn about mods that get in each other's way.
    pub leave_conflicts: bool,
    /// Which mod won, by the pair that got in each other's way.
    pub settled: BTreeMap<String, String>,
    /// The sites that Browse leaves out, by name.
    pub off: Vec<String>,
}

impl State {
    /// What the window can change by itself, and nothing else.
    pub fn take_settings(&mut self, new: &State) {
        self.choose(new.runner.clone());
        (self.launcher, self.ask_before_updates) = (new.launcher.clone(), new.ask_before_updates);
        (self.scan, self.day, self.list) = (new.scan, new.day, new.list);
        (self.leave_conflicts, self.off) = (new.leave_conflicts, new.off.clone());
    }

    /// Every runner with its mods, the chosen one first.
    pub fn runners(&self) -> impl Iterator<Item = (&Runner, &BTreeMap<String, Mod>)> {
        std::iter::once((&self.runner, &self.mods)).chain(self.others.iter().map(|o| (&o.runner, &o.mods))).filter(|r| !r.0.exe.as_os_str().is_empty())
    }
    pub fn lists(&self, r: &Runner) -> bool {
        self.runners().any(|x| x.0.same(r))
    }
    /// The name of a runner, with its folder when another one has the same name.
    pub fn called(&self, r: &Runner) -> String {
        let alike = self.runners().filter(|x| x.0.kind.name == r.kind.name).count() > 1;
        let dir = r.exe.parent().map(|d| if d.ends_with("bin") { d.parent().unwrap_or(d) } else { d }).and_then(|d| d.file_name());
        dir.filter(|_| alike).map_or(r.kind.name.clone(), |d| format!("{} ({})", r.kind.name, d.to_string_lossy()))
    }
    pub fn mods_of(&self, r: &Runner) -> BTreeMap<String, Mod> {
        self.runners().find(|x| x.0.same(r)).map(|x| x.1.clone()).unwrap_or_default()
    }

    /// Whose file this is, switched on or off.
    pub fn owner(&self, rel: &str, but: &str) -> Option<(&String, &Mod)> {
        let other = twin(rel);
        let hit = |f: &String| same(f, rel) || other.as_ref().is_some_and(|t| same(f, t));
        self.mods.iter().find(|(id, m)| *id != but && m.files.keys().any(hit))
    }

    /// Changes to another runner. The mods of the one before are kept with it.
    pub fn choose(&mut self, r: Runner) {
        if r.same(&self.runner) {
            self.runner = r;
            return;
        }
        let mods = self.others.iter().position(|o| o.runner.same(&r)).map(|i| self.others.remove(i).mods).unwrap_or_default();
        let old = Other { runner: std::mem::replace(&mut self.runner, r), mods: std::mem::replace(&mut self.mods, mods) };
        if !old.runner.exe.as_os_str().is_empty() {
            self.others.push(old);
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Undo {
    pub id: String,
    pub what: String,
    pub at: u64,
    /// Whose folders it changed.
    place: Runner,
    before: Option<Mod>,
    saved: Vec<String>,
    created: Vec<String>,
    done: bool,
    #[serde(skip)]
    pub dir: PathBuf,
}

pub struct SaveCopy {
    pub at: u64,
    pub size: u64,
    pub dir: PathBuf,
}

/// Size and time of the last change.
type Stamp = (u64, SystemTime);

pub struct Core {
    pub home: PathBuf,
    pub st: State,
    /// What was staged since the start, or failed to be.
    tried: HashSet<(PathBuf, Stamp)>,
    /// Held open so that no second Mangrove works on the same records.
    _only: fs::File,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn hash(p: &Path) -> Res<String> {
    let mut f = fs::File::open(p).why(p.display())?;
    let (mut h, mut buf) = (Sha256::new(), vec![0; 1 << 16]);
    loop {
        match f.read(&mut buf).why(p.display())? {
            0 => return Ok(hex(&h.finalize())),
            n => h.update(&buf[..n]),
        }
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn read_json<T: DeserializeOwned>(p: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

/// Never leaves a half-written file behind.
pub fn write_json(p: &Path, v: &impl Serialize) -> Res<()> {
    let tmp = p.with_extension("tmp");
    let mut f = fs::File::create(&tmp).why(p.display())?;
    f.write_all(&serde_json::to_vec_pretty(v).why("json")?).and_then(|_| f.sync_all()).why(p.display())?;
    drop(f);
    rename(&tmp, p).why(p.display())
}

/// Virus scanners hold a new file for a moment, so a refusal is asked again.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 0..8 {
        match fs::rename(from, to) {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32)) => thread::sleep(Duration::from_millis(50)),
            r => return r,
        }
    }
    fs::rename(from, to)
}

/// Windows neither replaces nor deletes a file marked read-only.
#[allow(clippy::permissions_set_readonly_false)]
fn unlock(p: &Path) {
    if let Ok(mut m) = fs::metadata(p).map(|m| m.permissions())
        && m.readonly()
    {
        m.set_readonly(false);
        let _ = fs::set_permissions(p, m);
    }
}

/// A file has this name until it is whole.
fn half(dst: &Path) -> PathBuf {
    let mut tmp = dst.as_os_str().to_owned();
    tmp.push(".mangrove-new");
    tmp.into()
}

fn put(src: &Path, dst: &Path) -> Res<()> {
    place(src, dst, false)
}

/// With `link` both names share one file, which takes no space and only works on one drive. Otherwise it is copied.
/// Deleting or replacing one leaves the other. Only writing into it changes both, so `restore` looks at the checksum.
fn place(src: &Path, dst: &Path, link: bool) -> Res<()> {
    let tmp = half(dst);
    fs::create_dir_all(dst.parent().unwrap()).why(dst.display())?;
    unlock(dst);
    let _ = fs::remove_file(&tmp);
    let linked = link && fs::hard_link(src, &tmp).is_ok();
    let copied = if linked { Ok(()) } else { fs::copy(src, &tmp).map(drop) }.map(|_| unlock(&tmp));
    copied.and_then(|_| rename(&tmp, dst)).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Could not write {}: {e}", dst.display())
    })
}

/// Deletes one file, and the folders below `mods` and the like that this leaves empty.
fn remove(p: &Path) -> Res<()> {
    // A folder of that name is not a file we placed.
    if p.is_dir() {
        return Ok(());
    }
    unlock(p);
    match fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Could not remove {}: {e}", p.display())),
        gone => {
            let base = |d: &Path| d.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            // Looked into first, because a link to a folder can be deleted while there is something in it.
            let done = |d: &&Path| [".disabled", "mods", "plugins", "scripts", "packages"].contains(&&*base(d)) || !fs::read_dir(d).is_ok_and(|mut x| x.next().is_none());
            let mut d = p.parent().filter(|_| gone.is_ok());
            while let Some(x) = d.filter(|x| !done(x) && fs::remove_dir(x).is_ok()) {
                d = x.parent();
            }
            Ok(())
        }
    }
}

pub fn walk(dir: &Path) -> Vec<String> {
    fn go(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let (p, kind) = (e.path(), e.file_type());
            if kind.as_ref().is_ok_and(|k| k.is_dir()) {
                go(base, &p, out);
            } else if kind.is_ok_and(|k| k.is_file()) {
                out.push(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = vec![];
    go(dir, dir, &mut out);
    out.sort();
    out
}

pub fn ext(p: &str) -> String {
    base(p).rsplit_once('.').map_or(String::new(), |x| x.1.to_lowercase())
}
pub fn base(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// A plain path that stays below the folder it is joined to, on Windows too.
pub fn clean(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.contains([':', '\\', '*', '?', '"', '<', '>', '|'])
        && !rel.chars().any(char::is_control)
        && rel.split('/').all(|c| !c.is_empty() && !c.ends_with(['.', ' ']))
        && Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)))
}

pub fn allowed(run: &Runner, rel: &str) -> Res<()> {
    let low = rel.to_lowercase();
    let own = run.owns(rel) || low == "sdl3.dll"
        || ["data", "cache", "d3d12", "dlss", "dlss-int8", "dlss-nr-compat", "fsr", "mfg", "streamline", "xess", "linux", "licenses", "webview", "launcher-config.json"].contains(&low.split('/').next().unwrap());
    if !clean(rel) || own {
        return Err(format!("This mod wants to write to {rel}, which belongs to the runner or your saves."));
    }
    if run.takes(rel) { Ok(()) } else { Err(format!("{} only loads mods from its mods folder, and this one needs {rel} beside the program.", run.kind.name)) }
}

/// The file whose place decides whether a mod is loaded: directly in a loader folder, or VISE's own entry.
pub fn loads(rel: &str) -> bool {
    match rel.split('/').collect::<Vec<_>>()[..] {
        [one] => same(one, "xinput1_4.dll"),
        [dir, file] => LOADED.iter().any(|d| same(d, dir)) && ["dll", "asi", "luau", "lua"].contains(&&*ext(file)),
        _ => false,
    }
}

/// The folder for what is off, in the words of the program that loads from `dir`: VISE for plugins and scripts,
/// the runner's own launcher for mods. So each of them sees what the other switched.
fn off_dir(dir: &str) -> String {
    if same(dir, "mods") { format!("{dir}/disabled") } else { format!("{dir}/{OFF}") }
}
/// Where a loaded file lies while its mod is off.
fn off_path(rel: &str) -> String {
    match rel.rsplit_once('/') {
        Some((dir, file)) => format!("{}/{file}", off_dir(dir)),
        None => format!("{OFF}/{rel}"),
    }
}
/// The same file's other place, whichever of the two `rel` is.
fn twin(rel: &str) -> Option<String> {
    if loads(rel) {
        return Some(off_path(rel));
    }
    let (dir, file) = rel.rsplit_once('/')?;
    let on = dir.rsplit_once('/').map_or(file.into(), |(top, _)| format!("{top}/{file}"));
    (loads(&on) && same(&off_path(&on), rel)).then_some(on)
}

/// The path a mod's file has right now, or None when it is missing.
pub fn placed(run: &Runner, rel: &str) -> Option<String> {
    let there = |r: &String| run.at(r).is_file();
    Some(rel.to_string()).filter(there).or_else(|| twin(rel).filter(there))
}

/// None when the mod has nothing the game loads by itself.
pub fn on(run: &Runner, m: &Mod) -> Option<bool> {
    let files: Vec<_> = m.files.keys().filter(|f| loads(f)).collect();
    if files.is_empty() { None } else { Some(files.iter().any(|f| run.at(f).is_file())) }
}

/// The number Windows gives a key. Only for keys that stand for one thing in the whole game: a letter
/// such as E often means something else in every place, so two mods can share it.
pub fn code(key: &str) -> Option<u32> {
    let f = key.strip_prefix(['F', 'f']).and_then(|n| n.parse().ok()).filter(|n| (1..=24).contains(n));
    let named = ["PageUp", "PageDown", "End", "Home", "Insert", "Delete"].iter().position(|k| k.eq_ignore_ascii_case(key));
    f.map(|n: u32| 0x6F + n).or(named.map(|i| [0x21, 0x22, 0x23, 0x24, 0x2D, 0x2E][i]))
}

/// A line of settings such as `MenuKey = F4`, `key_menu=115` or `Key=0x73` with another key in it.
fn with_key(line: &str, from: &str, to: &str) -> Option<String> {
    let (name, value) = line.split_once('=')?;
    let low = name.trim().to_lowercase();
    if low.starts_with(['#', ';', '[', '/']) {
        return None;
    }
    let is = |words: &[&str]| words.iter().any(|w| low.contains(w));
    let old = value.split(['#', ';']).next()?.trim().trim_matches('"');
    let hex = old.to_lowercase().strip_prefix("0x").map(String::from);
    let number = hex.as_ref().map_or(old.parse().ok(), |h| u32::from_str_radix(h, 16).ok());
    let new = if old.eq_ignore_ascii_case(from) && is(&["key", "bind", "toggle", "menu", "open"]) {
        to.to_string()
    } else if number.is_some() && number == code(from) && is(&["key", "vk", "bind"]) {
        let n = code(to)?;
        if hex.is_some() { format!("0x{n:02X}") } else { n.to_string() }
    } else {
        return None;
    };
    let at = name.len() + 1 + value.find(old)?;
    Some(format!("{}{new}{}", &line[..at], &line[at + old.len()..]))
}

fn settings(m: &Mod, rel: &str) -> bool {
    ["ini", "cfg", "toml", "json", "xml", "yaml", "yml", "txt"].contains(&&*ext(rel)) || m.keep.iter().any(|k| same(k, rel))
}

/// Whether the staged file follows the one in the runner's folder. That is so for settings, and for all of a mod that
/// no page offers as it is here. Any other file is staged as its author shipped it.
fn follows(m: &Mod, rel: &str) -> bool {
    m.repo.is_empty() || m.tag.is_empty() || settings(m, rel)
}

/// What a release calls itself before its number: "frozenrivals" for frozen-rivals-v1.0, nothing for v1.0 or beta-2.
pub fn line(tag: &str) -> String {
    let stage = ["v", "ver", "version", "release", "rel", "build", "alpha", "beta", "rc", "pre", "preview", "prerelease", "test", "hotfix", "update"];
    let head = tag.split(|c: char| c.is_ascii_digit()).next().unwrap_or_default().to_lowercase();
    head.split(|c: char| !c.is_alphanumeric()).filter(|w| !stage.contains(w)).collect()
}

/// Compares versions number by number: v1.10 is newer than v1.9, and v1.0 than v1.0-beta2.
/// ponytail: tags without numbers ("nightly") never count as newer. Compare dates if a mod needs it.
/// Releases named after different mods are never versions of each other.
pub fn newer(a: &str, b: &str) -> bool {
    let (x, y) = (line(a), line(b));
    if !x.is_empty() && !y.is_empty() && x != y {
        return false;
    }
    let read = |s: &str| {
        let s = s.trim_start_matches(|c: char| !c.is_ascii_digit()).split('+').next().unwrap().to_string();
        let (main, pre) = s.split_once('-').map_or((s.clone(), None), |(m, p)| (m.into(), Some(p.to_string())));
        let mut n: Vec<u64> = main.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
        while n.last() == Some(&0) {
            n.pop();
        }
        (n, pre.is_none(), pre)
    };
    !a.is_empty() && read(a) > read(b)
}

fn label(old: &Mod, new: &Mod) -> String {
    let t = match (&*old.tag, &*new.tag) {
        _ if old.files.is_empty() => format!("Installed {} {}", new.name, new.tag),
        (a, "") if !a.is_empty() => format!("Replaced {} {a} with your own file", new.name),
        ("", b) if !b.is_empty() => format!("Updated {} to {b}", new.name),
        (a, b) if a == b => format!("Reinstalled {} {b}", new.name),
        (a, b) => format!("Updated {} from {a} to {b}", new.name),
    };
    t.trim().into()
}

impl Core {
    /// Also finishes what a crash interrupted, by putting the old files back.
    pub fn open(home: PathBuf) -> Res<Core> {
        let cannot = |e: std::io::Error| format!("Mangrove keeps its data beside itself, but it may not write to {}. Move Mangrove to a folder of your own, such as Documents. ({e})", home.display());
        fs::create_dir_all(home.join("undo")).map_err(cannot)?;
        let only = fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(home.join("lock"));
        let only = only.map_err(|e| match e.raw_os_error() {
            Some(32) => "Mangrove is already open. Use that window, or close it first.".to_string(),
            _ => cannot(e),
        })?;
        let file = home.join("state.json");
        let st = match file.exists() {
            true => read_json(&file).ok_or(format!("{} is damaged. Rename it to start fresh.", file.display()))?,
            false => State::default(),
        };
        let _ = fs::remove_dir_all(home.join("tmp"));
        let mut c = Core { home, st, tried: HashSet::new(), _only: only };
        c.recover().map_err(|e| format!("A change was interrupted, and its files are in use. Close the game, then open Mangrove again. {e}"))?;
        Ok(c)
    }

    /// Takes back what a crash or a locked file left half done.
    pub fn recover(&mut self) -> Res<()> {
        for e in fs::read_dir(self.home.join("undo")).into_iter().flatten().flatten() {
            let file = e.path().join("undo.json");
            match read_json::<Undo>(&file) {
                // The record is written before the first change, so without one nothing was changed.
                None if !file.exists() => drop(fs::remove_dir_all(e.path())),
                Some(u) if !u.done => {
                    let now = self.st.runner.clone();
                    if !u.place.exe.as_os_str().is_empty() {
                        self.st.choose(u.place);
                    }
                    let r = self.revert(&e.path());
                    self.st.choose(now);
                    r.and_then(|_| self.save())?
                }
                _ => {}
            }
        }
        // Restoring saves swaps two folders. In between there are none.
        let all: Vec<PathBuf> = self.st.runners().map(|r| r.0.data()).collect();
        for t in all.iter().filter_map(|d| fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path()) {
            let (live, old) = (t.join("saves"), t.join("saves.mangrove-old"));
            if old.is_dir() && !live.exists() {
                rename(&old, &live).why("Could not put your saves back")?;
            }
            for rest in [old, t.join("saves.mangrove-new")] {
                let _ = fs::remove_dir_all(rest);
            }
        }
        Ok(())
    }

    pub fn save(&self) -> Res<()> {
        write_json(&self.home.join("state.json"), &self.st)
    }

    /// The staging folder of one version of a mod: the files as they belong into the runner's folders.
    pub fn staged(&self, run: &Runner, id: &str, m: &Mod) -> PathBuf {
        let safe = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>();
        let named = |s: String, key: String| format!("{}-{}", safe(&s), &hex(&Sha256::digest(key.as_bytes()))[..8]);
        // By its program, because the registry can give it another name.
        let run = named(run.exe.file_stem().unwrap_or_default().to_string_lossy().into(), run.exe.to_string_lossy().to_lowercase());
        self.home.join("staging").join(run).join(named(format!("{id} {}", m.tag).trim().into(), format!("{id}|{}", m.tag)))
    }

    /// Where the files that a mod made or brought by hand are staged. Unlike the mod itself, they stay through updates.
    fn staged_extras(&self, run: &Runner, id: &str) -> PathBuf {
        self.staged(run, id, &Mod { tag: "own files".into(), ..Default::default() })
    }

    /// Files that no mod lists, with the mod they belong to: the one whose program they are named after. That finds its
    /// settings, its sounds and what VISE keeps for a script in `.data`. Logs are nobody's.
    pub fn extras(&self) -> Vec<(String, String)> {
        let run = &self.st.runner;
        let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        let (mut listed, mut names, mut out) = (HashSet::new(), vec![], vec![]);
        for (id, m) in &self.st.mods {
            for f in m.files.keys() {
                listed.insert(f.to_lowercase());
                if let Some((dir, file)) = f.split_once('/').filter(|_| loads(f)) {
                    names.push((dir.to_lowercase(), plain(file.rsplit_once('.').map_or(file, |x| x.0)), id));
                }
            }
        }
        for dir in LOADED.into_iter().filter(|d| run.takes(&format!("{d}/"))) {
            for sub in [dir.to_string(), format!("{dir}/.data")] {
                for e in fs::read_dir(run.at(&sub)).into_iter().flatten().flatten() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let bare = plain(&name);
                    // A short name would fit too much by chance, and of two that fit the longer one is meant.
                    let ours = |n: &&(String, String, &String)| n.0 == dir && n.1.len() > 3 && bare.starts_with(&n.1);
                    let Some((_, _, id)) = names.iter().filter(ours).max_by_key(|n| n.1.len()) else { continue };
                    let top = format!("{sub}/{name}");
                    let files = if e.path().is_dir() { walk(&e.path()).into_iter().map(|f| format!("{top}/{f}")).collect() } else { vec![top] };
                    let wanted = |f: &String| clean(f) && !loads(f) && !listed.contains(&f.to_lowercase()) && !base(f).to_lowercase().contains(".log") && !f.ends_with(".mangrove-new");
                    out.extend(files.into_iter().filter(wanted).map(|f| (id.to_string(), f)));
                }
            }
        }
        out
    }

    /// The staged ones among them that are gone. A mod can delete such a file itself, so only one that lost its own
    /// files gets them back.
    pub fn lost_extras(&self, id: &str) -> Vec<(PathBuf, String)> {
        if self.missing(id).is_empty() {
            return vec![];
        }
        let dir = self.staged_extras(&self.st.runner, id);
        let gone = |f: &String| !self.st.runner.at(f).exists() && allowed(&self.st.runner, f).is_ok() && self.owner(f, "").is_none();
        walk(&dir).into_iter().filter(gone).map(|f| (dir.join(&f), f)).collect()
    }

    /// Brings the staging folder up to date with every mod that is whole: ones from before there was one, files that
    /// VISE's installer placed, changed settings. A mod that lost files keeps what is staged.
    /// A copy that fails stops nothing. The next start tries again.
    pub fn stage(&mut self, say: &dyn Fn(String)) -> Res<()> {
        let run = self.st.runner.clone();
        // Size and time of a file. Each folder is read once, because asking for thousands of files one by one takes seconds.
        let mut seen: HashMap<PathBuf, HashMap<String, Stamp>> = HashMap::new();
        let mut stamp = |p: &Path| -> Option<Stamp> {
            let (dir, name) = (p.parent()?, p.file_name()?.to_string_lossy().to_lowercase());
            let read = || {
                let one = |e: fs::DirEntry| {
                    let m = e.metadata().ok().filter(|m| !m.is_symlink()).or_else(|| fs::metadata(e.path()).ok()).filter(|m| m.is_file())?;
                    Some((e.file_name().to_string_lossy().to_lowercase(), (m.len(), m.modified().ok()?)))
                };
                fs::read_dir(dir).into_iter().flatten().flatten().filter_map(one).collect()
            };
            if !seen.contains_key(dir) {
                seen.insert(dir.into(), read());
            }
            seen[dir].get(&name).copied()
        };
        let mut switched = false;
        for (id, m) in self.st.mods.clone() {
            // Gigabytes of generated patches stay with the installer that makes them.
            if m.own_installer {
                continue;
            }
            let mut find = |f: &String| [Some(f.clone()), twin(f)].into_iter().flatten().map(|r| run.at(&r)).find_map(|p| Some((stamp(&p)?, p)));
            let Some(all) = m.files.iter().map(|(f, sha)| Some((f, sha, find(f)?))).collect::<Option<Vec<_>>>() else { continue };
            let (dir, mut told) = (self.staged(&run, &id, &m), false);
            for (f, sha, (now, live)) in all {
                let kept = dir.join(f);
                // A copy has the time of its original.
                let done = stamp(&kept).is_some_and(|k| k == now || !follows(&m, f));
                // Once is enough: a virus scanner that refuses a file would complain each time.
                if done || !self.tried.insert((kept.clone(), now)) || !follows(&m, f) && hash(&live).ok().as_ref() != Some(sha) {
                    continue;
                }
                if !std::mem::replace(&mut told, true) {
                    say(format!("Staging {}", m.name));
                }
                let _ = place(&live, &kept, !follows(&m, f));
            }
            let off = self.is_on(&id) == Some(false);
            switched |= off != m.off;
            self.st.mods.get_mut(&id).unwrap().off = off;
        }
        for (id, f) in self.extras() {
            let (live, kept) = (run.at(&f), self.staged_extras(&run, &id).join(&f));
            if let Some(now) = stamp(&live)
                && stamp(&kept) != Some(now)
                && self.tried.insert((kept.clone(), now))
            {
                let _ = place(&live, &kept, false);
            }
        }
        let both = |r: &Runner, id: &String, m: &Mod| [self.staged(r, id, m), self.staged_extras(r, id)];
        let used: BTreeSet<PathBuf> = self.st.runners().flat_map(|(r, mods)| mods.iter().flat_map(|(id, m)| both(r, id, m)).collect::<Vec<_>>()).collect();
        let below = |d: &Path| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
        for run in below(&self.home.join("staging")) {
            for old in below(&run).iter().filter(|d| !used.contains(*d)) {
                let _ = fs::remove_dir_all(old);
            }
            // Fails on purpose while something is in it.
            let _ = fs::remove_dir(run);
        }
        if switched { self.save() } else { Ok(()) }
    }

    /// Puts a mod's missing files back from the staging folder. False when they are not all there, or not as shipped.
    pub fn restore(&mut self, id: &str) -> Res<bool> {
        self.ready()?;
        let (run, off, lost) = (self.st.runner.clone(), self.is_off(id), self.missing(id));
        let m = self.st.mods.get(id).ok_or("That mod is not installed.")?.clone();
        let dir = self.staged(&run, id, &m);
        let good = |f: &String| if follows(&m, f) { dir.join(f).is_file() } else { hash(&dir.join(f)).is_ok_and(|h| h == m.files[f]) };
        if !lost.iter().all(good) {
            return Ok(false);
        }
        let extras = self.lost_extras(id).into_iter().map(|(kept, f)| (kept, f, false));
        let puts: Vec<_> = lost.into_iter().map(|f| (dir.join(&f), if off && loads(&f) { off_path(&f) } else { f.clone() }, !follows(&m, &f))).chain(extras).collect();
        let undo = self.begin(id, format!("Restored {} {}", m.name, m.tag).trim().into(), puts.iter().map(|p| p.1.clone()).collect())?;
        let r = puts.iter().try_for_each(|(kept, rel, link)| place(kept, &run.at(rel), *link));
        self.finish(&undo, r).map(|_| true)
    }

    pub fn running(&self) -> bool {
        self.st.runner.running()
    }

    pub fn ready(&self) -> Res<()> {
        if !self.st.runner.found() {
            return Err("Choose your runner in Settings first. It is the program that runs the game.".into());
        }
        if self.running() { Err("Close the game first. Its files are in use.".into()) } else { Ok(()) }
    }

    fn place(&self, rel: &str) -> Option<String> {
        placed(&self.st.runner, rel)
    }

    pub fn is_on(&self, id: &str) -> Option<bool> {
        on(&self.st.runner, self.st.mods.get(id)?)
    }

    /// Switched off by somebody. A mod whose files are gone is not off, it is broken, unless it was off before.
    fn is_off(&self, id: &str) -> bool {
        self.is_on(id) == Some(false) && (self.st.mods[id].off || self.st.mods[id].files.keys().any(|f| loads(f) && self.place(f).is_some()))
    }

    pub fn missing(&self, id: &str) -> Vec<String> {
        self.st.mods.get(id).map_or(vec![], |m| m.files.keys().filter(|f| self.place(f).is_none()).cloned().collect())
    }

    /// Files that differ from what the author shipped.
    pub fn changed(&self, id: &str) -> Vec<String> {
        let differs = |f: &str, sha: &str| !sha.is_empty() && self.place(f).is_some_and(|p| hash(&self.st.runner.at(&p)).is_ok_and(|h| h != sha));
        self.st.mods.get(id).map_or(vec![], |m| m.files.iter().filter(|(f, s)| differs(f, s)).map(|x| x.0.clone()).collect())
    }

    pub fn owner(&self, rel: &str, but: &str) -> Option<&Mod> {
        self.st.owner(rel, but).map(|x| x.1)
    }

    pub fn vise_on(&self) -> bool {
        ["xinput1_4.dll", "vise_core.dll"].iter().all(|f| self.st.runner.at(f).is_file())
    }
    pub fn needs_vise(&self, id: &str) -> bool {
        id != VISE && self.st.mods.get(id).is_some_and(|m| m.files.keys().any(|f| f.starts_with("plugins/") || f.starts_with("scripts/")))
    }

    /// Mod files that nobody told us about.
    pub fn strays(&self) -> Vec<String> {
        let mut out = vec![];
        for d in LOADED.into_iter().filter(|d| self.st.runner.takes(&format!("{d}/"))) {
            for sub in [d.to_string(), off_dir(d)] {
                for e in fs::read_dir(self.st.runner.at(&sub)).into_iter().flatten().flatten() {
                    let rel = format!("{d}/{}", e.file_name().to_string_lossy());
                    // VISE ships some of its own plugins switched off.
                    let here = format!("{sub}/{}", e.file_name().to_string_lossy());
                    let known = [&rel, &here].iter().any(|r| self.owner(r, "").is_some());
                    if e.path().is_file() && loads(&rel) && !known && !out.contains(&rel) {
                        out.push(rel);
                    }
                }
            }
        }
        out
    }

    /// Takes files that are already there under management.
    pub fn adopt(&mut self, id: &str, mut m: Mod, files: &[String]) -> Res<()> {
        for f in files {
            allowed(&self.st.runner, f)?;
            let at = self.place(f).ok_or(format!("{f} is not in the folder of {}.", self.st.runner.kind.name))?;
            if let Some(o) = self.owner(f, id) {
                return Err(format!("{f} already belongs to {}.", o.name));
            }
            // Gigabytes of generated patches are not worth reading: that mod checks its own.
            let sha = if m.own_installer { String::new() } else { hash(&self.st.runner.at(&at))? };
            m.files.insert(f.clone(), sha);
        }
        // Two files of one name are one mod.
        for (f, sha) in self.st.mods.get(id).into_iter().flat_map(|o| &o.files) {
            m.files.entry(f.clone()).or_insert(sha.clone());
        }
        m.at = now();
        self.st.mods.insert(id.into(), m);
        self.save()
    }

    pub fn set_on(&mut self, id: &str, on: bool) -> Res<()> {
        self.ready()?;
        let root = &self.st.runner;
        let m = self.st.mods.get(id).ok_or("That mod is not installed.")?;
        let mut moves = vec![];
        for f in m.files.keys().filter(|f| loads(f)) {
            let (live, off) = (root.at(f), root.at(&off_path(f)));
            let (from, to) = if on { (off, live) } else { (live, off) };
            if from.is_file() {
                if to.exists() {
                    return Err(format!("There are two copies of {}. Delete the one you do not want in {}.", base(f), to.parent().unwrap().display()));
                }
                moves.push((from, to));
            }
        }
        for (i, (from, to)) in moves.iter().enumerate() {
            let r = fs::create_dir_all(to.parent().unwrap()).and_then(|_| rename(from, to));
            if let Err(e) = r {
                for (from, to) in &moves[..i] {
                    let _ = rename(to, from);
                }
                return Err(format!("Could not move {}: {e}", from.display()));
            }
        }
        self.mind_menu(false).map(drop)
    }

    /// Flamingo takes the place of VISE's own menu, so that one stays off while Flamingo is installed.
    /// `back` brings it back, for when Flamingo was just removed. VISE's installer updates it where it lies.
    /// Returns whether it moved the file.
    pub fn mind_menu(&self, back: bool) -> Res<bool> {
        let ours = self.st.mods.get(VISE).is_some_and(|m| m.files.contains_key(VISE_MENU));
        let hide = self.st.mods.contains_key(FLAMINGO);
        if !ours || !hide && (!back || self.is_off(VISE)) {
            return Ok(false);
        }
        let (live, off) = (self.st.runner.at(VISE_MENU), self.st.runner.at(&off_path(VISE_MENU)));
        let (from, to) = if hide { (live, off) } else { (off, live) };
        if !from.is_file() || to.exists() {
            return Ok(false);
        }
        fs::create_dir_all(to.parent().unwrap()).and_then(|_| rename(&from, &to)).why("Could not switch VISE's own menu").map(|_| true)
    }

    /// Every mod on, or every mod off. One that cannot be switched does not stop the others.
    pub fn set_all(&mut self, on: bool) -> Res<()> {
        self.ready()?;
        if on {
            self.resume()?;
        }
        let ids: Vec<String> = self.st.mods.keys().filter(|id| self.is_on(id) == Some(!on)).cloned().collect();
        let bad: Vec<String> = ids.iter().filter_map(|id| self.set_on(id, on).err().map(|e| format!("{} was not switched. {e}", self.st.mods[id].name))).collect();
        if bad.is_empty() { Ok(()) } else { Err(bad.join(" ")) }
    }

    /// The runner's own switch for all mods is off, whatever ours say.
    pub fn halted(&self) -> bool {
        self.st.runner.at(ALL_OFF).is_file()
    }
    pub fn resume(&self) -> Res<()> {
        self.ready()?;
        remove(&self.st.runner.at(ALL_OFF))
    }

    fn begin(&mut self, id: &str, what: String, touch: BTreeSet<String>) -> Res<PathBuf> {
        // An earlier change that could not be taken back would otherwise undo this one later.
        self.recover()?;
        // A second copy in the other place would be lost when this is undone.
        let twins: Vec<String> = touch.iter().filter_map(|r| twin(r)).filter(|t| self.st.runner.at(t).is_file()).collect();
        let touch: BTreeSet<String> = touch.into_iter().chain(twins).collect();
        let safe: String = id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        // The names sort by time. Within one second, or after the clock was set back, a number does it.
        let last = self.records().first().and_then(|u| {
            let name = u.dir.file_name()?.to_str()?.to_string();
            let mut parts = name.split('-');
            Some((parts.next()?.parse::<u64>().ok()?, parts.next()?.parse::<u64>().ok()?))
        });
        let (at, n) = last.filter(|l| l.0 >= now()).map_or((now(), 0), |l| (l.0, l.1 + 1));
        let dir = self.home.join(format!("undo/{at}-{n:03}-{safe}"));
        fs::create_dir_all(&dir).why("Could not create the undo copy")?;
        let mut u = Undo { id: id.into(), what, at: now(), place: self.st.runner.clone(), before: self.st.mods.get(id).cloned(), ..Default::default() };
        for rel in touch {
            let at = self.st.runner.at(&rel);
            if at.is_file() {
                put(&at, &dir.join("files").join(&rel))?;
                u.saved.push(rel);
            } else {
                u.created.push(rel);
            }
        }
        write_json(&dir.join("undo.json"), &u)?;
        Ok(dir)
    }

    fn finish(&mut self, dir: &Path, r: Res<()>) -> Res<()> {
        let gone = !self.st.mods.contains_key(FLAMINGO) && read_json::<Undo>(&dir.join("undo.json")).is_some_and(|u| u.id == FLAMINGO);
        if let Err(e) = r.and_then(|_| self.save()).and_then(|_| if gone { self.mind_menu(true).map(drop) } else { Ok(()) }) {
            return Err(match self.revert(dir) {
                Ok(()) => format!("{e}. Nothing was changed."),
                Err(b) => format!("{e}. Putting the old files back failed too ({b}). It is tried again before the next change."),
            });
        }
        let mut u: Undo = read_json(&dir.join("undo.json")).ok_or("The undo record is gone.")?;
        u.done = true;
        write_json(&dir.join("undo.json"), &u)?;
        for old in self.history().iter().filter(|x| x.id == u.id).skip(KEEP_UNDO) {
            let _ = fs::remove_dir_all(&old.dir);
        }
        Ok(())
    }

    /// What can be undone for the chosen runner, newest first.
    pub fn history(&self) -> Vec<Undo> {
        let mut all = self.records();
        all.retain(|u| u.place.exe.as_os_str().is_empty() || u.place.same(&self.st.runner));
        all
    }

    fn records(&self) -> Vec<Undo> {
        let dirs = fs::read_dir(self.home.join("undo")).into_iter().flatten().flatten().map(|e| e.path());
        let mut all: Vec<Undo> = dirs.filter_map(|d| Some(Undo { dir: d.clone(), ..read_json(&d.join("undo.json"))? })).collect();
        all.sort_by(|a, b| b.dir.cmp(&a.dir));
        all
    }

    /// Only a mod's newest change can be undone: older records do not know about newer files.
    /// Returns what else there is to tell.
    pub fn undo(&mut self, dir: &Path) -> Res<String> {
        self.ready()?;
        let all = self.history();
        let u = all.iter().find(|u| u.dir == dir).ok_or("That change is no longer stored.")?;
        if all.iter().find(|x| x.id == u.id).unwrap().dir != dir {
            return Err("Undo the newer change of this mod first.".into());
        }
        if let Some((f, o)) = u.saved.iter().chain(&u.created).find_map(|f| Some((f, self.owner(f, &u.id)?))) {
            return Err(format!("{} uses {f} now. Remove it first, then undo this.", o.name));
        }
        let left = self.st.mods.get(&u.id).map(|m| m.tag.clone());
        // From here on it is finished later if something stops it now.
        write_json(&dir.join("undo.json"), &Undo { done: false, ..u.clone() })?;
        self.revert(dir).map_err(|e| format!("{e}. The rest is put back before the next change."))?;
        let menu = self.mind_menu(u.id == FLAMINGO);
        match self.st.mods.get_mut(&u.id) {
            // Otherwise the next start would install the same update again.
            Some(m) if left.is_some_and(|t| t != m.tag) => {
                m.hold = true;
                self.save().map(|_| " It does not update again until you switch off \"Keep this version\" on its panel.".into())
            }
            _ => menu.map(|_| String::new()),
        }
    }

    /// Safe to repeat: the record goes last.
    fn revert(&mut self, dir: &Path) -> Res<()> {
        let u: Undo = read_json(&dir.join("undo.json")).ok_or("The undo record is damaged.")?;
        let root = self.st.runner.clone();
        match u.before {
            Some(m) => self.st.mods.insert(u.id, m),
            None => self.st.mods.remove(&u.id),
        };
        for rel in u.created.iter().chain(&u.saved) {
            remove(&half(&root.at(rel)))?;
        }
        for rel in &u.created {
            remove(&root.at(rel))?;
            twin(rel).map_or(Ok(()), |t| if u.saved.contains(&t) { Ok(()) } else { remove(&root.at(&t)) })?;
        }
        for rel in &u.saved {
            twin(rel).map_or(Ok(()), |t| if u.saved.contains(&t) { Ok(()) } else { remove(&root.at(&t)) })?;
            let (kept, live) = (dir.join("files").join(rel), root.at(rel));
            // A file that never changed may be the very one that is locked.
            if hash(&live).ok() != Some(hash(&kept)?) {
                put(&kept, &live)?;
            }
        }
        self.save()?;
        // First the record: without it the rest is only litter, which the next start clears.
        remove(&dir.join("undo.json"))?;
        let _ = fs::remove_dir_all(dir);
        Ok(())
    }

    /// Installs or updates. `puts` are unpacked files and where they go. They are staged first, and the runner's
    /// folders get them from there. Returns things worth telling.
    pub fn install(&mut self, id: &str, mut new: Mod, puts: &[(PathBuf, String)]) -> Res<Vec<String>> {
        self.ready()?;
        if puts.is_empty() {
            return Err("There is nothing in this download that the runner or VISE can load.".into());
        }
        let root = self.st.runner.clone();
        let old = self.st.mods.get(id).cloned().unwrap_or_default();
        let off = self.is_off(id);
        let shipped = |rel: &str| old.files.iter().find(|(f, _)| same(f, rel)).map(|x| x.1);
        let (mut notes, mut writes, mut seen, mut stale, mut back) = (vec![], vec![], BTreeSet::new(), vec![], vec![]);
        // Whoever deletes only the settings wants new ones. A mod that lost its program lost them with it.
        let wiped = self.missing(id).iter().any(|f| loads(f));
        for (src, rel) in puts {
            allowed(&self.st.runner, rel)?;
            if !seen.insert(rel.to_lowercase()) {
                return Err(format!("This download has two files for {rel}."));
            }
            if let Some(o) = self.owner(rel, id) {
                return Err(format!("{} already uses {rel}. Remove it first, the two cannot share that file.", o.name));
            }
            let sha = hash(src)?;
            // Only our own file is looked for in the other place. A stranger's switched-off copy gives way.
            let there = if shipped(rel).is_some() { self.place(rel) } else { Some(rel.clone()).filter(|r| root.at(r).is_file()) };
            if shipped(rel).is_none()
                && loads(rel)
                && let Some(t) = twin(rel).filter(|t| root.at(t).is_file())
            {
                notes.push(format!("Took the place of a switched-off {}. Undo brings it back", base(rel)));
                stale.push(t);
            }
            if let Some(at) = &there {
                let disk = hash(&root.at(at))?;
                let edited = disk != sha && shipped(rel).is_none_or(|s| *s != disk);
                if edited && settings(&new, rel) {
                    notes.push(format!("Kept your settings in {}", base(rel)));
                    new.files.insert(rel.clone(), sha);
                    continue;
                }
                if !rel.contains('/') && shipped(rel).is_none() {
                    return Err(format!("{rel} is already in the runner's folder and no mod here owns it, so it is not replaced."));
                }
                if edited {
                    notes.push(format!("Replaced {}, which had been changed. Undo brings it back", base(rel)));
                }
            }
            let kept = self.staged(&root, id, &old).join(rel);
            if wiped && there.is_none() && settings(&new, rel) && shipped(rel).is_some_and(|s| hash(&kept).is_ok_and(|k| k != *s && k != sha)) {
                notes.push(format!("Kept your settings in {}", base(rel)));
                new.files.insert(rel.clone(), sha);
                back.push((kept, rel.clone()));
                continue;
            }
            new.files.insert(rel.clone(), sha);
            writes.push((src, rel, there.unwrap_or_else(|| if off && loads(rel) { off_path(rel) } else { rel.clone() })));
        }
        let gone: Vec<String> = old.files.keys().filter(|f| !seen.contains(&f.to_lowercase()) && !settings(&old, f)).filter_map(|f| self.place(f)).chain(stale).collect();
        let mut extras = self.lost_extras(id);
        extras.retain(|(_, f)| !seen.contains(&f.to_lowercase()));
        extras.extend(back);
        let touch = writes.iter().map(|w| w.2.clone()).chain(gone.iter().cloned()).chain(extras.iter().map(|x| x.1.clone())).collect();
        let what = label(&old, &new);
        new.at = now();
        new.hold = old.hold;
        if new.keys.is_empty() {
            new.keys = old.keys;
        }
        let dir = self.begin(id, what, touch)?;
        let staged = self.staged(&root, id, &new);
        let deploy = |(src, rel, at): &(&PathBuf, &String, String)| {
            let kept = staged.join(rel);
            put(src, &kept).and_then(|_| place(&kept, &root.at(at), !follows(&new, rel)))
        };
        let r = writes.iter().try_for_each(deploy).and_then(|_| extras.iter().try_for_each(|(kept, f)| put(kept, &root.at(f)))).and_then(|_| gone.iter().try_for_each(|f| remove(&root.at(f))));
        self.st.mods.insert(id.into(), new);
        self.finish(&dir, r)?;
        Ok(notes)
    }

    /// Installs a mod with the files it has in another runner's folders, edited settings included.
    pub fn carry(&mut self, id: &str, m: &Mod, from: &Runner) -> Res<()> {
        let mut puts = vec![];
        for f in m.files.keys() {
            let at = placed(from, f).ok_or(format!("{f} is missing in {}. Reinstall it there first", from.kind.name))?;
            puts.push((from.at(&at), f.clone()));
        }
        self.install(id, Mod { files: BTreeMap::new(), ..m.clone() }, &puts)?;
        self.like(id, m, on(from, m) != Some(false))?;
        // What the author shipped stays the measure, so that a changed file still counts as changed.
        self.st.mods.get_mut(id).unwrap().files = m.files.clone();
        self.save()
    }

    /// Off here if it was off there, and kept at its version if it was.
    pub fn like(&mut self, id: &str, m: &Mod, on: bool) -> Res<()> {
        self.st.mods.get_mut(id).ok_or("That mod is not installed.")?.hold = m.hold;
        self.save()?;
        if on || self.is_on(id) != Some(true) { Ok(()) } else { self.set_on(id, false) }
    }

    /// Writes another key into a mod's settings. False when that is not possible: exactly one line has to name the key.
    pub fn rekey(&mut self, id: &str, from: &str, to: &str) -> Res<bool> {
        self.ready()?;
        let root = self.st.runner.clone();
        let m = self.st.mods.get(id).ok_or("That mod is not installed.")?;
        // Many mods write their settings beside themselves on the first start, so no download lists that file.
        let beside = m.files.keys().filter(|f| loads(f)).filter_map(|f| f.rsplit_once('.')).flat_map(|(f, _)| ["ini", "cfg", "toml"].map(|e| format!("{f}.{e}")));
        let files: BTreeMap<String, String> = m.files.keys().cloned().chain(beside).filter(|f| ["ini", "cfg", "toml"].contains(&&*ext(f))).map(|f| (f.to_lowercase(), f)).collect();
        let mut hits = vec![];
        for f in files.into_values() {
            let Ok(text) = fs::read_to_string(root.at(&f)) else { continue };
            let lines: Vec<&str> = text.split_inclusive('\n').collect();
            for (n, l) in lines.iter().enumerate() {
                if let Some(new) = with_key(l, from, to) {
                    hits.push((f.clone(), [&lines[..n].concat(), &new, &lines[n + 1..].concat()].map(|s| s.as_str()).concat()));
                }
            }
        }
        let [(file, text)] = &hits[..] else { return Ok(false) };
        let dir = self.begin(id, format!("Changed a key of {} from {from} to {to}", m.name), [file.clone()].into())?;
        let half = self.home.join("key.tmp");
        let r = fs::write(&half, text).why("Could not write the new key").and_then(|_| put(&half, &root.at(file)));
        let _ = fs::remove_file(&half);
        let keys = &mut self.st.mods.get_mut(id).unwrap().keys;
        let first = keys.iter().find(|k| k.1 == from).map_or(from.to_string(), |k| k.0.clone());
        keys.insert(first, to.into());
        self.finish(&dir, r).map(|_| true)
    }

    pub fn uninstall(&mut self, id: &str) -> Res<()> {
        self.ready()?;
        let m = self.st.mods.get(id).ok_or("That mod is not installed.")?.clone();
        // VISE is the exception: its installer leaves a full list, so every file is known.
        if m.own_installer && id != VISE {
            return Err(format!("{} was placed by its own installer, which also has to remove it. You can switch it off here.", m.name));
        }
        let mut files: BTreeSet<String> = m.files.keys().filter_map(|f| self.place(f)).collect();
        if id == VISE {
            files.insert(VISE_LIST.into());
        }
        let dir = self.begin(id, format!("Removed {} {}", m.name, m.tag).trim().into(), files.clone())?;
        let root = self.st.runner.clone();
        let r = files.iter().try_for_each(|f| remove(&root.at(f)));
        for f in &files {
            // Fails on purpose for folders that still hold something.
            let mut d = Path::new(f).parent();
            while let Some(p) = d.filter(|p| p.components().count() > 1) {
                let _ = fs::remove_dir(root.at(&p.to_string_lossy()));
                d = p.parent();
            }
        }
        self.st.mods.remove(id);
        self.finish(&dir, r)
    }

    /// VISE's own installer does the work. `run` starts it; it leaves a manifest of its files.
    /// `ships` are the files in its bundle, which lie there as they will in the runner's folder.
    pub fn install_vise(&mut self, new: Mod, ships: Vec<String>, run: impl FnOnce(&Path) -> Res<()>) -> Res<()> {
        self.ready()?;
        if !self.st.runner.takes_vise() {
            return Err(format!("VISE cannot be installed into {}.", self.st.runner.kind.name));
        }
        if !self.is_off(VISE) {
            return self.place_vise(new, ships, run);
        }
        self.set_on(VISE, true)?;
        let r = self.place_vise(new, ships, run);
        r.and(self.set_on(VISE, false))
    }

    fn place_vise(&mut self, mut new: Mod, ships: Vec<String>, run: impl FnOnce(&Path) -> Res<()>) -> Res<()> {
        let own = self.st.runner.clone();
        let root = own.dir();
        let old = self.st.mods.get(VISE).cloned().unwrap_or_default();
        let mut touch: BTreeSet<String> = old.files.keys().filter_map(|f| self.place(f)).collect();
        // Copies of what somebody else put there, and the names of what appears, even if the installer fails.
        touch.extend(ships.into_iter().filter(|f| clean(f)));
        touch.extend([VISE_LIST.into(), "ViceHook.ini".into()]);
        let dir = self.begin(VISE, label(&old, &new), touch)?;
        let there: BTreeSet<String> = walk(&root).into_iter().collect();
        let ran = run(&root);
        // Its list leaves out some files, and there is none when it failed. So see for ourselves what is new.
        let r = read_json(&dir.join("undo.json")).ok_or("The undo record is gone.".to_string()).and_then(|mut u: Undo| {
            u.created.extend(walk(&root).into_iter().filter(|f| !there.contains(f) && allowed(&own, f).is_ok()));
            write_json(&dir.join("undo.json"), &u)
        });
        let r = ran.and(r).and_then(|_| {
            new.files = vise_files(&root)?;
            new.hold = old.hold;
            new.at = now();
            Ok(())
        });
        self.st.mods.insert(VISE.into(), new);
        self.finish(&dir, r)
    }

    /// Copies the saves unless the newest copy already matches. Returns whether it made one.
    pub fn copy_saves(&self) -> Res<bool> {
        self.copy_saves_of(&self.st.runner)
    }

    fn copy_saves_of(&self, r: &Runner) -> Res<bool> {
        let (data, files) = (r.data(), save_files(r));
        if files.is_empty() {
            return Ok(false);
        }
        let mut print = BTreeMap::new();
        for f in &files {
            print.insert(f.clone(), hash(&data.join(f))?);
        }
        let all = self.save_copies_of(r);
        if all.first().is_some_and(|c| read_json::<BTreeMap<String, String>>(&c.dir.join("files.json")) == Some(print.clone())) {
            return Ok(false);
        }
        let dir = (0..).map(|n| self.home.join(format!("saves/{}-{n}", now()))).find(|d| !d.exists()).unwrap();
        for f in &files {
            put(&data.join(f), &dir.join(f))?;
            if hash(&dir.join(f))? != print[f] {
                let _ = fs::remove_dir_all(&dir);
                return Err("The game was saving at that moment. Try again.".into());
            }
        }
        write_json(&dir.join("runner.json"), r)?;
        // Written last: a copy without it is incomplete and is not offered.
        write_json(&dir.join("files.json"), &print)?;
        for old in self.save_copies_of(r).iter().skip(KEEP_SAVES) {
            let _ = fs::remove_dir_all(&old.dir);
        }
        Ok(true)
    }

    pub fn save_copies(&self) -> Vec<SaveCopy> {
        self.save_copies_of(&self.st.runner)
    }

    fn save_copies_of(&self, of: &Runner) -> Vec<SaveCopy> {
        let dirs = fs::read_dir(self.home.join("saves")).into_iter().flatten().flatten().map(|e| e.path());
        let mut out: Vec<_> = dirs
            .filter(|d| d.join("files.json").is_file())
            // Those of another runner stay with it.
            .filter(|d| read_json::<Runner>(&d.join("runner.json")).is_none_or(|r| r.same(of)))
            .filter_map(|dir| {
                let at = dir.file_name()?.to_str()?.split('-').next()?.parse().ok()?;
                let size = walk(&dir).iter().filter_map(|f| dir.join(f).metadata().ok()).map(|m| m.len()).sum();
                Some(SaveCopy { at, size, dir })
            })
            .collect();
        out.sort_by(|a, b| b.dir.cmp(&a.dir));
        out
    }

    /// Copies today's saves first, so this can be taken back.
    pub fn restore_saves(&self, dir: &Path) -> Res<()> {
        self.ready()?;
        self.put_saves(dir, &self.st.runner)
    }

    /// The saves of one runner take the place of those of another, which are copied first. The first runner keeps its own.
    pub fn take_saves(&self, from: &Runner, to: &Runner) -> Res<()> {
        saves_fit(from, to)?;
        if from.running() || to.running() {
            return Err("Close the game first. Its files are in use.".into());
        }
        self.copy_saves_of(from)?;
        let newest = self.save_copies_of(from).into_iter().next().ok_or("The saves could not be copied.")?;
        self.put_saves(&newest.dir, to)
    }

    fn put_saves(&self, dir: &Path, r: &Runner) -> Res<()> {
        let print: BTreeMap<String, String> = read_json(&dir.join("files.json")).ok_or("That copy is incomplete.")?;
        for (f, sha) in &print {
            if !clean(f) || hash(&dir.join(f))? != *sha {
                return Err(format!("{f} in that copy is damaged, so nothing was restored."));
            }
        }
        let data = r.data();
        let titles: BTreeSet<&str> = print.keys().filter_map(|f| f.split('/').next()).collect();
        // Everything is written beside the live folder first; only then are the folders swapped.
        for t in &titles {
            let _ = fs::remove_dir_all(data.join(t).join("saves.mangrove-new"));
        }
        for f in print.keys() {
            put(&dir.join(f), &data.join(f.replacen("/saves/", "/saves.mangrove-new/", 1)))?;
        }
        self.copy_saves_of(r)?;
        for t in titles {
            let at = |n: &str| data.join(t).join(n);
            let _ = fs::remove_dir_all(at("saves.mangrove-old"));
            if at("saves").exists() {
                rename(&at("saves"), &at("saves.mangrove-old")).why("Could not move your current saves aside")?;
            }
            if let Err(e) = rename(&at("saves.mangrove-new"), &at("saves")) {
                let _ = rename(&at("saves.mangrove-old"), &at("saves"));
                return Err(format!("Could not put the saves in place: {e}. Your current saves are unchanged."));
            }
            let _ = fs::remove_dir_all(at("saves.mangrove-old"));
        }
        Ok(())
    }
}

fn save_dirs(r: &Runner) -> Vec<String> {
    let data = r.data();
    let titles = fs::read_dir(&data).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    titles.filter(|t| data.join(t).join("saves").is_dir()).collect()
}

fn save_files(r: &Runner) -> Vec<String> {
    let data = r.data();
    save_dirs(r).iter().flat_map(|t| walk(&data.join(t).join("saves")).into_iter().map(move |f| format!("{t}/saves/{f}"))).collect()
}

/// When the game last saved on this runner. None without a save.
pub fn last_saved(r: &Runner) -> Option<u64> {
    let data = r.data();
    let when = |f: &String| Some(data.join(f).metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs());
    save_files(r).iter().filter_map(when).max()
}

/// Whether the other runner would find these saves. Its first start makes the folders, so they show where it looks.
/// Answers true when both keep them in the same way for the same player, and false when the other one has nothing yet.
pub fn saves_fit(from: &Runner, to: &Runner) -> Res<bool> {
    let name = &to.kind.name;
    if last_saved(from).is_none() {
        return Err(format!("{} has no saves yet.", from.kind.name));
    }
    let there = save_dirs(to);
    if there.is_empty() {
        return Err(format!("Start the game once with {name} first. That makes its folder for saves."));
    }
    // saves/PLAYER/GAME/...
    let players = |r: &Runner, t: &str| -> BTreeSet<String> {
        let at = r.data().join(t).join("saves");
        let subs = |d: PathBuf| fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned());
        subs(at.clone()).flat_map(|a| subs(at.join(&a)).map(move |b| format!("{a}/{b}").to_lowercase())).collect()
    };
    let alike = |t: String| {
        let (a, b) = (players(from, &t), players(to, &t));
        if b.is_empty() { Some(false) } else { (!a.is_disjoint(&b)).then_some(true) }
    };
    let fits = save_dirs(from).into_iter().filter(|t| there.contains(t)).filter_map(alike).max();
    fits.ok_or(format!("{name} keeps its saves under another name, so it would not find these."))
}

pub fn vise_files(root: &Path) -> Res<BTreeMap<String, String>> {
    #[derive(Deserialize)]
    struct Manifest {
        installed_files: Vec<String>,
    }
    let m: Manifest = read_json(&root.join(VISE_LIST)).ok_or("VISE left no list of its files.")?;
    let files = m.installed_files.into_iter().map(|f| f.replace('\\', "/")).filter(|f| clean(f));
    // It names a file that is switched off by the place it has when on.
    let at = |f: &String| Some(f.clone()).into_iter().chain(twin(f)).map(|r| root.join(r)).find(|p| p.is_file());
    files.filter_map(|f| at(&f).map(|p| Ok((f, hash(&p)?)))).collect()
}
