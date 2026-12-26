//! The mod list: five public sources read into one, each mod shown once.

use crate::{
    core::{Res, Why, read_json, write_json},
    net::{Net, repo_ok},
    plan::Rule,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_compact::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::Mutex,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
pub enum Src {
    Aviary,
    PortWatch,
    GitHub,
    Io,
    Fr,
}

impl Src {
    /// In the order their words are trusted when sites disagree.
    pub const ALL: [Src; 5] = [Src::Aviary, Src::PortWatch, Src::GitHub, Src::Io, Src::Fr];
    pub fn name(self) -> &'static str {
        match self {
            Src::Aviary => "aVIary",
            Src::PortWatch => "PortWatch",
            Src::GitHub => "GitHub",
            Src::Io => "GTA6-Mods.io",
            Src::Fr => "GTA6-Mods.fr",
        }
    }
}

/// Sites whose rules do not let programs read their list. They open in the browser.
pub const ELSEWHERE: [(&str, &str); 3] =
    [("LibertyCity", "https://libertycity.net/files/gta-6/"), ("ViceMods", "https://vicemods.net/mods"), ("GTAHub", "https://git.gtahub.st/explore/repos")];

pub const KINDS: [&str; 10] = ["Gameplay", "Vehicles", "Characters", "Menus", "Camera", "Graphics", "Audio", "Fixes", "Loaders", "Tools"];

/// What aVIary's reviewers wrote down about a mod.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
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
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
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
    pub from: Vec<(Src, String)>,
    /// By runner: whether reviewers or players say that it works there.
    pub works: BTreeMap<String, bool>,
    pub card: Option<Card>,
    /// What our own mods say about themselves. For reviewed ones the card has it.
    pub how: String,
    pub keys: Vec<String>,
}

impl Default for Src {
    fn default() -> Self {
        Src::GitHub
    }
}

impl Item {
    /// Mods for adults, going by their own words.
    pub fn adult(&self) -> bool {
        let t = format!("{} {}", self.name, self.summary).to_lowercase();
        t.contains("18+") || t.split(|c: char| !c.is_alphanumeric()).any(|w| ["nsfw", "nude", "nudity", "naked", "sex", "sexual", "topless", "porn", "stripper", "ostimgta"].contains(&w))
    }
    pub fn how(&self) -> &str {
        self.card.as_ref().map_or(&self.how, |c| &c.how)
    }
    pub fn keys(&self) -> &[String] {
        self.card.as_ref().map_or(&self.keys, |c| &c.keys)
    }
    /// Whether the files can be fetched from here. The rest open in the browser.
    pub fn direct(&self) -> bool {
        self.card.is_some() || repo_ok(&self.repo) && crate::net::host(&self.forge).is_ok()
    }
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
    for ttl in [7200, 0] {
        let (list, sig) = (net.get(REGISTRY, ttl)?, net.get(&format!("{REGISTRY}.sig"), ttl)?);
        if signed(&list, &sig) {
            net.keep("registry", &list);
            return Ok(list);
        }
    }
    net.kept("registry").ok_or("aVIary's list does not carry aVIary's signature, so it was not used. Try again in a few minutes.".into())
}

/// The blocked repositories, in small letters.
// ponytail: without an answer nothing is blocked by name, the rules in `listed` still hold. Pack a copy if that ever matters.
fn blocked(net: &Net) -> HashSet<String> {
    let v: Value = net.get(BLOCKED, 7200).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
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

pub fn read(src: Src, net: &Net, home: &Path) -> Res<Vec<Item>> {
    let mut v = match src {
        Src::Aviary => aviary(&registry(net)?)?,
        Src::PortWatch => portwatch(&net.get("https://portwatch-vi.xyz/data/mods.json", 7200)?)?,
        Src::GitHub => {
            let mut all = vec![];
            for q in ["topic:gta6-mods", "topic:vicehook", "topic:vise+gta"] {
                all.extend(github(&net.get(&format!("https://api.github.com/search/repositories?q={q}&per_page=100"), 6 * 3600)?)?);
            }
            with_ours(all)
        }
        Src::Io => io(net, home)?,
        Src::Fr => {
            let mut all = vec![];
            for page in 1..=10 {
                let url = format!("https://gta6-mods.fr/wp-json/wp/v2/mods?per_page=100&_embed=author,wp:featuredmedia&_fields=slug,date_gmt,modified_gmt,title,class_list,_links,_embedded&page={page}");
                let one = fr(&net.get(&url, 6 * 3600)?)?;
                let last = one.1 < 100;
                all.extend(one.0);
                if last {
                    break;
                }
            }
            all
        }
    };
    let blocked = blocked(net);
    v.retain(|m| listed(m, &blocked));
    for m in &mut v {
        m.from = vec![(src, m.page.clone())];
    }
    Ok(v)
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
    let repo = |m: &Value| {
        let url = m["versions"][0]["asset"]["url"].as_str()?.strip_prefix("https://github.com/")?;
        let r = url.split('/').take(2).collect::<Vec<_>>().join("/");
        repo_ok(&r).then_some(r)
    };
    let (mut count, mut shown): (HashMap<String, u32>, HashMap<String, u32>) = Default::default();
    for m in all {
        *count.entry(repo(m).unwrap_or_default().to_lowercase()).or_default() += 1;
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
        let own = repo(m).filter(|r| count[&r.to_lowercase()] == 1 && !named).unwrap_or_default();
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
            id: id.clone(),
            url,
            sha,
            size,
        };
        let usable = card.url.starts_with("https://github.com/") && card.sha.len() == 64 && !card.rules.is_empty();
        out.push(Item {
            id: if own.is_empty() { format!("aviary:{id}") } else { format!("github:{}", own.to_lowercase()) },
            name: s(&m["name"]),
            summary: s(&m["summary"]["en"]),
            author: s(&m["author"]),
            kind,
            forge: if own.is_empty() { String::new() } else { "github".into() },
            repo: own,
            tag: card.version.clone(),
            page: format!("https://aviary.at/mods/{id}/"),
            image: picture(&s(&m["name"]), &m["images"], &shown),
            stars: n(&m["stars"]),
            downloads: n(&m["downloads"]),
            updated: s(&new["released"]),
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
            ..Default::default()
        });
    }
    Ok(out)
}

fn github(b: &[u8]) -> Res<Vec<Item>> {
    let v: Value = serde_json::from_slice(b).why("GitHub")?;
    let mut out = vec![];
    for r in list(&v["items"], "GitHub")? {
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
            ..Default::default()
        });
    }
    Ok(out)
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
        if class.contains("sauvegarde") || !slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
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
            name,
            ..Default::default()
        });
    }
    Ok((out, all.len()))
}

#[derive(Serialize, Deserialize, Default)]
struct Kept {
    changed: String,
    item: Option<Item>,
}

/// One public page per mod, read again only when the sitemap says it changed.
fn io(net: &Net, home: &Path) -> Res<Vec<Item>> {
    const PAGES: &str = "https://gta6-mods.io/mods/";
    let map = String::from_utf8_lossy(&net.get("https://gta6-mods.io/hub-sitemap.xml", 6 * 3600)?).into_owned();
    let file = home.join("cache/gta6-mods-io.json");
    let mut old: HashMap<String, Kept> = read_json(&file).unwrap_or_default();
    let mut pages: Vec<(String, String)> = vec![];
    for u in map.split("<url>").skip(1) {
        let tag = |t: &str| u.split_once(&format!("<{t}>")).and_then(|x| x.1.split_once('<')).map(|x| x.0.trim().to_string());
        if let Some(slug) = tag("loc").and_then(|l| l.strip_prefix(PAGES).map(String::from))
            && !slug.is_empty()
            && slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            pages.push((slug, tag("lastmod").unwrap_or_default()));
        }
    }
    // ponytail: the first 600 pages. Raise it when the site outgrows this.
    pages.truncate(600);
    let mut kept: HashMap<String, Kept> = HashMap::new();
    pages.retain(|(slug, changed)| match old.remove(slug).filter(|k| k.changed == *changed) {
        Some(k) => kept.insert(slug.clone(), k).is_some(),
        None => true,
    });
    let (todo, done) = (Mutex::new(pages), Mutex::new(kept));
    // Three at a time is polite to the site and still quick.
    std::thread::scope(|sc| {
        for _ in 0..3 {
            sc.spawn(|| {
                while let Some((slug, changed)) = { let next = todo.lock().unwrap().pop(); next } {
                    let Ok(b) = net.get(&format!("{PAGES}{slug}"), 60) else { continue };
                    let item = io_page(&slug, &String::from_utf8_lossy(&b));
                    done.lock().unwrap().insert(slug, Kept { changed, item });
                }
            });
        }
    });
    let kept = done.into_inner().unwrap();
    write_json(&file, &kept)?;
    Ok(kept.into_values().filter_map(|k| k.item).collect())
}

fn io_page(slug: &str, html: &str) -> Option<Item> {
    let blocks = html.split("application/ld+json").skip(1).filter_map(|p| p.split_once('>')?.1.split_once("</script>"));
    let app = blocks
        .filter_map(|b| serde_json::from_str::<Value>(b.0).ok())
        .find_map(|v| v["@graph"].as_array()?.iter().find(|x| x["@type"] == "SoftwareApplication").cloned())?;
    let name = s(&app["name"]);
    if name.to_lowercase().contains("save game") {
        return None;
    }
    // Only the author's own text. Further down anyone can post a link.
    let own = html.split_once("About this mod</h2>").map_or("", |x| x.1);
    let own = &own[..["<dialog", "<section"].iter().filter_map(|t| own.find(t)).min().unwrap_or(0)];
    let repo = own.split("https://github.com/").skip(1).find_map(|r| {
        let path: String = r.chars().take_while(|c| c.is_ascii_alphanumeric() || "-_./".contains(*c)).collect();
        let r = path.split('/').take(2).collect::<Vec<_>>().join("/");
        let r = r.trim_end_matches('.').trim_end_matches(".git").to_string();
        repo_ok(&r).then_some(r)
    });
    // A link to somebody else's project, such as VISE, is not this mod's home.
    let mine = repo.filter(|r| {
        let (owner, project) = r.split_once('/').unwrap();
        let author = plain(&s(&app["author"]["name"]));
        author.contains(&plain(owner)) || plain(owner).contains(&author) && !author.is_empty() || key(&name).contains(&key(project)) && key(project).len() > 4
    });
    let summary = s(&app["description"]);
    Some(Item {
        id: mine.as_ref().map_or(format!("io:{slug}"), |r| format!("github:{}", r.to_lowercase())),
        kind: guess(&format!("{name} {summary}"), "Gameplay"),
        name,
        summary,
        author: s(&app["author"]["name"]),
        forge: if mine.is_some() { "github".into() } else { String::new() },
        repo: mine.unwrap_or_default(),
        tag: s(&app["softwareVersion"]),
        page: format!("https://gta6-mods.io/mods/{slug}"),
        image: https(&app["image"]),
        updated: s(&app["dateModified"]),
        ..Default::default()
    })
}

fn plain(t: &str) -> String {
    t.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// A title without the words that say nothing about which mod it is.
fn key(name: &str) -> String {
    let noise = ["gta", "gtavi", "gta6", "vi", "6", "mod", "mods", "the", "for", "a", "vise", "vicehook", "asi", "plugin", "script"];
    let head = name.split(['(', '[', '|', '–', '—']).next().unwrap_or(name).to_lowercase();
    let words = head.split(|c: char| !c.is_alphanumeric() && c != '.').filter(|w| !noise.contains(w));
    // Version numbers in titles change with every release.
    words.filter(|w| !(w.contains('.') || w.trim_start_matches('v').chars().all(|c| c.is_ascii_digit()))).collect()
}

/// One entry per mod. Repositories decide; without one, an equal title by an equal author does,
/// or an equal title too long to be chance.
pub fn merge(lists: &HashMap<Src, Vec<Item>>) -> Vec<Item> {
    let mut out: Vec<Item> = vec![];
    let (mut ids, mut names): (HashMap<String, usize>, HashMap<String, Vec<usize>>) = Default::default();
    for m in Src::ALL.iter().filter_map(|s| lists.get(s)).flatten() {
        let k = key(&m.name);
        let alike = |o: &Item| {
            let (a, b) = (plain(&o.author), plain(&m.author));
            let person = a.is_empty() || b.is_empty() || b == "github" || a.contains(&b) || b.contains(&a) || a.chars().zip(b.chars()).take_while(|x| x.0 == x.1).count() >= 6;
            // Two repositories are two mods, whatever they are called.
            (o.repo.is_empty() || m.repo.is_empty()) && k.chars().count() >= 4 && (person || k.chars().count() >= 12)
        };
        let twin = ids.get(&m.id).copied().or_else(|| names.get(&k)?.iter().copied().find(|i| alike(&out[*i])));
        let Some(i) = twin else {
            ids.insert(m.id.clone(), out.len());
            names.entry(k).or_default().push(out.len());
            out.push(m.clone());
            continue;
        };
        let o = &mut out[i];
        if o.repo.is_empty() && !m.repo.is_empty() && o.card.is_none() {
            (o.id, o.repo, o.forge) = (m.id.clone(), m.repo.clone(), m.forge.clone());
        }
        ids.insert(m.id.clone(), i);
        for (mine, other) in [(&mut o.summary, &m.summary), (&mut o.image, &m.image), (&mut o.author, &m.author), (&mut o.tag, &m.tag)] {
            if mine.is_empty() {
                *mine = other.clone();
            }
        }
        if o.how.is_empty() {
            (o.how, o.keys) = (m.how.clone(), m.keys.clone());
        }
        o.stars = o.stars.max(m.stars);
        o.likes = o.likes.max(m.likes);
        o.downloads = o.downloads.max(m.downloads);
        if m.updated > o.updated {
            o.updated = m.updated.clone();
        }
        for (b, ok) in &m.works {
            o.works.entry(b.clone()).or_insert(*ok);
        }
        for f in &m.from {
            if !o.from.iter().any(|x| x.0 == f.0) {
                o.from.push(f.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, name: &str, author: &str, repo: &str, src: Src) -> Item {
        Item { id: id.into(), name: name.into(), author: author.into(), repo: repo.into(), from: vec![(src, String::new())], ..Default::default() }
    }

    #[test]
    fn our_trainer_is_always_listed_and_says_how_to_use_it() {
        let found = Item { forge: "github".into(), ..item("github:blackpaw21/flamingo", "Flamingo", "BlackPaw21", "BlackPaw21/Flamingo", Src::GitHub) };
        for all in [with_ours(vec![]), with_ours(vec![Item { stars: 7, ..found.clone() }])] {
            assert_eq!((all.len(), all[0].kind.as_str(), all[0].keys().len()), (1, "Menus", 3));
            assert!(all[0].summary.contains("story mode only") && all[0].how().contains("F12") && all[0].direct() && refused(&all[0]).is_none());
        }
        // Another site may list it too, and that entry comes first.
        let there = Item { from: vec![(Src::PortWatch, String::new())], ..found };
        let all = merge(&HashMap::from([(Src::PortWatch, vec![there]), (Src::GitHub, with_ours(vec![]))]));
        assert!(all.len() == 1 && all[0].how().contains("F12") && !all[0].summary.is_empty());
    }

    #[test]
    fn the_same_mod_is_shown_once() {
        let mut l = HashMap::new();
        l.insert(Src::PortWatch, vec![item("github:a/x3gps", "x3GPS", "Alexr03", "a/x3gps", Src::PortWatch), item("github:b/speed", "Speedometer", "bob", "b/speed", Src::PortWatch)]);
        l.insert(Src::Fr, vec![item("fr:x3gps", "x3GPS v0.3.2 – GPS for GTA 6", "Alexr03", "", Src::Fr), item("fr:speed", "Speedometer", "carla", "", Src::Fr)]);
        l.insert(Src::GitHub, vec![item("github:c/speed", "Speedometer", "bob", "c/speed", Src::GitHub)]);
        let all = merge(&l);
        assert_eq!(all.iter().find(|m| m.id == "github:a/x3gps").unwrap().from.len(), 2);
        // Another author's equal title, and another repository, are other mods.
        assert_eq!(all.iter().filter(|m| m.name == "Speedometer").count(), 3);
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
        let good = [
            r#"{"mods":[{"id":"n","name":"N &amp; M","category":["vehicles"],"summary":{"en":"é"},"requires":["vise"],"versions":[{"version":"1.0","install":[{"from":"a/**","to":"{exe}/plugins/"}],"keep_on_update":["{exe}/x"],"asset":{"url":"https://github.com/a/b/releases/x.zip","sha256":"00"}}]}]}"#,
            r#"{"mods":[{"id":"x","name":"X","repo":"a/b","category":"menus","hidden":null,"gh":{"stars":9,"release":{"tag":"v1","at":"2026"}}}]}"#,
            r#"{"items":[{"full_name":"a/gta6","name":"gta6-x","topics":["gta6"],"owner":{"login":"a"},"html_url":"https://x"}]}"#,
            r#"[{"slug":"b","title":{"rendered":"B&#8217;s &#x1F600; &"},"class_list":["vehicul"],"_embedded":{"author":[{"name":"é"}]}}]"#,
            r#"<script type="application/ld+json">{"@graph":[{"@type":"SoftwareApplication","name":"Né","author":{"name":"I"}}]}</script>About this mod</h2>é https://github.com/i/né.git. <section"#,
        ];
        let odd = ["", "&", "&#", "\"", "{", "}", "[", "]", "null", "-1", "99999999999999999999", "é", "😀", "/", "..", "%", "%é", ".git", "<", "v", "*", "**", "\0"];
        let mut seed = 7u64;
        let mut dice = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n.max(1)
        };
        for round in 0..20_000 {
            let mut t: Vec<char> = good[round % 5].chars().collect();
            for _ in 0..1 + dice(4) {
                let (a, n) = (dice(t.len()), dice(12));
                let end = (a + n).min(t.len());
                t.splice(a..end, odd[dice(odd.len())].chars());
            }
            let t: String = t.into_iter().collect();
            let b = t.as_bytes();
            let all = [aviary(b), portwatch(b), github(b), fr(b).map(|x| x.0), Ok(io_page("s", &t).into_iter().collect())];
            let lists: HashMap<Src, Vec<Item>> = Src::ALL.into_iter().zip(all).filter_map(|(s, r)| Some((s, r.ok()?))).collect();
            for i in merge(&lists) {
                let _ = (i.direct(), refused(&i), crate::core::newer(&i.tag, "1.0"));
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
        let of = |kind: &str, name: &str| Item { kind: kind.into(), ..item("", name, "", "a/B", Src::GitHub) };
        let none = HashSet::new();
        assert!(listed(&of("Gameplay", "Night Radio"), &none) && !listed(&of("Gameplay", "Night Radio"), &HashSet::from(["a/b".to_string()])));
        for (kind, name) in [("Multiplayer", "Race"), ("Launchers", "Start"), ("Gameplay", "Nude Beach"), ("Gameplay", "Free GTA+"), ("Gameplay", "")] {
            assert!(!listed(&of(kind, name), &none), "{kind} {name}");
        }
        assert_eq!((&*guess("4 Players Co-op", ""), &*guess("couch coop", "")), ("Multiplayer", "Multiplayer"));
    }

    #[test]
    fn reads_text_and_leaves_out_unlockers() {
        assert_eq!(text("Rock &amp; Roll&#8217;s  &unknown; &"), "Rock & Roll\u{2019}s &unknown; &");
        assert_eq!(guess("A scary ghost", "Gameplay"), "Gameplay");
        assert!(unlocks_paid(&item("", "VI UED VVC Unlocker", "", "", Src::Fr)) && !unlocks_paid(&item("", "Menu FPS Unlocker", "", "", Src::Fr)));
        assert!(unlocks_paid(&item("", "Free GTA+", "", "", Src::Fr)) && !unlocks_paid(&item("", "GTA Plush Toys", "", "", Src::Fr)));
    }
}
