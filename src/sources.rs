//! The mod list: seven public sources read into one, each mod shown once.

use crate::{
    core::{Res, VISE, Why, now, read_json, write_json},
    net::{Asset, FORGES, FRESH, Net, host, repo_ok, unescape},
    plan::Rule,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_compact::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
        mpsc::channel,
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
pub enum Src {
    Aviary,
    PortWatch,
    GitHub,
    Io,
    Fr,
    Vice,
    Liberty,
}

impl Src {
    /// In the order their words are trusted when sites disagree.
    pub const ALL: [Src; 7] = [Src::Aviary, Src::PortWatch, Src::GitHub, Src::Io, Src::Fr, Src::Vice, Src::Liberty];
    pub fn name(self) -> &'static str {
        match self {
            Src::Aviary => "aVIary",
            Src::PortWatch => "PortWatch",
            Src::GitHub => "GitHub",
            Src::Io => "GTA6-Mods.io",
            Src::Fr => "GTA6-Mods.fr",
            Src::Vice => "ViceMods",
            Src::Liberty => "LibertyCity",
        }
    }
    /// Whether it is read. aVIary always is, because it brings the reviews.
    pub fn on(self, off: &[String]) -> bool {
        self == Src::Aviary || !off.iter().any(|o| o == self.name())
    }
    /// These three list repositories. On the others anybody can link one.
    fn lists_homes(self) -> bool {
        matches!(self, Src::Aviary | Src::PortWatch | Src::GitHub)
    }
    /// The site that a mod's page is on.
    pub fn of(page: &str) -> Option<Src> {
        let at = [("https://gta6-mods.io/", Src::Io), ("https://gta6-mods.fr/", Src::Fr), ("https://vicemods.net/", Src::Vice), ("https://libertycity.net/", Src::Liberty)];
        at.iter().find(|s| page.starts_with(s.0)).map(|s| s.1)
    }
}

pub const KINDS: [&str; 10] = ["Gameplay", "Vehicles", "Characters", "Menus", "Camera", "Graphics", "Audio", "Fixes", "Loaders", "Tools"];

/// What aVIary's reviewers wrote down about a mod.
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    pub version: String,
    pub url: String,
    pub sha: String,
    /// In bytes.
    #[serde(default)]
    pub size: u64,
    pub rules: Vec<Rule>,
    pub keep: Vec<String>,
    pub needs: Vec<String>,
    pub conflicts: Vec<String>,
    pub keys: Vec<String>,
    pub how: String,
    /// What this version changed.
    #[serde(default)]
    pub news: String,
}

/// A file that a site hands out itself, with the version and the virus result that the site shows for it.
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    pub page: String,
    pub version: String,
    /// Without an address when only a browser can fetch it.
    pub file: Asset,
    /// How many scanners found something, and how many looked. (0, 0) when the site only says that it is clean.
    pub scan: Option<(u32, u32)>,
    pub news: String,
}

impl Held {
    /// Whether Mangrove may fetch it. What nobody scanned stays on its page.
    pub fn usable(&self) -> bool {
        self.file.url.starts_with("https://") && self.scan.is_some()
    }
    /// The site's virus result in words, and whether that is a problem.
    pub fn scanned(&self) -> (String, bool) {
        match self.scan {
            None => ("not scanned for viruses".into(), true),
            // This site only says that much.
            Some((0, 0)) if Src::of(&self.page) == Some(Src::Io) => ("the file was scanned for viruses and verified".into(), false),
            Some((0, 0)) => ("a virus scan found nothing".into(), false),
            Some((0, all)) => (format!("{all} virus scanners found nothing"), false),
            Some((_, 0)) => ("a virus scan found something".into(), true),
            Some((bad, all)) => (format!("{bad} of {all} virus scanners found something"), true),
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    /// Every id it goes by, because an installed mod keeps the one it was installed under.
    pub also: Vec<String>,
    pub name: String,
    pub summary: String,
    pub author: String,
    pub kind: String,
    pub forge: String,
    pub repo: String,
    pub tag: String,
    pub page: String,
    pub image: String,
    pub stars: u32,
    pub likes: u32,
    pub downloads: u32,
    /// ISO time, so text order is time order.
    pub updated: String,
    /// When it was first listed.
    pub added: String,
    /// Every site that lists it, with its page there and the version that the page names.
    pub from: Vec<(Src, String, String)>,
    /// The files that sites hand out themselves.
    pub held: Vec<Held>,
    /// What its pages say it needs: the id, if they link it, and the name.
    pub needs: Vec<(String, String)>,
    /// By runner: whether reviewers or players say that it works there.
    pub works: BTreeMap<String, bool>,
    pub card: Option<Card>,
    /// What our own mods say about themselves. For reviewed ones the card has it.
    pub how: String,
    pub keys: Vec<String>,
}

impl Item {
    /// Mods for adults, going by their own words.
    pub fn adult(&self) -> bool {
        let t = format!("{} {}", self.name, self.summary).to_lowercase();
        t.contains("18+") || t.split(|c: char| !c.is_alphanumeric()).any(|w| ["nsfw", "nude", "nudity", "naked", "sex", "sexual", "topless", "porn", "stripper", "ostimgta", "undress"].contains(&w))
    }
    pub fn how(&self) -> &str {
        self.card.as_ref().map_or(&self.how, |c| &c.how)
    }
    pub fn keys(&self) -> &[String] {
        self.card.as_ref().map_or(&self.keys, |c| &c.keys)
    }
    pub fn is(&self, id: &str) -> bool {
        self.id == id || self.also.iter().any(|a| a == id)
    }
    /// Whether one of the two lists has it that somebody looks through before a mod gets there.
    pub fn reviewed(&self) -> bool {
        self.from.iter().any(|f| matches!(f.0, Src::Aviary | Src::PortWatch))
    }
    /// Whether it has a repository whose releases Mangrove can read.
    pub fn home(&self) -> bool {
        repo_ok(&self.repo) && host(&self.forge).is_ok()
    }
    /// Whether the files can be fetched from here. The rest open in the browser.
    pub fn direct(&self) -> bool {
        self.card.is_some() || self.home() || self.held.iter().any(Held::usable)
    }
    /// When it was first listed, or what comes closest to that.
    pub fn listed(&self) -> &str {
        if self.added.is_empty() { &self.updated } else { &self.added }
    }
    /// First listed today or yesterday.
    pub fn new(&self, today: u64) -> bool {
        self.added >= day(today.saturating_sub(DAY))
    }
    fn home_id(&self) -> String {
        format!("{}:{}", self.forge, self.repo.to_lowercase())
    }
    /// Whether the repository fits the mod: its owner is the author, or it is named like the mod.
    fn own(&self) -> bool {
        self.repo.split_once('/').is_some_and(|(owner, name)| person(owner, &self.author) || like(name, &self.name))
    }
    /// The line of a list with what the mod's own page adds to it.
    pub fn with(mut self, page: &Item) -> Item {
        (self.repo, self.forge, self.tag) = (page.repo.clone(), page.forge.clone(), page.tag.clone());
        (self.held, self.needs) = (page.held.clone(), page.needs.clone());
        for (mine, more) in [(&mut self.added, &page.added), (&mut self.updated, &page.updated)] {
            if !more.is_empty() {
                *mine = more.clone();
            }
        }
        for (mine, more) in [(&mut self.name, &page.name), (&mut self.summary, &page.summary), (&mut self.image, &page.image), (&mut self.author, &page.author), (&mut self.page, &page.page)] {
            // Lists cut long texts off.
            if mine.is_empty() || mine.ends_with("...") && !more.is_empty() {
                *mine = more.clone();
            }
        }
        self
    }
}

const DAY: u64 = 86_400;

/// A time as sites write their dates, so that the two compare as text.
pub fn day(secs: u64) -> String {
    let z = secs / DAY + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + u64::from(m <= 2))
}

/// aVIary's public registry: reviewed mods, and the runners they go into.
pub const REGISTRY: &str = "https://raw.githubusercontent.com/CrumbleCode/aVIary-registry/published/index.json";
/// The projects its curators turned down, with the reason: runners, programs, malware, unlockers.
pub const BLOCKED: &str = "https://raw.githubusercontent.com/CrumbleCode/aVIary-registry/main/denylist.json";
/// The key aVIary signs the registry with, `OFFICIAL_PUBLIC_KEY` in its source.
#[cfg(not(test))]
const KEY: &str = "KKw72u6HhVBbzhwQ3R2Joe+0QqtFpDpha4jct1qmIPM=";
/// Tests sign with a key of their own.
#[cfg(test)]
const KEY: &str = "6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=";

fn signed(list: &[u8], sig: &[u8]) -> bool {
    let plain = |b: &[u8]| STANDARD.decode(b.trim_ascii()).unwrap_or_default();
    let (Ok(key), Ok(sig)) = (PublicKey::from_slice(&plain(KEY.as_bytes())), Signature::from_slice(&plain(sig))) else { return false };
    key.verify(list, &sig).is_ok()
}

/// The registry, but only as aVIary signed it. It decides which files go where, so nobody else may write it.
pub fn registry(net: &Net) -> Res<Vec<u8>> {
    // The list and its signature are two files, and just after a change one of them can still be the old one.
    for ttl in [FRESH, 0] {
        let (list, sig) = (net.get(REGISTRY, ttl)?, net.get(&format!("{REGISTRY}.sig"), ttl)?);
        if signed(&list, &sig) {
            net.keep("registry", &list);
            return Ok(list);
        }
    }
    net.kept("registry").ok_or("aVIary's list does not carry aVIary's signature, so it was not used. Try again in a few minutes.".into())
}

/// The blocked repositories, in small letters. `ask` when a new answer may be fetched.
// ponytail: without an answer nothing is blocked by name, the rules in `listed` still hold. Pack a copy if that ever matters.
pub fn blocked(net: &Net, ask: bool) -> HashSet<String> {
    let b = if ask { net.get(BLOCKED, 7200).ok() } else { net.old(BLOCKED) };
    let v: Value = b.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    v.as_array().into_iter().flatten().map(|e| s(&e["repo"]).to_lowercase()).filter(|r| !r.is_empty()).collect()
}

/// What Mangrove shows. Rockstar's mod rules (rockstargames.com/community-resources/mod-guidelines) forbid multiplayer mods
/// without a licence, running the game where it was not released, porn, and giving away what costs money.
fn listed(m: &Item, blocked: &HashSet<String>) -> bool {
    !m.name.is_empty() && refused(m).is_none() && !blocked.contains(&m.repo.to_lowercase())
}

/// Why a mod is neither listed nor installed, if so.
pub fn refused(m: &Item) -> Option<&'static str> {
    match m.kind.as_str() {
        _ if unlocks_paid(m) => Some("it unlocks what has to be paid for"),
        _ if m.adult() => Some("it is for adults only"),
        "Multiplayer" => Some("Rockstar allows multiplayer mods only with a licence"),
        "Launchers" => Some("it is a program of its own, not a mod"),
        _ => None,
    }
}

const PORTWATCH: &str = "https://portwatch-vi.xyz/data/mods.json";
/// The most that one page of a list may weigh.
const MOST: u64 = 24 << 20;

/// What Mangrove knows of a site from before, so that it only asks for what is new.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// When the site was last asked.
    at: u64,
    /// When its list was last read to the end.
    whole: u64,
    mods: Vec<Item>,
    /// What the mods' own pages say, by id, with the change of the page that this is from.
    pages: BTreeMap<String, (String, Item)>,
    /// What a site said that wants to be left alone after an error.
    failed: String,
}

/// How often GTA6-Mods.io lets apps look by themselves, in seconds. When somebody presses a button, they may at any time.
const HOUR: u64 = 3600;

impl Saved {
    /// The number goes up when a reader below changes, so that what the old one left out is read again.
    fn file(src: Src, home: &Path) -> PathBuf {
        home.join(format!("cache/list-{src:?}-1.json"))
    }
    fn open(src: Src, home: &Path) -> Saved {
        read_json(&Saved::file(src, home)).unwrap_or_default()
    }
    fn save(&self, src: Src, home: &Path) -> Res<()> {
        write_json(&Saved::file(src, home), self)
    }
    fn list(&self, src: Src) -> Vec<Item> {
        if src == Src::Io {
            return self.pages.values().map(|p| p.1.clone()).collect();
        }
        let whole = |m: &Item| match self.pages.get(&m.id) {
            None => m.clone(),
            // These pages are read once. The repository they name stays, the version may be old by now.
            Some((at, p)) if src == Src::Fr && *at != m.updated => m.clone().with(&Item { tag: String::new(), ..p.clone() }),
            Some((_, p)) => m.clone().with(p),
        };
        self.mods.iter().map(whole).collect()
    }
}

/// The list of a site as it was at the last look, without asking.
pub fn before(src: Src, net: &Net, home: &Path, blocked: &HashSet<String>) -> Vec<Item> {
    let all = match src {
        Src::Aviary => net.kept("registry").and_then(|b| aviary(&b).ok()).unwrap_or_default(),
        // The second one is from before there was a kept one.
        Src::PortWatch => net.kept("portwatch").or_else(|| net.old(PORTWATCH)).and_then(|b| portwatch(&b).ok()).unwrap_or_default(),
        _ => Saved::open(src, home).list(src),
    };
    if all.is_empty() { all } else { finish(src, all, blocked) }
}

/// Asks a site for what is new. `asked` when somebody pressed a button for it. `early` gets what there is so far while more
/// is read.
pub fn read(src: Src, net: &Net, home: &Path, blocked: &HashSet<String>, asked: bool, early: &mut dyn FnMut(Vec<Item>)) -> Res<Vec<Item>> {
    let done = |v: Vec<Item>| Ok(finish(src, v, blocked));
    match src {
        Src::Aviary => return done(aviary(&registry(net)?)?),
        Src::PortWatch => {
            let b = net.quick(PORTWATCH, FRESH, 10)?;
            let all = portwatch(&b)?;
            net.keep("portwatch", &b);
            return done(all);
        }
        _ => {}
    }
    let mut old = Saved::open(src, home);
    let alone = if src == Src::Io && !asked { HOUR } else { FRESH };
    if now().abs_diff(old.at) < alone && (old.failed.is_empty() || !asked) {
        return if old.failed.is_empty() { done(old.list(src)) } else { Err(old.failed) };
    }
    let mut show = |s: &Saved| early(finish(src, s.list(src), blocked));
    let changed = || format!("{} changed its pages, so Mangrove cannot read them right now.", src.name());
    let mut todo: Vec<(String, String)> = match src {
        Src::GitHub => {
            // GitHub answers 10 searches a minute, so the first page of every topic comes before any second one.
            let mut topics = vec!["topic:gta6-mods", "topic:vicehook", "topic:vise+gta"];
            paged(src, &mut old, &mut show, &mut |n| {
                let (mut all, mut more) = (vec![], vec![]);
                for q in &topics {
                    let (found, held) = github(&net.fresh(&format!("https://api.github.com/search/repositories?q={q}&per_page=100&sort=updated&order=desc&page={n}"))?)?;
                    all.extend(found);
                    if held >= 100 && n < 10 {
                        more.push(*q);
                    }
                }
                topics = more;
                Ok((all, topics.is_empty()))
            })?;
            vec![]
        }
        Src::Io => {
            let map = sitemap(net, "https://gta6-mods.io/hub-sitemap.xml", "https://gta6-mods.io/mods/").inspect_err(|e| {
                // Without an answer it was not asked, so the next visit may try again.
                if e.contains(" answered ") {
                    (old.at, old.failed) = (now(), e.clone());
                    let _ = old.save(src, home);
                }
            })?;
            if map.is_empty() {
                return Err(changed());
            }
            let id = |slug: &String| format!("io:{slug}");
            if rest(map.len(), old.pages.len()) {
                old.pages.retain(|i, _| map.contains_key(&i[3..]));
            }
            let new = |(slug, at): &(&String, &String)| old.pages.get(&id(slug)).is_none_or(|p| p.0 != **at);
            map.iter().filter(new).map(|(slug, at)| (id(slug), at.clone())).collect()
        }
        Src::Fr => {
            paged(src, &mut old, &mut show, &mut |n| {
                let url = format!("https://gta6-mods.fr/wp-json/wp/v2/mods?per_page=100&_embed=author,wp:featuredmedia&_fields=slug,date_gmt,modified_gmt,title,class_list,_links,_embedded&orderby=modified&order=desc&page={n}");
                let (found, held) = fr(&net.raw(&url, MOST)?)?;
                Ok((found, held < 100))
            })?;
            // One page of this site weighs 800 KB. So each is read once, only when no other site says where the mod's home is,
            // and only some at every look. Whoever clicks on a mod gets its page at once.
            let mut known: HashMap<String, Vec<Item>> = HashMap::new();
            for m in Src::ALL.into_iter().filter(|s| s.lists_homes()).flat_map(|s| before(s, net, home, blocked)).filter(Item::direct) {
                known.entry(key(&m.name)).or_default().push(m);
            }
            let there = |m: &Item| known.get(&key(&m.name)).is_some_and(|v| v.iter().any(|o| alike(&key(&m.name), o, m)));
            let new: Vec<_> = old.mods.iter().filter(|m| !old.pages.contains_key(&m.id) && !there(m)).map(|m| (m.id.clone(), m.updated.clone())).collect();
            new.into_iter().take(60).collect()
        }
        Src::Vice => {
            paged(src, &mut old, &mut show, &mut |n| {
                let found = vice(&page(net, &if n == 1 { "https://vicemods.net/mods".into() } else { format!("https://vicemods.net/mods?page={n}") })?);
                let end = found.is_empty();
                if end && n == 1 { Err(changed()) } else { Ok((found, end)) }
            })?;
            let map = sitemap(net, "https://vicemods.net/sitemap.xml", "https://vicemods.net/mods/").unwrap_or_default();
            // Some mods are missing in the site's own index. Their pages are looked at once a day.
            let today = day(now());
            let at = |m: &Item| (if map.is_empty() { old.pages.get(&m.id).map_or(&today, |p| &p.0) } else { map.get(&m.id[3..]).unwrap_or(&today) }).clone();
            old.mods.iter().map(|m| (m.id.clone(), at(m))).filter(|(id, at)| old.pages.get(id).is_none_or(|p| p.0 != *at)).collect()
        }
        // Its mods' pages are only read when somebody looks at one.
        _ => {
            paged(src, &mut old, &mut show, &mut |n| {
                let found = liberty(&page(net, &if n == 1 { "https://libertycity.net/files/gta-6/mods/".into() } else { format!("https://libertycity.net/files/gta-6/mods/page-{n}/") })?);
                let end = found.is_empty();
                if end && n == 1 { Err(changed()) } else { Ok((found, end)) }
            })?;
            dated(&mut old.mods);
            vec![]
        }
    };
    if src != Src::Io {
        let here: HashSet<&String> = old.mods.iter().map(|m| &m.id).collect();
        old.pages.retain(|id, _| here.contains(id));
    }
    (old.at, old.failed) = (now(), String::new());
    old.save(src, home)?;
    if !todo.is_empty() {
        show(&old);
        // The newest first.
        todo.sort_by(|a, b| b.1.cmp(&a.1));
        pages(src, net, home, &mut old, todo)?;
        old.save(src, home)?;
    }
    done(old.list(src))
}

fn page(net: &Net, url: &str) -> Res<String> {
    Ok(String::from_utf8_lossy(&net.raw(url, MOST)?).into_owned())
}

/// Reads a list that shows what is new first, until a page of it has nothing new. Once a day it goes on to the end, so
/// that what was taken down there goes here too. `page` also says whether its page was the last.
fn paged(src: Src, saved: &mut Saved, show: &mut dyn FnMut(&Saved), page: &mut dyn FnMut(usize) -> Res<(Vec<Item>, bool)>) -> Res<()> {
    let whole = now().abs_diff(saved.whole) >= DAY;
    let first = saved.mods.is_empty();
    let (mut seen, mut at, mut end) = (HashSet::new(), 0, false);
    for n in 1..=400 {
        let (found, last) = match page(n).or_else(|e| if n == 1 { Err(e) } else { page(n) }) {
            Ok(x) => x,
            Err(e) if n == 1 => return Err(e),
            Err(e) => {
                // Some sites answer this way after their last page. Otherwise the rest stays as it was before.
                end = e.ends_with(" 400") || e.ends_with(" 404");
                break;
            }
        };
        let (mut new, mut more) = (false, false);
        for mut m in found.into_iter().filter(|m| seen.insert(m.id.clone())) {
            more = true;
            match saved.mods.iter().position(|o| o.id == m.id) {
                Some(i) => {
                    let o = saved.mods.remove(i);
                    new |= o.updated != m.updated;
                    if m.added.is_empty() {
                        m.added = o.added;
                    }
                }
                None => new = true,
            }
            saved.mods.insert(at, m);
            at += 1;
        }
        // Past its end a site can show its last page again.
        end = last || !more && src != Src::GitHub;
        if end || !whole && !new {
            break;
        }
        if first && n % 10 == 1 {
            show(saved);
        }
    }
    if end && rest(at, saved.mods.len()) {
        saved.mods.truncate(at);
        saved.whole = now();
    }
    Ok(())
}

/// Whether `now` mods can be all that is left of `before`. A site that suddenly shows less than half of its mods has a
/// problem, and then what it showed before stays.
/// ponytail: a site that really gets that small keeps its old mods here. Count the days if one ever does.
fn rest(now: usize, before: usize) -> bool {
    before < 40 || now * 2 >= before
}

/// The pages of a site's own index that lie below `under`, with the time of their last change.
fn sitemap(net: &Net, url: &str, under: &str) -> Res<BTreeMap<String, String>> {
    let map = String::from_utf8_lossy(&net.fresh(url)?).into_owned();
    let one = |u: &str| Some((between(u, "<loc>", "<").trim().strip_prefix(under)?.to_string(), between(u, "<lastmod>", "<").trim().to_string()));
    Ok(map.split("<url>").skip(1).filter_map(one).filter(|(slug, _)| plain_slug(slug)).collect())
}

fn plain_slug(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || "-_%".contains(c))
}

/// Reads the mods' own pages, two at a time, and keeps what they say. A site that fails five times in a row is left alone,
/// and one that says that this is too much at once.
fn pages(src: Src, net: &Net, home: &Path, saved: &mut Saved, todo: Vec<(String, String)>) -> Res<()> {
    let (todo, failed, (tx, rx)) = (&Mutex::new(todo.into_iter()), &AtomicUsize::new(0), channel());
    let next = || if failed.load(Relaxed) < 5 { todo.lock().unwrap().next() } else { None };
    std::thread::scope(|sc| {
        for _ in 0..2 {
            let tx = tx.clone();
            sc.spawn(move || {
                while let Some((id, at)) = next() {
                    match own_page(src, net, &address(src, &id)) {
                        Ok(p) => {
                            match p {
                                Some(_) => failed.store(0, Relaxed),
                                None => _ = failed.fetch_add(1, Relaxed),
                            }
                            let _ = tx.send((id, at, p));
                        }
                        // It is gone, which is an answer too.
                        Err(e) if e.ends_with(" 404") => drop(tx.send((id, at, Some(Item::default())))),
                        Err(e) => _ = failed.fetch_add(if e.ends_with(" 429") { 9 } else { 1 }, Relaxed),
                    }
                }
            });
        }
        drop(tx);
        for (n, (id, at, p)) in rx.iter().enumerate() {
            // What an unreadable page said before is better than nothing, and it is asked again next time.
            if let Some(p) = p {
                let known = if p.name.is_empty() { String::new() } else { id.clone() };
                saved.pages.insert(id, (at, Item { id: known, ..p }));
            }
            if n % 200 == 199 {
                saved.save(src, home).inspect_err(|_| failed.store(9, Relaxed))?;
            }
        }
        Ok(())
    })
}

/// Where the page of a mod is, by its id on that site.
fn address(src: Src, id: &str) -> String {
    let slug = id.split_once(':').map_or(id, |x| x.1);
    match src {
        Src::Io => format!("https://gta6-mods.io/mods/{slug}"),
        Src::Fr => format!("https://gta6-mods.fr/en/{slug}/"),
        _ => format!("https://vicemods.net/mods/{slug}"),
    }
}

/// What a mod's own page on one of the sites says. None when Mangrove cannot make sense of it.
pub fn own_page(src: Src, net: &Net, url: &str) -> Res<Option<Item>> {
    let html = page(net, url)?;
    let read = match src {
        Src::Io => io_page(&html, url),
        Src::Fr => Some(fr_page(&html)),
        Src::Vice => vice_page(&html, url),
        Src::Liberty => liberty_page(&html, url),
        _ => None,
    };
    Ok(read.map(|m| Item { page: url.into(), ..m }))
}

/// The line of a list with what the mod's own page adds. None when that shows that Mangrove does not list it.
pub fn opened(src: Src, m: Item, page: &Item, blocked: &HashSet<String>) -> Option<Item> {
    finish(src, vec![m.with(page)], blocked).pop()
}

/// Leaves out what Mangrove does not show, and notes where the rest is from.
fn finish(src: Src, all: Vec<Item>, blocked: &HashSet<String>) -> Vec<Item> {
    let mut all = if src == Src::GitHub { with_ours(all) } else { all };
    for m in &mut all {
        // A page can link the program that its mod was made for. That is not the mod's home.
        if !src.lists_homes() && blocked.contains(&m.repo.to_lowercase()) && !m.own() {
            (m.repo, m.forge) = Default::default();
        }
        m.from = vec![(src, m.page.clone(), m.tag.clone())];
        if m.also.is_empty() {
            m.also.push(m.id.clone());
        }
    }
    all.retain(|m| listed(m, blocked));
    all
}

/// Our own trainer. GitHub's search can miss a young repository, and never says how to use a mod.
fn with_ours(mut all: Vec<Item>) -> Vec<Item> {
    let own = Item {
        id: crate::core::FLAMINGO.into(),
        name: "Flamingo".into(),
        summary: "A light trainer for GTA VI, for story mode only: weapons, health, money, police, vehicles, teleport, time and weather. It never connects to the internet. Needs VISE.".into(),
        author: "BlackPaw21".into(),
        kind: "Menus".into(),
        forge: "github".into(),
        repo: "BlackPaw21/Flamingo".into(),
        page: "https://github.com/BlackPaw21/Flamingo".into(),
        how: "Load your story, then press F12, or LB and D-pad right on a controller. Move with the arrows or the D-pad, change the tab with Q and E or LB and RB, choose with Enter or A, go back with Backspace or B. Without the menu, F1 teleports to your waypoint and F3 clears the wanted level. VISE's own menu stays off while Flamingo is installed.".into(),
        keys: ["F1", "F3", "F12"].map(String::from).into(),
        ..Default::default()
    };
    match all.iter_mut().find(|m| m.id == own.id) {
        Some(m) => (m.summary, m.how, m.keys, m.kind) = (own.summary, own.how, own.keys, own.kind),
        None => all.push(own),
    }
    all
}

/// GTA+, the Ultimate Edition (UED) and the Vintage Vice City pack (VVC) cost money.
/// Tools that unlock them are neither listed nor installed.
fn unlocks_paid(m: &Item) -> bool {
    let t = format!("{} {} {}", m.name, m.repo, m.summary).to_lowercase();
    ["gta+", "gta plus ", "gtaplus", "gta-plus", "entitlement", "localmember", "storewatch", "ued-vvc", "ued vvc"].iter().any(|w| t.contains(w))
}

fn s(v: &Value) -> String {
    text(v.as_str().unwrap_or_default())
}
fn n(v: &Value) -> u32 {
    v.as_u64().unwrap_or(0).min(u32::MAX as u64) as u32
}
fn https(v: &Value) -> String {
    v.as_str().filter(|u| u.starts_with("https://")).unwrap_or_default().into()
}
fn list<'a>(v: &'a Value, what: &str) -> Res<&'a Vec<Value>> {
    v.as_array().ok_or(format!("{what} changed its list"))
}

/// Character references and stray white space, as web pages write them.
fn text(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find('&') {
        out += &rest[..i];
        rest = &rest[i..];
        let end = rest.char_indices().take(10).find(|c| c.1 == ';').map(|c| c.0);
        let c = end.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "rsquo" | "prime" => Some('\u{2019}'),
            "lsquo" => Some('\u{2018}'),
            "ldquo" => Some('\u{201C}'),
            "rdquo" => Some('\u{201D}'),
            "ndash" => Some('\u{2013}'),
            "mdash" => Some('\u{2014}'),
            "hellip" => Some('\u{2026}'),
            x => {
                let x = x.strip_prefix('#')?;
                let code = x.strip_prefix(['x', 'X']).map_or_else(|| x.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?;
                char::from_u32(code)
            }
        });
        out.push(c.unwrap_or('&'));
        rest = &rest[if c.is_some() { end.unwrap() + 1 } else { 1 }..];
    }
    out += rest;
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What stands between two marks, or nothing when one of them is missing.
fn between<'a>(t: &'a str, from: &str, to: &str) -> &'a str {
    t.split_once(from).and_then(|x| x.1.split_once(to)).map_or("", |x| x.0)
}

/// The words of a piece of a page without its tags.
fn words(html: &str) -> String {
    let (first, rest) = html.split_once('<').unwrap_or((html, ""));
    let rest = rest.split('<').map(|t| t.split_once('>').map_or("", |x| x.1));
    text(&std::iter::once(first).chain(rest).collect::<Vec<_>>().join(" "))
}

/// What a page says about things of this kind in the form made for programs.
fn data(html: &str, kind: &'static str) -> impl Iterator<Item = Value> {
    let blocks = html.split("application/ld+json").skip(1).filter_map(|p| p.split_once('>')?.1.split_once("</script>"));
    let all = blocks.filter_map(|b| serde_json::from_str::<Value>(b.0).ok()).flat_map(|v| match v["@graph"].as_array() {
        Some(all) => all.clone(),
        None => vec![v],
    });
    all.filter(move |v| v["@type"] == kind)
}

/// What it says about its mod.
fn about(html: &str) -> Option<Value> {
    data(html, "SoftwareApplication").next()
}

/// "1/68 engines flagged" or "Clean (0/68)" as numbers. None without a result.
fn share(t: &str) -> Option<(u32, u32)> {
    let pair = t.split(|c: char| !c.is_ascii_digit() && c != '/').find_map(|w| w.split_once('/').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))));
    pair.or_else(|| t.to_lowercase().contains("clean").then_some((0, 0)))
}

/// The repository that an address leads to, if it is on a site whose releases Mangrove can read.
fn home_of(url: &str) -> Option<(String, String)> {
    let to = url.split_once("https://vicemods.net/leaving?to=").map_or(url.into(), |x| unescape(x.1));
    let (site, path) = to.strip_prefix("https://")?.split_once('/')?;
    let forge = FORGES.iter().find(|f| site.trim_start_matches("www.").eq_ignore_ascii_case(f.1))?.0;
    let mut parts = path.split(['/', '?', '#']);
    let (owner, name) = (parts.next()?, parts.next()?);
    let repo = format!("{owner}/{}", name.trim_end_matches('.').trim_end_matches(".git"));
    let page = ["sponsors", "orgs", "topics", "features", "settings", "marketplace", "apps", "users", "explore", "search"].contains(&owner);
    (repo_ok(&repo) && !page).then(|| (forge.into(), repo))
}

/// Whole words only: "car" must not match "scary".
fn guess(t: &str, or: &str) -> String {
    let low = t.to_lowercase();
    let words: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).collect();
    let has = |l: &[&str]| l.iter().any(|w| if w.contains([' ', '-']) { low.contains(w) } else { words.contains(w) });
    let table: [(&str, &[&str]); 11] = [
        ("Launchers", &["launcher", "mod manager"]),
        ("Multiplayer", &["multiplayer", "coop", "co op", "co-op"]),
        ("Menus", &["trainer", "menu", "mod menu"]),
        ("Loaders", &["script hook", "scripthook", "loader", "framework", "sdk", "toolkit"]),
        ("Tools", &["save editor", "converter", "rpf", "explorer", "extractor", "blender", "savegame"]),
        ("Camera", &["camera", "fov", "first person", "freecam"]),
        ("Audio", &["radio", "music", "sound", "audio", "spotify", "playlist"]),
        ("Vehicles", &["car", "cars", "vehicle", "vehicles", "bike", "drift", "engine", "handling", "driving", "aircraft", "boat", "speedometer", "traffic"]),
        ("Characters", &["skin", "outfit", "clothing", "hair", "character", "jason", "lucia", "ped", "model"]),
        ("Graphics", &["graphics", "hdr", "lighting", "weather", "texture", "textures", "shader", "visual"]),
        ("Fixes", &["fix", "fixes", "crash", "stutter", "performance", "patch"]),
    ];
    table.iter().find(|x| has(x.1)).map_or(or, |x| x.0).into()
}

fn aviary(b: &[u8]) -> Res<Vec<Item>> {
    let v: Value = serde_json::from_slice(b).why("aVIary")?;
    let all = list(&v["mods"], "aVIary")?;
    let home = |m: &Value| home_of(m["versions"][0]["asset"]["url"].as_str()?);
    let (mut count, mut shown): (HashMap<String, u32>, HashMap<String, u32>) = Default::default();
    for m in all {
        *count.entry(home(m).unwrap_or_default().1.to_lowercase()).or_default() += 1;
        for i in m["images"].as_array().into_iter().flatten() {
            *shown.entry(s(i)).or_default() += 1;
        }
    }
    let mut out = vec![];
    for m in all {
        let Some(vs) = m["versions"].as_array() else { continue };
        // The registry keeps versions in no fixed order.
        let Some(new) = vs.iter().reduce(|a, b| if crate::core::newer(&s(&b["version"]), &s(&a["version"])) { b } else { a }) else { continue };
        // A repository with several mods cannot say which file is which. The registry can.
        // A release named after its mod says the same: the next one may be for another mod.
        let tag = s(&new["asset"]["url"]).split('/').nth(7).map(crate::core::line).unwrap_or_default();
        let named = !tag.is_empty() && tag == plain(&s(&m["name"]));
        let (forge, own) = home(m).filter(|r| count[&r.1.to_lowercase()] == 1 && !named).unwrap_or_default();
        let id = s(&m["id"]);
        let cats: Vec<String> = m["category"].as_array().into_iter().flatten().map(s).collect();
        let kind = match cats.first().map(|c| c.as_str()) {
            _ if m["kind"] == "framework" => "Loaders".into(),
            Some("vehicles") => "Vehicles".into(),
            Some("menus" | "trainers") => "Menus".into(),
            Some("camera") => "Camera".into(),
            Some("music") => "Audio".into(),
            Some("characters") => "Characters".into(),
            Some("coop") => "Multiplayer".into(),
            Some("tools") => guess(&s(&m["name"]), "Tools"),
            _ => guess(&s(&m["name"]), "Gameplay"),
        };
        let names = |v: &Value| v.as_array().into_iter().flatten().map(|x| if x.is_string() { s(x) } else { s(&x["id"]) }).collect::<Vec<_>>();
        let url = https(&new["asset"]["url"]);
        let (sha, size) = (s(&new["asset"]["sha256"]), new["asset"]["size"].as_u64().unwrap_or(0));
        let card = Card {
            version: s(&new["version"]),
            rules: serde_json::from_value(new["install"].clone()).unwrap_or_default(),
            keep: names(&new["keep_on_update"]).iter().filter_map(|k| crate::plan::place(k).ok()).collect(),
            needs: names(&m["requires"]),
            conflicts: names(&m["conflicts"]),
            keys: names(&m["claims"]["hotkeys"]),
            how: s(&m["how_to_use"]["en"]),
            news: new["changelog"]["en"].as_str().unwrap_or_default().trim().into(),
            id: id.clone(),
            url,
            sha,
            size,
        };
        let usable = home_of(&card.url).is_some() && card.sha.len() == 64 && !card.rules.is_empty();
        let (here, there) = (format!("aviary:{id}"), format!("{forge}:{}", own.to_lowercase()));
        out.push(Item {
            also: if own.is_empty() { vec![here.clone()] } else { vec![there.clone(), here.clone()] },
            id: if own.is_empty() { here } else { there },
            name: s(&m["name"]),
            summary: s(&m["summary"]["en"]),
            author: s(&m["author"]),
            kind,
            forge,
            repo: own,
            tag: card.version.clone(),
            page: format!("https://aviary.at/mods/{id}/"),
            image: picture(&s(&m["name"]), &m["images"], &shown),
            stars: n(&m["stars"]),
            downloads: n(&m["downloads"]),
            updated: s(&new["released"]),
            added: vs.iter().map(|v| s(&v["released"])).filter(|t| !t.is_empty()).min().unwrap_or_default(),
            works: new["builds"].as_object().into_iter().flatten().filter(|b| b.1 != "untested").map(|b| (b.0.to_lowercase(), b.1 == "works")).collect(),
            card: usable.then_some(card),
            ..Default::default()
        });
    }
    Ok(out)
}

/// The registry lists every picture of a repository for each of its mods. The one filed under the
/// mod's own name is right. One that several mods list shows none of them in particular.
fn picture(name: &str, all: &Value, shown: &HashMap<String, u32>) -> String {
    let all: Vec<String> = all.as_array().into_iter().flatten().map(https).filter(|u| !u.is_empty()).collect();
    let name = key(name);
    // The address begins with host, owner, repository and branch, which every picture has in common.
    let named = |u: &&String| name.chars().count() >= 4 && plain(&u.replace("%20", " ").split('/').skip(6).collect::<String>()).contains(&name);
    let alone = |u: &&String| shown.get(*u).is_none_or(|n| *n < 2);
    all.iter().find(named).or_else(|| all.iter().find(alone)).cloned().unwrap_or_default()
}

/// What most players say about a mod on one runner, under the runner's short and full name.
fn votes(w: &Value) -> Vec<(String, bool)> {
    let (yes, all) = (n(&w["yes"]) as u64 * 2, n(&w["n"]) as u64);
    if yes == all { vec![] } else { [&w["build"], &w["name"]].map(|x| (s(x).to_lowercase(), yes > all)).into() }
}

fn portwatch(b: &[u8]) -> Res<Vec<Item>> {
    let v: Value = serde_json::from_slice(b).why("PortWatch")?;
    let mut out = vec![];
    for m in list(&v["mods"], "PortWatch")? {
        let (repo, gh) = (s(&m["repo"]), &m["gh"]);
        if !m["hidden"].is_null() || gh["archived"] == true {
            continue;
        }
        let forge = m["forge"].as_str().unwrap_or("github").to_string();
        let about = [&gh["description"], &gh["lead"], &m["summary"]].into_iter().map(s).find(|t| !t.is_empty()).unwrap_or_default();
        let words = format!("{} {about}", s(&m["name"]));
        out.push(Item {
            id: format!("{forge}:{}", repo.to_lowercase()),
            name: s(&m["name"]),
            author: repo.split('/').next().unwrap_or_default().into(),
            kind: match m["category"].as_str().unwrap_or_default() {
                "launchers" => "Launchers".into(),
                "menus" => "Menus".into(),
                "hooks" => "Loaders".into(),
                "multiplayer" => "Multiplayer".into(),
                "fixes" => "Fixes".into(),
                "graphics" => "Graphics".into(),
                _ => guess(&words, "Gameplay"),
            },
            page: format!("https://portwatch-vi.xyz/mods/{}", s(&m["id"])),
            summary: about,
            forge,
            repo,
            tag: s(&gh["release"]["tag"]),
            image: https(&gh["image"]),
            stars: n(&gh["stars"]),
            likes: n(&m["likes"]),
            works: m["works"].as_array().into_iter().flatten().flat_map(votes).collect(),
            updated: s(if gh["release"]["at"].is_string() { &gh["release"]["at"] } else { &m["listedAt"] }),
            added: s(&m["listedAt"]),
            ..Default::default()
        });
    }
    Ok(out)
}

/// Second value: how many entries the page held, to know whether another follows.
fn github(b: &[u8]) -> Res<(Vec<Item>, usize)> {
    let v: Value = serde_json::from_slice(b).why("GitHub")?;
    if v["incomplete_results"] == true {
        return Err("GitHub did not finish its search. Try again in a minute.".into());
    }
    let all = list(&v["items"], "GitHub")?;
    let mut out = vec![];
    for r in all {
        let (full, about) = (s(&r["full_name"]), s(&r["description"]));
        let topics: Vec<String> = r["topics"].as_array().into_iter().flatten().map(s).collect();
        let t = format!("{full} {about} {}", topics.join(" ")).to_lowercase();
        // Topics are shared with projects for other games.
        let six = ["gta6", "gta 6", "gta-6", "gtavi", "gta vi", "gta-vi", "grand theft auto vi", "vicehook"].iter().any(|w| t.contains(w));
        if !six || t.contains("template") || r["archived"] == true {
            continue;
        }
        let name = s(&r["name"]).replace(['-', '_'], " ");
        out.push(Item {
            id: format!("github:{}", full.to_lowercase()),
            kind: guess(&format!("{name} {about}"), "Gameplay"),
            name,
            summary: about,
            author: s(&r["owner"]["login"]),
            forge: "github".into(),
            repo: full,
            page: https(&r["html_url"]),
            stars: n(&r["stargazers_count"]),
            updated: s(&r["pushed_at"]),
            added: s(&r["created_at"]),
            ..Default::default()
        });
    }
    Ok((out, all.len()))
}

/// Second value: how many entries the page held, to know whether another follows.
fn fr(b: &[u8]) -> Res<(Vec<Item>, usize)> {
    let v: Value = serde_json::from_slice(b).why("GTA6-Mods.fr")?;
    let all = list(&v, "GTA6-Mods.fr")?;
    let mut out = vec![];
    for p in all {
        let class = p["class_list"].as_array().into_iter().flatten().map(s).collect::<Vec<_>>().join(" ");
        let (slug, name) = (s(&p["slug"]), s(&p["title"]["rendered"]));
        // Shared save games are not mods.
        if class.contains("sauvegarde") || !plain_slug(&slug) {
            continue;
        }
        let media = &p["_embedded"]["wp:featuredmedia"][0];
        let has = |w: &str| class.contains(w);
        out.push(Item {
            id: format!("fr:{slug}"),
            kind: match () {
                _ if has("-trainer") => "Menus".into(),
                _ if has("vehicul") || has("peinture") => "Vehicles".into(),
                _ if has("category-joueur") => "Characters".into(),
                _ if has("graphi") => "Graphics".into(),
                _ if has("outils") => "Tools".into(),
                _ if has("multijoueur") => "Multiplayer".into(),
                _ => guess(&name, "Gameplay"),
            },
            author: s(&p["_embedded"]["author"][0]["name"]),
            page: format!("https://gta6-mods.fr/en/{slug}/"),
            image: Some(https(&media["media_details"]["sizes"]["medium_large"]["source_url"])).filter(|u| !u.is_empty()).unwrap_or_else(|| https(&media["source_url"])),
            updated: s(&p["modified_gmt"]),
            added: s(&p["date_gmt"]),
            name,
            ..Default::default()
        });
    }
    Ok((out, all.len()))
}

/// What a page of GTA6-Mods.fr adds to the list: the version beside the name and the repository.
fn fr_page(html: &str) -> Item {
    // The label and the number are two headings. The number's one carries this class, which the page's styles name too.
    let named = |x: &(&str, &str)| x.0.ends_with([' ', '"']) && x.1.starts_with([' ', '"']);
    let at = html.match_indices("version1").map(|(i, w)| (&html[..i], &html[i + w.len()..])).filter(named);
    let tag = at.map(|x| text(between(x.1.split_once("elementor-heading-title").map_or("", |y| y.1), ">", "<"))).find(|v| !v.is_empty());
    let link = html.split_once("<span class=\"elementor-icon-list-text\">GitHub repository").and_then(|x| x.0.rsplit_once("href=\"")?.1.split_once('"'));
    let (forge, repo) = link.and_then(|x| home_of(x.0)).unwrap_or_default();
    Item { tag: tag.unwrap_or_default(), forge, repo, ..Default::default() }
}

/// One page of GTA6-Mods.io. It has no list, so this is all there is.
fn io_page(html: &str, url: &str) -> Option<Item> {
    let app = about(html)?;
    let (name, summary, author) = (s(&app["name"]), s(&app["description"]), s(&app["author"]["name"]));
    let slug = url.rsplit('/').next()?;
    // Shared save games are not mods.
    if name.to_lowercase().contains("save game") {
        return Some(Item::default());
    }
    // The page's download button names the repository. Without one, the author's own text may link it, among others.
    let button = html.split_once(r#"link\":{\"owner\":\""#).map(|x| format!("https://github.com/{}/{}", x.1.split('\\').next().unwrap_or_default(), between(x.1, r#"\",\"repo\":\""#, "\\")));
    let own = html.split_once("About this mod</h2>").map_or("", |x| x.1);
    // Further down anyone can post a link.
    let own = &own[..["<dialog", "<section"].iter().filter_map(|t| own.find(t)).min().unwrap_or(0)];
    let said: Vec<_> = own.split("https://").skip(1).filter_map(|r| home_of(&format!("https://{}", r.split(['"', '<', ' ', ')', '&']).next()?))).collect();
    let mine = |x: &&(String, String)| Item { repo: x.1.clone(), name: name.clone(), author: author.clone(), ..Default::default() }.own();
    // Authors also link their other mods.
    let named = |x: &&(String, String)| x.1.split_once('/').is_some_and(|(owner, repo)| person(owner, &author) && like(repo, &name));
    let (forge, repo) = button.and_then(|u| home_of(&u)).or_else(|| said.iter().find(named).or_else(|| said.iter().find(mine)).cloned()).unwrap_or_default();
    // Some files lie on the site itself, which checks them before it lists them. Its terms (gta6-mods.io/terms, "Using our
    // listings in your app") let apps show these mods, but only a browser may fetch the files.
    let version = between(html, &format!("/api/v1/mods/{slug}/download?v="), "\"");
    let scan = (words(between(html, ">Virus scan</dt>", "</dd>")) == "Scanned and hash-verified").then_some((0, 0));
    let held = Held { page: url.into(), version: unescape(version), scan, ..Default::default() };
    let needs = between(html, "data-testid=\"mod-dependencies\"", "</ul>").split("<li").skip(1).map(|li| {
        let id = between(li, "href=\"/mods/", "\"");
        (if plain_slug(id) { format!("io:{id}") } else { String::new() }, text(between(li, "text-fg\">", "<")))
    });
    let tag = s(&app["softwareVersion"]);
    Some(Item {
        kind: guess(&format!("{name} {summary}"), "Gameplay"),
        tag: if tag.is_empty() { held.version.clone() } else { tag },
        image: https(&app["image"]),
        downloads: n(&app["interactionStatistic"]["userInteractionCount"]),
        updated: s(&app["dateModified"]),
        added: s(&app["datePublished"]),
        needs: needs.filter(|x| !x.1.is_empty()).collect(),
        held: if version.is_empty() { vec![] } else { vec![held] },
        name,
        summary,
        author,
        forge,
        repo,
        ..Default::default()
    })
}

/// One page of ViceMods' list, without versions. What it writes for programs says which mods are there. The tiles only add
/// to that, because they change with the looks of the site. Without them the mods' own pages say most of it too.
fn vice(html: &str) -> Vec<Item> {
    let tiles: HashMap<&str, &str> = html.split("<article class=\"card").skip(1).map(|t| (between(t, "<a class=\"titlelink\" href=\"", "\""), t)).collect();
    let one = |m: &Value| {
        let page = m["url"].as_str()?;
        let slug = page.strip_prefix("https://vicemods.net/mods/").filter(|s| plain_slug(s))?;
        let tile = tiles.get(page).copied().unwrap_or_default();
        let (name, summary) = (s(&m["name"]), words(between(tile, "<p class=\"desc\">", "</p>")));
        let kind = match words(between(tile, "<span class=\"badge\"", "</span>").split_once('>').map_or("", |x| x.1)).to_lowercase().as_str() {
            "vehicles" => "Vehicles".into(),
            "player models" => "Characters".into(),
            "graphics" => "Graphics".into(),
            "sound" => "Audio".into(),
            "tools" => guess(&name, "Tools"),
            _ => guess(&format!("{name} {summary}"), "Gameplay"),
        };
        Some(Item {
            id: format!("vm:{slug}"),
            author: words(between(between(tile, "<div class=\"author\">", "</div>"), "class=\"trunc\">", "</span>")),
            image: Some(between(tile, "src=\"", "\"")).filter(|u| u.starts_with("https://")).unwrap_or_default().into(),
            downloads: count(between(tile, "Downloads:</span>", "<")),
            added: date(between(tile, "title=\"Added ", "\"")),
            page: page.into(),
            kind,
            name,
            summary,
            ..Default::default()
        })
    };
    let lists: Vec<Value> = data(html, "ItemList").collect();
    lists.iter().flat_map(|l| l["itemListElement"].as_array()).flatten().filter_map(one).filter(|m| !m.name.is_empty()).collect()
}

/// "1,204" or "6.1K" as a number.
fn count(t: &str) -> u32 {
    let t = t.trim().replace(',', "");
    let end = t.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(t.len());
    let many = match &t[end..] {
        x if x.starts_with('K') => 1e3,
        x if x.starts_with('M') => 1e6,
        _ => 1.0,
    };
    (t[..end].parse().unwrap_or(0.0_f64) * many).round() as u32
}

/// A mod's own page on ViceMods. Most only link the author's page, and some hold the file themselves.
fn vice_page(html: &str, url: &str) -> Option<Item> {
    let app = about(html)?;
    let row = html.split("class=\"vh\">").skip(1).find(|r| r.contains("<span class=\"pill\">Current</span>")).unwrap_or_default();
    let version = text(between(row, "<strong>", "</strong>"));
    // The site's own box about the file comes after everything that the author wrote.
    let side = html.rsplit_once("id=\"download\">").map_or("", |x| x.1);
    let of = |what: &str| side.split_once(&format!("<dt>{what}</dt>")).map_or("", |x| between(x.1, "<dd", "</dd>"));
    let sha = Some(between(of("SHA-256"), "title=\"", "\"")).filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()));
    let file = between(row, "<a class=\"btn\" href=\"", "\"");
    // Only a file that lies here has a checksum. One elsewhere has a badge that says so.
    let here = file.starts_with(&format!("{url}/")) && !row.contains(">External link</span>") && sha.is_some();
    let held = Held {
        page: url.into(),
        version: version.clone(),
        file: Asset { name: text(between(of("File"), "title=\"", "\"")), url: file.into(), sha: sha.map(String::from) },
        scan: share(&words(of("Virus scan"))),
        news: words(between(row, "<div class=\"log prose\">", "</div>")),
    };
    let (forge, repo) = home_of(app["isBasedOn"].as_str().unwrap_or_default()).unwrap_or_default();
    let needs = between(side, "<ul class=\"reqs\">", "</ul>").split("<strong>").skip(1).map(|li| {
        let name = li.split("</strong>").next().unwrap_or_default();
        let link = between(name, "href=\"", "\"");
        let there = link.strip_prefix("https://vicemods.net/mods/").filter(|s| plain_slug(s)).map(|s| format!("vm:{s}"));
        let there = there.or_else(|| home_of(link).map(|(forge, repo)| format!("{forge}:{}", repo.to_lowercase())));
        (there.unwrap_or_default(), words(name))
    });
    Some(Item {
        tag: if version.is_empty() { s(&app["softwareVersion"]) } else { version },
        added: s(&app["datePublished"]),
        updated: s(&app["dateModified"]),
        summary: s(&app["description"]),
        author: s(&app["author"]["name"]),
        image: https(&app["image"]),
        needs: needs.filter(|x| !x.1.is_empty()).collect(),
        held: if here { vec![held] } else { vec![] },
        name: s(&app["name"]),
        forge,
        repo,
        ..Default::default()
    })
}

/// "27 December 2026", as LibertyCity writes it, or "Dec 27, 2026", as ViceMods does, as text that sorts by time.
fn date(t: &str) -> String {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let w: Vec<&str> = t.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()).collect();
    let [a, b, y] = w[..] else { return String::new() };
    let month = |w: &str| MONTHS.iter().position(|m| w.to_lowercase().starts_with(m));
    let (d, m) = month(a).map_or_else(|| (a, month(b)), |m| (b, Some(m)));
    match (d.parse::<u8>(), m, y.parse::<u16>()) {
        (Ok(d @ 1..=31), Some(m), Ok(y @ 2000..=9999)) => format!("{y}-{:02}-{d:02}", m + 1),
        _ => String::new(),
    }
}

/// One page of LibertyCity's list. Its programs may read the list, but only a browser may fetch the files.
fn liberty(html: &str) -> Vec<Item> {
    let one = |part: &str| {
        let link = between(part, "<h3>", "</h3>");
        let page = between(link, "href=\"", "\"");
        let number = page.strip_prefix("https://libertycity.net/files/gta-6/")?.split('-').next().filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))?;
        let row = |what: &str| part.split_once(&format!("p_title\">{what}:</span>")).map_or("", |x| x.1.split("p_title").next().unwrap_or_default());
        let when = |what: &str| date(words(row(what)).split(['|', ',']).next().unwrap_or_default().trim());
        let (up, again) = (when("Uploaded"), when("Updated"));
        let name = words(link);
        Some(Item {
            id: format!("lc:{number}"),
            kind: guess(&name, "Gameplay"),
            author: text(between(row("Author"), "title=\"", "\"")),
            page: page.into(),
            image: Some(between(part, "data-thumb=\"", "\"")).filter(|u| u.starts_with("https://")).unwrap_or_default().into(),
            downloads: count(&words(row("Downloads"))),
            summary: words(between(part, "<div class=\"desk_only\">", "</div>")),
            updated: if again.is_empty() { up.clone() } else { again },
            added: up,
            name,
            ..Default::default()
        })
    };
    html.split("<div class=\"fileblock").skip(1).filter_map(one).filter(|m| !m.name.is_empty()).collect()
}

/// An updated mod's row no longer says when it first came. Its number does, because LibertyCity counts up.
fn dated(mods: &mut [Item]) {
    let number = |m: &Item| m.id[3..].parse::<u64>().unwrap_or(0);
    let known: BTreeMap<u64, String> = mods.iter().filter(|m| !m.added.is_empty()).map(|m| (number(m), m.added.clone())).collect();
    for m in mods.iter_mut().filter(|m| m.added.is_empty()) {
        m.added = known.range(..number(m)).next_back().map_or(String::new(), |x| x.1.clone());
    }
}

/// A mod's own page on LibertyCity: its version, and what the file is called and must be, because a browser fetches it.
fn liberty_page(html: &str, url: &str) -> Option<Item> {
    let app = about(html)?;
    let about = s(&app["description"]);
    let file = between(html, "<li class=\"internal\">", "</li>");
    let version = text(between(file, "class=\"filenote\">", "<"));
    let version = Some(version).filter(|v| v.len() <= 20 && v.contains(|c: char| c.is_ascii_digit())).unwrap_or_default();
    let sha = Some(between(file, "virustotal.com/gui/file/", "\"")).filter(|s| s.len() == 64);
    let scan = file.split_once("class=\"virustotal ").map(|x| if x.1.starts_with("green") { (0, 0) } else { (1, 0) });
    let held = Held {
        page: url.into(),
        version: version.clone(),
        file: Asset { name: text(between(file, "class=\"filename\">", "<")), url: String::new(), sha: sha.map(String::from) },
        scan,
        news: String::new(),
    };
    Some(Item {
        tag: version,
        // It begins with "Download this mod for GTA 6."
        summary: if about.starts_with("Download ") { about.split_once(". ").map_or(String::new(), |x| x.1.into()) } else { about },
        held: if file.is_empty() { vec![] } else { vec![held] },
        ..Default::default()
    })
}

fn plain(t: &str) -> String {
    t.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// The words of a text that say which mod it is.
fn own_words(t: &str) -> Vec<String> {
    let noise = ["gta", "gtavi", "gta6", "vi", "6", "pc", "mod", "mods", "the", "for", "and", "a", "vise", "vicehook", "asi", "plugin", "script"];
    // Version numbers in titles change with every release.
    let number = |w: &str| w.contains('.') || w.trim_start_matches('v').chars().all(|c| c.is_ascii_digit());
    let low = t.to_lowercase();
    let all: Vec<&str> = low.split(|c: char| !c.is_alphanumeric() && c != '.').filter(|w| !number(w)).collect();
    let own: Vec<String> = all.iter().filter(|w| !noise.contains(w)).map(|w| w.to_string()).collect();
    // VISE itself is a mod too.
    if own.is_empty() { all.iter().filter(|w| ["vise", "vicehook"].contains(w)).map(|w| w.to_string()).collect() } else { own }
}

/// Those of a title, from its first part that has any.
fn title(name: &str) -> Vec<String> {
    name.split(['(', '[', '|', '\u{2013}', '\u{2014}', ':']).map(own_words).find(|w| !w.is_empty()).unwrap_or_default()
}

/// The same for all spellings of one title.
fn key(name: &str) -> String {
    title(name).concat()
}

/// The titles that a mod goes by: the whole one, and what stands before a hyphen, because one site writes a dash where
/// another has a hyphen, or adds a few words. A fix for a mod is another mod.
fn keys(name: &str) -> Vec<String> {
    let fix = |rest: &str| rest.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| ["fix", "patch"].contains(&w));
    let short = name.split_once(" - ").filter(|x| !fix(x.1)).map_or(String::new(), |x| key(x.0));
    let whole = key(name);
    if short.is_empty() || short == whole { vec![whole] } else { vec![whole, short] }
}

/// Whether a file is called like a mod, as "NightTaxi_v1.2.zip" is for "Night Taxi".
pub fn named_like(file: &str, name: &str) -> bool {
    let stem = file.rsplit_once('.').map_or(file, |x| x.0);
    let bare = plain(stem);
    like(stem, name) || keys(name).into_iter().chain([plain(name)]).any(|k| k.chars().count() >= 4 && bare.contains(&k))
}

/// Whether only one of two titles is about a fix, a translation or a preset. Then that is another mod, made for the other one.
fn made_for(a: &str, b: &str) -> bool {
    let extra = |t: &str| t.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| ["fix", "translation", "localization", "localisation", "traduction", "preset", "presets"].contains(&w));
    extra(a) != extra(b)
}

/// What two titles say after their common beginning `k`: nothing in one of them (None), the same thing, or two things, as
/// in "Night: Weather" and "Night: Cars".
fn alike_after(k: &str, a: &str, b: &str) -> Option<bool> {
    let rest = |t: &str| {
        let mut head = 0;
        own_words(t).into_iter().filter(|w| (head >= k.len()) || { head += w.len(); false }).collect::<Vec<_>>()
    };
    let (x, y, m, n) = (rest(a), rest(b), plain(a), plain(b));
    if m == n {
        return Some(true);
    }
    if x.is_empty() || y.is_empty() {
        return None;
    }
    let both = x.iter().filter(|w| w.chars().count() >= 4 && y.contains(w)).collect::<HashSet<_>>().len();
    Some(m.contains(&n) || n.contains(&m) || both >= 2)
}

/// Whether two titles, or a title and a repository's name, can mean the same mod.
fn like(a: &str, b: &str) -> bool {
    let (x, y) = (key(a), key(b));
    let near = !x.is_empty() && !y.is_empty() && (x == y || x.len().min(y.len()) >= 4 && (x.contains(&y) || y.contains(&x)));
    let common = ["vice", "city", "leonida", "grand", "theft", "auto", "story", "mode", "with", "your", "from", "real", "more", "menu", "vise", "vicehook", "mods", "gta6", "gtavi", "plugin", "script"];
    let long = |t: &str| t.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 4 && !common.contains(w)).map(String::from).collect::<HashSet<_>>();
    near || long(a).intersection(&long(b)).count() >= 2
}

/// Whether two names can be the same person. Some sites give none, or only "github".
fn person(a: &str, b: &str) -> bool {
    let (a, b) = (plain(a), plain(b));
    let none = |x: &str| x.is_empty() || x == "github";
    // A name of one or two letters is in many others.
    let within = |x: &str, y: &str| y.chars().count() >= 3 && x.contains(y);
    none(&a) || none(&b) || a == b || within(&a, &b) || within(&b, &a) || a.chars().zip(b.chars()).take_while(|x| x.0 == x.1).count() >= 6
}

/// Whether both name exactly the same author.
fn same_author(a: &Item, b: &Item) -> bool {
    !plain(&a.author).is_empty() && plain(&a.author) == plain(&b.author)
}

/// Whether two mods can be by the same person. A site can name whoever uploaded it, and a repository's owner is the author too.
fn by_one(a: &Item, b: &Item) -> bool {
    let by = |m: &Item, o: &Item| o.repo.split_once('/').is_some_and(|x| !m.author.is_empty() && person(&m.author, x.0));
    person(&a.author, &b.author) || by(a, b) || by(b, a)
}

/// Whether two mods with the same title `k` are one: by the same author, or with a title too long to be chance.
fn alike(k: &str, a: &Item, b: &Item) -> bool {
    let n = k.chars().count();
    !made_for(&a.name, &b.name) && (n >= 4 && (by_one(a, b) || n >= 12) || n >= 2 && same_author(a, b))
}

/// Whether two repositories can be one: its owner took a new name, or keeps it in two places.
fn moved(a: &Item, b: &Item) -> bool {
    let name = |m: &Item| m.repo.to_lowercase().split_once('/').map(|x| (x.0.to_string(), x.1.to_string()));
    name(a).zip(name(b)).is_some_and(|(x, y)| x.1 == y.1 && (person(&x.0, &y.0) || same_author(a, b)))
}

/// Which mods of one site may call the repository that their page links their home. Others link what their mod needs, or a
/// repository with several mods, where the newest release may be any of them.
fn at_home<'a>(list: &'a [Item], known: &HashMap<String, &str>, shared: &HashSet<String>) -> HashSet<&'a str> {
    let loader = |title: &str| ["loader", "hook", "framework", "sdk"].iter().any(|w| title.to_lowercase().contains(w));
    let mut by: HashMap<String, Vec<&Item>> = HashMap::new();
    for m in list.iter().filter(|m| m.home() && !shared.contains(&m.home_id())) {
        let (owner, name) = m.repo.split_once('/').unwrap_or_default();
        // "gta6-mods" does not say which mod it is, so it can hold several of its owner's.
        let by_owner = person(owner, &m.author) && !["", "vise", "vicehook"].contains(&&*key(name));
        let fits = match known.get(&m.home_id()) {
            // An author's page can link their loader, which the mod only needs.
            Some(title) if by_owner => like(name, &m.name) || like(title, &m.name) || !loader(title),
            // Somebody else's can link the mod that theirs is made for.
            Some(title) => (like(name, &m.name) || like(title, &m.name)) && !made_for(title, &m.name),
            // The site's own file, which was scanned, counts more than a repository that nobody else knows.
            None => (like(name, &m.name) && !made_for(name, &m.name) || by_owner) && !m.held.iter().any(Held::usable),
        };
        if fits {
            by.entry(m.home_id()).or_default().push(m);
        }
    }
    let two = |a: &Item, b: &Item| keys(&a.name).iter().any(|k| keys(&b.name).contains(k) && alike_after(k, &a.name, &b.name) == Some(false));
    let one = |v: &Vec<&'a Item>| v.iter().all(|m| (like(&v[0].name, &m.name) || like(m.repo.split('/').next_back().unwrap(), &m.name)) && !v.iter().any(|o| two(o, m)));
    by.into_values().filter(one).flatten().map(|m| m.id.as_str()).collect()
}

/// One entry per mod. Repositories decide; without one, an equal title by an equal author does, or an equal title too long
/// to be chance.
pub fn merge(lists: &HashMap<Src, Vec<Item>>) -> Vec<Item> {
    let sites = || Src::ALL.into_iter().filter_map(|s| Some((s, lists.get(&s)?)));
    let homes = || sites().filter(|x| x.0.lists_homes()).flat_map(|x| x.1);
    let mut known: HashMap<String, &str> = HashMap::from([(VISE.to_string(), "VISE")]);
    for m in homes().filter(|m| !m.repo.is_empty()) {
        known.entry(m.home_id()).or_insert(&m.name);
    }
    // aVIary knows which file of a repository with several mods is which. A link to such a one says little.
    let several = homes().filter(|m| m.repo.is_empty()).filter_map(|m| home_of(&m.card.as_ref()?.url));
    let shared: HashSet<String> = several.map(|(forge, repo)| format!("{forge}:{}", repo.to_lowercase())).collect();

    let mut all: Vec<(Src, bool, Item)> = vec![];
    for (src, list) in sites() {
        let at_home = if src.lists_homes() { HashSet::new() } else { at_home(list, &known, &shared) };
        for m in list {
            let mut m = m.clone();
            let home = src.lists_homes() || at_home.contains(m.id.as_str());
            if !home {
                (m.repo, m.forge) = Default::default();
            } else if !src.lists_homes() {
                m.id = m.home_id();
                m.also.push(m.id.clone());
            }
            all.push((src, home, m));
        }
    }
    // A page without a repository finds its mod by the title, so everything that has one comes before.
    all.sort_by_key(|x| !x.1);
    // Titles that a site uses for several mods of one author, so that only the rest of the title says which one it is.
    let mut series: HashSet<(String, String)> = HashSet::new();
    for (_, list) in sites() {
        let mut by: HashMap<(String, String), Vec<&str>> = HashMap::new();
        for m in list {
            for k in keys(&m.name).into_iter().filter(|k| !k.is_empty()) {
                let at = (k, plain(&m.author));
                let all = by.entry(at.clone()).or_default();
                if all.iter().any(|o| alike_after(&at.0, o, &m.name) == Some(false)) {
                    series.insert(at);
                }
                all.push(&m.name);
            }
        }
    }

    let mut out: Vec<Item> = vec![];
    // Where a mod is in `out`, by its ids and by the titles that sites give it, and those titles in full.
    let (mut ids, mut names, mut called): (HashMap<String, usize>, HashMap<String, Vec<usize>>, Vec<Vec<String>>) = Default::default();
    for (src, _, m) in all {
        // The address of a page has the title that it began with. A repository's name is a title too, and the only one that
        // stays when it moves to another place.
        let slug = m.also.iter().find_map(|id| ["io:", "fr:", "vm:"].iter().find_map(|s| id.strip_prefix(s))).map(|s| s.replace('-', " "));
        let says: Vec<String> = [Some(m.name.clone()), slug, m.repo.split_once('/').map(|x| x.1.to_string())].into_iter().flatten().collect();
        let titles: Vec<(String, &String)> = says.iter().flat_map(|t| keys(t).into_iter().map(move |k| (k, t))).filter(|x| !x.0.is_empty()).collect();
        let full = plain(&m.name);
        let named = |i: usize| called[i].iter().any(|c| plain(c) == full);
        let part = |k: &str, x: &Item| series.contains(&(k.to_string(), plain(&x.author)));
        let fits = |k: &str, title: &str, i: usize| {
            let (o, here) = (&out[i], out[i].from.iter().any(|f| f.0 == src));
            let apart = if o.repo.is_empty() || m.repo.is_empty() {
                // Two pages of one site are two mods, unless both say the same. So are a reviewed mod and a repository that
                // only has a similar name and owner.
                here && !(named(i) && same_author(o, &m)) || src == Src::GitHub && o.reviewed() && !same_author(o, &m)
            } else {
                // Two repositories are two mods, whatever they are called. Only a reviewed list is believed when it names
                // another one than the rest, because everybody can use a similar name.
                here || !moved(o, &m) || !o.reviewed() || !o.home() && src == Src::GitHub
            };
            !apart && alike(k, o, &m) && (!part(k, o) && !part(k, &m) || called[i].iter().any(|c| alike_after(k, c, title) == Some(true)))
        };
        // Of several that fit, the best is it. Where two are as good, or all are by others, nobody can tell.
        let score = |i: usize| {
            let by = by_one(&out[i], &m);
            (same_author(&out[i], &m), by, by && named(i))
        };
        let by_name = || titles.iter().find_map(|(k, title)| {
            let fit: Vec<usize> = names.get(k)?.iter().copied().filter(|i| fits(k, title, *i)).collect();
            let best = fit.iter().map(|i| score(*i)).max()?;
            let mut top = fit.into_iter().filter(|i| score(*i) == best);
            top.next().filter(|_| best == (true, true, true) || top.next().is_none())
        });
        let i = m.also.iter().find_map(|id| ids.get(id).copied()).or_else(by_name).unwrap_or(out.len());
        ids.extend(m.also.iter().map(|id| (id.clone(), i)));
        for (k, _) in titles {
            let all = names.entry(k).or_default();
            if !all.contains(&i) {
                all.push(i);
            }
        }
        if i < out.len() {
            called[i].push(m.name.clone());
            join(&mut out[i], m);
        } else {
            called.push(vec![m.name.clone()]);
            out.push(m);
        }
    }
    out
}

/// Adds what another site says about the same mod.
fn join(o: &mut Item, mut m: Item) {
    let rank = |x: &Item| x.from.first().map(|f| Src::ALL.iter().position(|s| *s == f.0));
    if rank(&m) < rank(o) {
        std::mem::swap(o, &mut m);
    }
    if o.card.is_none() && (o.repo.is_empty() && !m.repo.is_empty() || !o.home() && m.home()) {
        (o.id, o.repo, o.forge) = (m.id, m.repo, m.forge);
    }
    // When a repository was made says little about when its mod came out, so another site's date counts more.
    let hub = |x: &Item| x.from.iter().all(|f| f.0 == Src::GitHub);
    let sooner = m.added < o.added && m.from.iter().any(|f| f.0 != Src::GitHub);
    if !m.added.is_empty() && (o.added.is_empty() || hub(o) || sooner) {
        o.added = m.added;
    }
    for (mine, other) in [(&mut o.summary, m.summary), (&mut o.image, m.image), (&mut o.author, m.author), (&mut o.tag, m.tag)] {
        if mine.is_empty() {
            *mine = other;
        }
    }
    if o.how.is_empty() {
        (o.how, o.keys) = (m.how, m.keys);
    }
    for n in m.needs {
        if !o.needs.contains(&n) {
            o.needs.push(n);
        }
    }
    o.stars = o.stars.max(m.stars);
    o.likes = o.likes.max(m.likes);
    o.downloads = o.downloads.max(m.downloads);
    if m.updated > o.updated {
        o.updated = m.updated;
    }
    for (b, ok) in m.works {
        o.works.entry(b).or_insert(ok);
    }
    for id in m.also {
        if !o.also.contains(&id) {
            o.also.push(id);
        }
    }
    o.held.extend(m.held);
    for f in m.from {
        if !o.from.iter().any(|x| x.0 == f.0) {
            o.from.push(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::page;

    /// A mod as one site lists it. `repo` is its home, or what its page links.
    fn item(src: Src, id: &str, name: &str, author: &str, repo: &str) -> Item {
        let page = format!("https://{src:?}.site/{id}");
        let forge = if repo.is_empty() { "" } else { "github" };
        Item { id: id.into(), also: vec![id.into()], name: name.into(), author: author.into(), forge: forge.into(), repo: repo.into(), from: vec![(src, page.clone(), String::new())], page, ..Default::default() }
    }
    fn all(lists: Vec<(Src, Vec<Item>)>) -> Vec<Item> {
        merge(&lists.into_iter().collect())
    }

    #[test]
    fn our_trainer_is_always_listed_and_says_how_to_use_it() {
        let found = item(Src::GitHub, "github:blackpaw21/flamingo", "Flamingo", "BlackPaw21", "BlackPaw21/Flamingo");
        for all in [with_ours(vec![]), with_ours(vec![Item { stars: 7, ..found.clone() }])] {
            assert_eq!((all.len(), all[0].kind.as_str(), all[0].keys().len()), (1, "Menus", 3));
            assert!(all[0].summary.contains("story mode only") && all[0].how().contains("F12") && all[0].direct() && refused(&all[0]).is_none());
        }
        // Another site may list it too, and that entry comes first.
        let ours = finish(Src::GitHub, vec![], &HashSet::new());
        let l = all(vec![(Src::PortWatch, vec![found]), (Src::GitHub, ours)]);
        assert!(l.len() == 1 && l[0].how().contains("F12") && !l[0].summary.is_empty());
    }

    #[test]
    fn the_same_mod_is_shown_once() {
        let l = all(vec![
            (Src::PortWatch, vec![item(Src::PortWatch, "github:a/x3gps", "x3GPS", "Alexr03", "a/x3gps"), item(Src::PortWatch, "github:b/speed", "Speedometer", "bob", "b/speed")]),
            (Src::Fr, vec![item(Src::Fr, "fr:x3gps", "x3GPS v0.3.2 \u{2013} GPS for GTA 6", "Alexr03", ""), item(Src::Fr, "fr:speed", "Speedometer", "carla", "")]),
            (Src::GitHub, vec![item(Src::GitHub, "github:c/speed", "Speedometer", "cleo", "c/speed")]),
        ]);
        assert_eq!(l.iter().find(|m| m.id == "github:a/x3gps").unwrap().from.len(), 2);
        // Another author's equal title, and another repository, are other mods.
        assert_eq!(l.iter().filter(|m| m.name == "Speedometer").count(), 3);
        // One or two letters are in many names. More of them say something.
        assert!(!person("carla", "c") && person("c", "C") && person("KaiDev", "kai") && person("", "kai") && person("robin00795", "robin00"));
    }

    /// Whatever the sites call it: a mod is where its repository is. Lists by name alone showed 577 repositories several times.
    #[test]
    fn one_repository_is_one_mod() {
        let l = all(vec![
            (Src::PortWatch, vec![item(Src::PortWatch, "github:kai/tide", "High Tide", "kai", "kai/tide")]),
            (Src::GitHub, vec![item(Src::GitHub, "github:kai/tide", "tide", "kai", "Kai/Tide")]),
            (Src::Io, vec![item(Src::Io, "io:high-tide", "High Tide: Better Waves", "Kai88", "kai/tide")]),
            (Src::Vice, vec![item(Src::Vice, "vm:tide-6", "Tide 6 by Kai", "somebody", "kai/tide")]),
            (Src::Liberty, vec![item(Src::Liberty, "lc:7", "High Tide 1.2", "Kai", "")]),
        ]);
        assert_eq!((l.len(), l[0].id.as_str(), l[0].from.len()), (1, "github:kai/tide", 5), "{l:?}");
        // Whoever installed it from any of these sites still has it.
        assert!(["github:kai/tide", "io:high-tide", "vm:tide-6", "lc:7"].iter().all(|id| l[0].is(id)) && !l[0].is("lc:8"));
    }

    /// A page links many repositories. Three mods would have fetched VISE instead of themselves.
    #[test]
    fn a_link_is_not_always_the_home() {
        let fr = |id: &str, name: &str, repo: &str| item(Src::Fr, id, name, "ana", repo);
        let l = all(vec![
            (Src::Aviary, vec![Item { card: Some(Card { url: "https://github.com/max/pack/releases/download/v1/a.zip".into(), ..Default::default() }), ..item(Src::Aviary, "aviary:lamp", "Lamp", "max", "") }]),
            (Src::GitHub, vec![item(Src::GitHub, "github:letilav0/vise", "VISE", "letilav0", "letilav0/VISE")]),
            (Src::Fr, vec![
                // What it needs.
                fr("fr:boost", "Car Boost", "letilav0/VISE"),
                // One repository with several mods.
                fr("fr:red", "Red Paint", "ana/things"), fr("fr:blue", "Blue Smoke", "ana/things"),
                // Several, as aVIary knows.
                fr("fr:door", "Pack Door", "max/pack"),
                // Its own.
                fr("fr:rain", "Heavy Rain", "ana/heavy-rain"),
                // One whose name does not say which of ana's mods it is, and ana's loader.
                fr("fr:dash", "Simple Dash", "ana/gta6-vise-mods"), fr("fr:shirt", "Party Shirt", "ana/rpf-loader"),
            ]),
            (Src::PortWatch, vec![item(Src::PortWatch, "github:ana/rpf-loader", "RPF loader", "ana", "ana/rpf-loader")]),
        ]);
        let of = |id: &str| l.iter().find(|m| m.is(id)).unwrap();
        for id in ["fr:boost", "fr:red", "fr:blue", "fr:door", "fr:dash", "fr:shirt"] {
            assert!(of(id).id == id && of(id).repo.is_empty() && !of(id).direct(), "{:?}", of(id));
        }
        assert_eq!((of("fr:rain").id.as_str(), of("fr:rain").direct()), ("github:ana/heavy-rain", true));
        assert_eq!(l.len(), 10);
    }

    /// The five mods that still showed twice on the real sites, and what must stay apart.
    #[test]
    fn titles_are_written_in_many_ways() {
        let count = |a: (Src, &str, &str, &str), b: (Src, &str, &str, &str)| {
            let one = |x: (Src, &str, &str, &str), id: &str| item(x.0, id, x.1, x.2, x.3);
            let lists = if a.0 == b.0 { vec![(a.0, vec![one(a, "x:1"), one(b, "x:2")])] } else { vec![(a.0, vec![one(a, "x:1")]), (b.0, vec![one(b, "x:2")])] };
            all(lists).len()
        };
        use Src::{Fr, GitHub, Io, Liberty, PortWatch, Vice};
        assert_eq!(count((Fr, "The Y Hotel \u{2013} Chapter 4", "jack", ""), (Liberty, "The Y Hotel - Chapter 4", "jack", "")), 1, "a dash and a hyphen");
        assert_eq!(count((PortWatch, "KeepMyHUD", "neo", "neo/keepmyhud"), (Liberty, "KeepMyHUD v1.2.0 - HUD that stays", "neo", "")), 1, "a few words more");
        assert_eq!(count((Vice, "SilkPath \u{2014} Phone shop", "Vadim", ""), (Vice, "SilkPath \u{2014} Phone shop", "Vadim", "")), 1, "one site lists it twice");
        assert_eq!(count((GitHub, "WorldSmith", "Smith", "smith/WorldSmithTrainer"), (PortWatch, "World trainer six", "SmithVI", "smithvi/worldsmithtrainer")), 1, "it moved and has another title");
        assert_eq!(count((Fr, "V Cars (pack 1)", "lazer", ""), (Fr, "V Cars (pack 2)", "lazer", "")), 2, "two packs on one site");
        assert_eq!(count((PortWatch, "Weather & Seasons", "kai", "kai/weather"), (Liberty, "Weather & Seasons - crash fix", "kai", "")), 2, "a fix for a mod");
        assert_eq!(count((Io, "Steady Time", "dy", ""), (Fr, "Steady Time", "buffalo", "")), 2, "a short title by somebody else");
        // Several authors have a mod of this name. Only the author's name says whose page this is.
        let radio = |who: &str| {
            let l = all(vec![
                (Src::PortWatch, vec![item(PortWatch, "github:cake/radio", "Spotify Radio", "cake", "cake/radio"), item(PortWatch, "github:lajla/spotify", "GTA 6 Spotify Radio", "lajla", "lajla/spotify")]),
                (Src::Fr, vec![item(Fr, "fr:radio", "Spotify Radio", who, "")]),
            ]);
            l.iter().find(|m| m.is("fr:radio")).unwrap().id.clone()
        };
        assert_eq!((radio("lajla"), radio("cake"), radio("somebody")), ("github:lajla/spotify".into(), "github:cake/radio".into(), "fr:radio".into()));
        // A site further down may be the only one that knows the repository. The words are from the first one all the same.
        let l = all(vec![(Src::Io, vec![item(Io, "io:hunt", "Bounty Hunters: Red", "Vadim", "")]), (Src::Vice, vec![item(Vice, "vm:hunt", "gta6-bounty-hunters", "vadim", "vadim/bounty-hunters")])]);
        assert_eq!((l.len(), &*l[0].id, &*l[0].name, l[0].from[0].0), (1, "github:vadim/bounty-hunters", "Bounty Hunters: Red", Io));
    }

    #[test]
    fn a_repository_that_moved_is_one_mod() {
        let two = |a: &str, owner: &str| all(vec![(Src::PortWatch, vec![item(Src::PortWatch, "github:tomas/night-taxi", "Night Taxi", "tomas", "tomas/night-taxi")]), (Src::GitHub, vec![item(Src::GitHub, "github:new", "night taxi", a, owner)])]).len();
        assert_eq!((two("tomas", "tomas-dev/night-taxi"), two("tomas", "studio/night-taxi")), (1, 1), "the owner took a new name");
        assert_eq!((two("someone", "someone/night-taxi"), two("tomas", "tomas/taxi-two")), (2, 2), "another author, or another repository");
    }

    /// Anybody can give a repository the name of another one's mod.
    #[test]
    fn a_similar_name_takes_nobodys_place() {
        use Src::Vice;
        let hub = |id: &str, repo: &str| (Src::GitHub, vec![item(Src::GitHub, id, "nitro boost", repo.split('/').next().unwrap(), repo)]);
        // The reviewed one has no repository, or has one that stays its home.
        let l = all(vec![(Src::Aviary, vec![item(Src::Aviary, "aviary:nitro", "Nitro Boost", "NightOwlMods", "")]), hub("github:x", "NightOwlModz/nitro-boost")]);
        assert!(l.iter().any(|m| m.is("aviary:nitro") && m.repo.is_empty()), "{l:?}");
        let l = all(vec![(Src::PortWatch, vec![item(Src::PortWatch, "github:nightowlmods/nitro-boost", "Nitro Boost", "NightOwlMods", "NightOwlMods/nitro-boost")]), hub("github:x", "NightOwlModz/nitro-boost")]);
        assert!(l.iter().filter(|m| m.is("github:nightowlmods/nitro-boost")).all(|m| m.repo == "NightOwlMods/nitro-boost"));
        // Nobody reviewed either of them, so they are two.
        let l = all(vec![(Src::Vice, vec![item(Vice, "vm:nitro", "Nitro Boost", "NightOwlMods", "NightOwlMods/nitro-boost")]), hub("github:x", "NightOwlModz/nitro-boost")]);
        assert_eq!(l.len(), 2);
    }

    #[test]
    fn one_title_can_mean_several_mods() {
        use Src::{Fr, Io, Vice};
        let by = |src: Src, id: &str, name: &str| item(src, id, name, "ned", "");
        let sites = |l: Vec<Item>| { let mut v: Vec<Vec<String>> = l.into_iter().map(|m| m.also).collect(); v.iter_mut().for_each(|x| x.sort()); v.sort(); v };
        // Two parts of a series share the beginning of their title, and the rest says which is which.
        let l = all(vec![
            (Src::Io, vec![by(Io, "io:a", "Night: Weather"), by(Io, "io:b", "Night: Cars")]),
            (Src::Vice, vec![by(Vice, "vm:c", "Night - Cars"), by(Vice, "vm:d", "Night (Weather)"), by(Vice, "vm:e", "Night")]),
        ]);
        assert_eq!(sites(l), [vec!["io:a", "vm:d"], vec!["io:b", "vm:c"], vec!["vm:e"]]);
        // A translation is another mod than the one it was made for.
        let l = all(vec![(Src::Io, vec![by(Io, "io:a", "Speedo")]), (Src::Vice, vec![by(Vice, "vm:b", "Speedo - French translation")])]);
        assert_eq!(l.len(), 2);
        // A new title does not change the address of a page, and "and" is no part of a title.
        let l = all(vec![(Src::Fr, vec![by(Fr, "fr:leonida-first-person", "First Person 2.0, now with a wheel")]), (Src::Vice, vec![by(Vice, "vm:x", "Leonida First Person")])]);
        assert_eq!(l.len(), 1);
        let l = all(vec![(Src::Io, vec![by(Io, "io:a", "Cars and Boats")]), (Src::Vice, vec![by(Vice, "vm:b", "Cars & Boats")])]);
        assert_eq!(l.len(), 1);
    }

    #[test]
    fn a_file_is_called_like_its_mod() {
        for (file, name) in [("NightTaxi_v1.2.zip", "Night Taxi"), ("AC130Gunship-1.2.0.zip", "AC-130 Gunship"), ("gta6-more-outfits.7z", "More Outfits: Winter"), ("hud.dll", "HUD")] {
            assert!(named_like(file, name), "{file}");
        }
        for (file, name) in [("photos.zip", "Night Taxi"), ("1.0.zip", "Night Taxi"), ("mod.zip", "HUD"), ("release.zip", "")] {
            assert!(!named_like(file, name), "{file}");
        }
    }

    #[test]
    fn a_reviewed_mod_keeps_its_own_file() {
        let card = Card { id: "nitro".into(), version: "1.0".into(), ..Default::default() };
        let own = Held { page: "https://vicemods.net/mods/nitro".into(), version: "9.0".into(), file: Asset { url: "https://vicemods.net/x".into(), ..Default::default() }, scan: Some((0, 68)), ..Default::default() };
        let l = all(vec![
            (Src::Aviary, vec![Item { card: Some(card), tag: "1.0".into(), ..item(Src::Aviary, "aviary:nitro", "Nitro Boost", "ann", "") }]),
            (Src::Vice, vec![Item { held: vec![own], tag: "9.0".into(), ..item(Src::Vice, "vm:nitro", "Nitro Boost", "ann", "") }]),
        ]);
        assert_eq!((l.len(), l[0].id.as_str(), l[0].tag.as_str()), (1, "aviary:nitro", "1.0"));
        assert!(crate::flow::held(&l[0], None).is_none());
    }

    /// What Mangrove takes from the page of each site.
    #[test]
    fn reads_the_sites() {
        let sha = "ab".repeat(32);
        let url = "https://gta6-mods.io/mods/night-taxi";
        let m = io_page(&page::io("night-taxi", "Night &amp; Taxi", "Tom", "1.2", "tom/taxi", true, &[("vise", "VISE"), ("..", "A menu")]), url).unwrap();
        assert_eq!((&*m.name, &*m.author, &*m.tag, &*m.forge, &*m.repo, &*m.added), ("Night & Taxi", "Tom", "1.2", "github", "tom/taxi", "2026-12-01"));
        assert_eq!(m.needs, [("io:vise".into(), "VISE".into()), (String::new(), "A menu".into())]);
        // Only the words that the site uses for a clean file count, and only a browser may fetch it.
        assert_eq!((m.held[0].scanned(), &*m.held[0].version, m.held[0].usable()), (("the file was scanned for viruses and verified".into(), false), "1.2", false));
        let odd = page::io("glow", "Soft Glow", "Mia", "1.0", "", true, &[]).replace("Scanned and hash-verified", "Scanned, 2 threats found");
        assert!(io_page(&odd, "https://gta6-mods.io/mods/glow").unwrap().held[0].scanned().1);
        // Authors also link their other mods. The one that is called like this mod is its home.
        let links = |own: &str| page::io("night-taxi", "Night Taxi", "Tom", "1", "", true, &[]) + &format!(r#"About this mod</h2><a href="https://github.com/tom/manager">1</a> <a href="{own}">2</a><section"#);
        assert_eq!(["https://github.com/tom/Night-Taxi/issues", "https://x.y/z"].map(|l| io_page(&links(l), url).unwrap().repo), ["tom/Night-Taxi", "tom/manager"]);
        assert!(io_page(&page::io("s", "My save game", "Tom", "1", "", true, &[]), url).unwrap().name.is_empty());

        let m = fr_page(&page::fr("0.9.0", "https://github.com/dy/Ryde"));
        assert_eq!((&*m.tag, &*m.repo), ("0.9.0", "dy/Ryde"));
        assert_eq!(fr_page(&page::fr("", "https://www.patreon.com/x")), Item::default());

        let l = vice(&(page::vice_card("tide", "High Tide &#8211; Waves", "kai", "Sound") + &page::vice_card("../x", "Odd", "kai", "Sound")));
        assert_eq!(l.len(), 1);
        assert_eq!((&*l[0].id, &*l[0].name, &*l[0].author, &*l[0].kind, l[0].downloads), ("vm:tide", "High Tide \u{2013} Waves", "kai", "Audio", 1204));
        assert_eq!((&*l[0].added, &*l[0].image, &*l[0].summary), ("2026-12-01", "https://vicemods.net/storage/tide.jpg", "All about High Tide \u{2013} Waves"));
        let url = "https://vicemods.net/mods/tide";
        let read = |home: &str, scan: &str| vice_page(&page::vice("tide", "High Tide", "kai", "v2.0", home, Some(("tide.zip", &sha)), scan, &[("https://vicemods.net/leaving?to=https%3A%2F%2Fgithub.com%2Fvi%2Fviper%2Freleases", "VIper"), ("https://vicemods.net/mods/base", "Base")]), url).unwrap();
        let m = read("https://git.gtahub.st/kai/Tide", "Clean (0/68)");
        assert_eq!((&*m.tag, &*m.forge, &*m.repo), ("v2.0", "gtahub", "kai/Tide"));
        assert_eq!(m.needs, [("github:vi/viper".into(), "VIper".into()), ("vm:base".into(), "Base".into())]);
        assert_eq!((&*m.held[0].file.name, m.held[0].file.sha.as_ref(), m.held[0].scan, &*m.held[0].news), ("tide.zip", Some(&sha), Some((0, 68)), "New in v2.0"));
        // A virus result is shown as it is, and what nobody scanned stays on its page.
        for (scan, share, usable, bad) in [("Clean (0/68)", Some((0, 68)), true, false), ("1/68 engines flagged", Some((1, 68)), true, true), ("Not scanned", None, false, true)] {
            let h = &read("", scan).held[0];
            assert_eq!((h.scan, h.usable(), h.scanned().1), (share, usable, bad), "{scan}");
        }
        assert!(vice_page(&page::vice("tide", "High Tide", "kai", "2.0", "", None, "", &[]), url).unwrap().held.is_empty(), "the file is on another site");
        // The site gets new looks: only what it writes for programs is left. Its files are then fetched on its page.
        let bare = |t: String| t.replace("class=\"", "class=\"new-");
        let l = vice(&bare(page::vice_card("tide", "High Tide", "", "Sound")));
        let m = vice_page(&bare(page::vice("tide", "High Tide", "kai", "2.0", "https://github.com/kai/tide", Some(("tide.zip", &sha)), "Clean (0/68)", &[])), url).unwrap();
        let m = l[0].clone().with(&m);
        assert_eq!((&*m.id, &*m.name, &*m.author, &*m.tag, &*m.repo, m.held.len()), ("vm:tide", "High Tide", "kai", "2.0", "kai/tide", 0));

        let mut l = liberty(&(page::liberty_row(11, "New Pier", "Lou", "Uploaded", "31 December 2026") + &page::liberty_row(10, "Old Pier", "Lou", "Updated", "30 December 2026") + &page::liberty_row(9, "First Pier", "Lou", "Uploaded", "2 October 2026")));
        assert_eq!((&*l[0].id, &*l[0].author, &*l[0].added, l[0].downloads, &*l[0].summary), ("lc:11", "Lou", "2026-12-31", 6100, "All about New Pier"));
        assert_eq!((&*l[1].added, &*l[1].updated), ("", "2026-12-30"));
        dated(&mut l);
        assert_eq!(l[1].added, "2026-10-02", "its number says that it came between the two others");
        let m = liberty_page(&page::liberty("Old Pier", "Lou", "0.8", "old-pier_17.zip", &sha), &l[1].page).unwrap();
        assert_eq!((&*m.tag, &*m.summary), ("0.8", "All about Old Pier, and more."));
        assert_eq!((&*m.held[0].file.name, m.held[0].file.sha.as_ref(), m.held[0].usable()), ("old-pier_17.zip", Some(&sha), false), "only a browser gets it");
        assert_eq!(l.remove(1).with(&m).name, "Old Pier");
    }

    /// New mods show up, old ones stay, and what is gone goes, without reading a whole site each time.
    #[test]
    fn a_long_list_is_read_as_far_as_it_is_new() {
        let m = |n: usize, at: &str| Item { id: format!("lc:{n}"), updated: at.into(), ..Default::default() };
        // The site shows ten a page, the newest first.
        let look = |saved: &mut Saved, site: &[Item], bad: usize| {
            let mut asked = vec![];
            let r = paged(Src::Liberty, saved, &mut |_| (), &mut |n| {
                asked.push(n);
                if n == bad { return Err("x answered 500".into()) }
                let found: Vec<Item> = site.chunks(10).nth(n - 1).ok_or("x answered 404")?.to_vec();
                Ok((found, false))
            });
            (r, asked)
        };
        let ids = |s: &Saved| s.mods.iter().map(|m| m.id[3..].parse::<usize>().unwrap()).collect::<Vec<_>>();
        let mut site: Vec<Item> = (1..=35).rev().map(|n| m(n, "2026-12-01")).collect();
        let mut s = Saved::default();
        assert_eq!(look(&mut s, &site, 0).1, [1, 2, 3, 4, 5, 5], "to the end, and an error is asked about twice");
        assert_eq!(ids(&s), (1..=35).rev().collect::<Vec<_>>());
        // Nothing new: one page is enough.
        assert_eq!(look(&mut s, &site, 0).1, [1]);
        // Two came and an old one changed.
        let changed = Item { updated: "2026-12-30".into(), ..site.remove(30) };
        site.splice(0..0, [m(37, "2026-12-31"), m(36, "2026-12-31"), changed]);
        assert_eq!(look(&mut s, &site, 0).1, [1, 2]);
        assert_eq!((ids(&s).len(), &ids(&s)[..4]), (37, &[37, 36, 5, 35][..]));
        // Once a day everything, so that what was taken down goes. When a page fails, the rest stays.
        site.retain(|m| m.id != "lc:20");
        s.whole = 0;
        assert_eq!((look(&mut s, &site, 3).1, ids(&s).len()), (vec![1, 2, 3, 3], 37));
        assert!(look(&mut s, &site, 0).0.is_ok() && ids(&s).len() == 36 && !ids(&s).contains(&20));
        assert!(look(&mut s, &site, 1).0.is_err() && ids(&s).len() == 36);
        // A site that suddenly shows a handful has a problem. Nothing goes, and the next look reads all of it again.
        let site: Vec<Item> = (1..=60).rev().map(|n| m(n, "2026-12-01")).collect();
        let mut s = Saved::default();
        assert!(look(&mut s, &site, 0).0.is_ok());
        s.whole = 0;
        assert!(look(&mut s, &site[..15], 0).0.is_ok() && (ids(&s).len(), s.whole) == (60, 0));
        assert!(look(&mut s, &site[..45], 0).0.is_ok() && ids(&s).len() == 45 && s.whole > 0);
        // The clock was wrong, and now that day is far ahead.
        s.whole = now() + 90 * DAY;
        assert_eq!(look(&mut s, &site[..45], 0).1, [1, 2, 3, 4, 5, 6, 6], "to the end again");
        assert!(github(br#"{"incomplete_results":true,"items":[]}"#).is_err());
    }

    #[test]
    fn dates_and_numbers() {
        assert_eq!(["1970-01-01", "2026-12-31", "2028-02-29"], [0, 1_798_675_200, 1_835_395_200].map(day)[..]);
        let m = |at: &str| Item { added: at.into(), ..Default::default() };
        let today = 1_798_675_200 + 3600;
        assert!(m("2026-12-31").new(today) && m("2026-12-30T08:00:00").new(today) && !m("2026-12-29T23:59:59").new(today) && !m("").new(today));
        assert_eq!(["12", "1,204", "6.1K", "9K", "2.5M", "", "x"].map(count), [12, 1204, 6100, 9000, 2_500_000, 0, 0]);
        assert_eq!((share("VirusTotal: Clean (0/68)"), share("3/70 engines"), share("Clean"), share("Not scanned")), (Some((0, 68)), Some((3, 70)), Some((0, 0)), None));
        assert_eq!(["31 December 2026", "Dec 1, 2026", "31 2026 May", "today"].map(date), ["2026-12-31", "2026-12-01", "", ""]);
        assert_eq!((key("Speedo: a meter"), key("GTA 6 Speedo Mod v1.2"), key("VISE")), ("speedo".into(), "speedo".into(), "vise".into()));
        assert_eq!(home_of("https://vicemods.net/leaving?to=https%3A%2F%2Fgit.gtahub.st%2Fa%2Fb.git%3Fx"), Some(("gtahub".into(), "a/b".into())));
        assert!(["https://github.com/sponsors/a", "https://github.com/a", "https://evil.com/a/b", "https://github.com/a/..", "http://github.com/a/b"].iter().all(|u| home_of(u).is_none()));
    }

    #[test]
    fn every_mod_gets_its_own_picture() {
        let at = |p: &str| format!("https://raw.githubusercontent.com/o/r/main/{p}");
        let m = |id: &str, name: &str, tag: &str, pics: &[&str]| {
            let url = format!("https://github.com/o/{}/releases/download/{tag}/f.zip", if id == "bags" { "bags" } else { "r" });
            serde_json::json!({"id": id, "name": name, "images": pics.iter().map(|p| at(p)).collect::<Vec<_>>(), "versions": [{"version": "1.0", "asset": {"url": url}}]})
        };
        let docs = ["docs/director.png", "docs/fitment.png"];
        let all = [
            m("bags", "Merge Da Bags", "merge-da-bags-v1.0", &["Frozen Rivals/Frozen_Rivals.png", "Merge%20Da%20Bags/Thumbnail.png"]),
            m("dir", "Director", "v1.0", &docs),
            m("fit", "Fitment", "v1.0", &docs),
            m("mer", "Meridian", "v1.0", &docs),
            m("own", "Speedo", "v1.0", &["a.png", "b.png"]),
        ];
        let l = aviary(serde_json::json!({"mods": all}).to_string().as_bytes()).unwrap();
        let pics: Vec<&str> = l.iter().map(|i| i.image.rsplit('/').next().unwrap()).collect();
        assert_eq!(pics, ["Thumbnail.png", "director.png", "fitment.png", "", "a.png"]);
        // Its releases carry its name, so the repository's next one may be another mod.
        assert_eq!(l[0].id, "aviary:bags");
    }

    /// The sites are not ours. Whatever they answer, the worst may be an empty list.
    #[test]
    fn odd_answers_never_crash() {
        let sha = "ab".repeat(32);
        let good = [
            r#"{"mods":[{"id":"n","name":"N &amp; M","category":["vehicles"],"summary":{"en":"é"},"requires":["vise"],"versions":[{"version":"1.0","install":[{"from":"a/**","to":"{exe}/plugins/"}],"keep_on_update":["{exe}/x"],"asset":{"url":"https://github.com/a/b/releases/x.zip","sha256":"00"}}]}]}"#.into(),
            r#"{"mods":[{"id":"x","name":"X","repo":"a/b","category":"menus","hidden":null,"gh":{"stars":9,"release":{"tag":"v1","at":"2026"}}}]}"#.into(),
            r#"{"items":[{"full_name":"a/gta6","name":"gta6-x","topics":["gta6"],"owner":{"login":"a"},"html_url":"https://x"}]}"#.into(),
            r#"[{"slug":"b","title":{"rendered":"B&#8217;s &#x1F600; &"},"class_list":["vehicul"],"_embedded":{"author":[{"name":"é"}]}}]"#.into(),
            page::io("s", "Né", "I", "1", "i/n", true, &[("a", "é")]) + "About this mod</h2>é https://github.com/i/né.git. <section",
            page::fr("1.0", "https://github.com/a/b"),
            page::vice_card("s", "Né", "I", "Tools"),
            page::vice("s", "Né", "I", "1.0", "https://github.com/i/n", Some(("é.zip", &sha)), "Clean (0/68)", &[("https://vicemods.net/mods/a", "é")]),
            page::liberty_row(7, "Né", "I", "Updated", "31 December 2026"),
            page::liberty("Né", "I", "1.0", "é.zip", &sha),
        ];
        let odd = ["", "&", "&#", "\"", "{", "}", "[", "]", "null", "-1", "99999999999999999999", "é", "😀", "/", "..", "%", "%é", ".git", "<", "v", "*", "**", "\0"];
        let mut seed = 7u64;
        let mut dice = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n.max(1)
        };
        for round in 0..20_000 {
            let mut t: Vec<char> = good[round % good.len()].chars().collect();
            for _ in 0..1 + dice(4) {
                let (a, n) = (dice(t.len()), dice(12));
                let end = (a + n).min(t.len());
                t.splice(a..end, odd[dice(odd.len())].chars());
            }
            let t: String = t.into_iter().collect();
            let b = t.as_bytes();
            let page = |m: Option<Item>| Ok(m.into_iter().map(|m| Item { id: "s".into(), ..m }).collect());
            let mut rows = liberty(&t);
            dated(&mut rows);
            rows.extend(liberty_page(&t, "https://vicemods.net/mods/s"));
            let mut cards = vice(&t);
            cards.extend(vice_page(&t, "https://vicemods.net/mods/s").map(|m| Item::default().with(&m)));
            let all = [aviary(b), portwatch(b), github(b).map(|x| x.0), page(io_page(&t, "https://gta6-mods.io/mods/s")), fr(b).map(|x| [x.0, vec![fr_page(&t)]].concat()), Ok(cards), Ok(rows)];
            let lists: HashMap<Src, Vec<Item>> = Src::ALL.into_iter().zip(all).filter_map(|(s, r)| Some((s, finish(s, r.ok()?, &HashSet::new())))).collect();
            for i in merge(&lists) {
                let _ = (i.direct(), refused(&i), crate::flow::needs(&i, std::slice::from_ref(&i)), crate::flow::page_of(&i, None), crate::core::newer(&i.tag, "1.0"));
                for r in i.card.iter().flat_map(|c| &c.rules) {
                    let _ = crate::plan::by_rules(&[t.clone(), "a/b.asi".into()], std::slice::from_ref(r));
                }
            }
            let _ = (crate::core::clean(&t), crate::plan::guess(&[t.clone(), t.replace('"', "/")], None, &[]), crate::plan::pick(&[&t], &t, &[]));
        }
    }

    #[test]
    fn only_aviarys_own_list_counts() {
        let pair = ed25519_compact::KeyPair::from_seed([7; 32].into());
        assert_eq!(STANDARD.encode(*pair.pk), KEY);
        let sig = STANDARD.encode(*pair.sk.sign(b"list", None));
        assert!(signed(b"list", sig.as_bytes()) && signed(b"list", format!("{sig}\n").as_bytes()));
        assert!(!signed(b"list!", sig.as_bytes()) && !signed(b"list", b"") && !signed(b"list", b"404: Not Found"));
    }

    #[test]
    fn what_the_rules_forbid_is_not_listed() {
        let of = |kind: &str, name: &str| Item { kind: kind.into(), ..item(Src::GitHub, "", name, "", "a/B") };
        let none = HashSet::new();
        assert!(listed(&of("Gameplay", "Night Radio"), &none) && !listed(&of("Gameplay", "Night Radio"), &HashSet::from(["a/b".to_string()])));
        for (kind, name) in [("Multiplayer", "Race"), ("Launchers", "Start"), ("Gameplay", "Nude Beach"), ("Gameplay", "Free GTA+"), ("Gameplay", "")] {
            assert!(!listed(&of(kind, name), &none), "{kind} {name}");
        }
        assert_eq!((&*guess("4 Players Co-op", ""), &*guess("couch coop", "")), ("Multiplayer", "Multiplayer"));
    }

    #[test]
    fn reads_text_and_leaves_out_unlockers() {
        assert_eq!(text("Rock &amp; Roll&#8217;s&nbsp; &unknown; &hellip; &"), "Rock & Roll\u{2019}s &unknown; \u{2026} &");
        assert_eq!(guess("A scary ghost", "Gameplay"), "Gameplay");
        assert!(unlocks_paid(&item(Src::Fr, "", "VI UED VVC Unlocker", "", "")) && !unlocks_paid(&item(Src::Fr, "", "Menu FPS Unlocker", "", "")));
        assert!(unlocks_paid(&item(Src::Fr, "", "Free GTA+", "", "")) && !unlocks_paid(&item(Src::Fr, "", "GTA Plush Toys", "", "")));
    }
}
