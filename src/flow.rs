//! From "install this" to files ready to place, with every check in between.

use crate::{
    cli::item_of,
    core::{self, Core, Mod, Res, State, VISE, Why, newer, walk},
    net::{self, Asset, NO_WINDOW, Net},
    plan,
    sources::{Held, Item, Src, own_page, refused},
};
use std::{
    borrow::Cow,
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, atomic::Ordering::Relaxed},
};

/// Its installer builds gigabytes of patches from the game's own files, so updates are done by hand.
pub const CAR_LOGOS: &str = "github:robin00795/gta6-real-car-logos";

#[derive(Clone, Default)]
pub struct Want {
    pub item: Item,
    /// A file the user brought instead of a download.
    pub local: Option<PathBuf>,
    /// What the mod's page says about that file, when a browser fetched it from there.
    pub from: Option<Held>,
    /// Answers to earlier questions.
    pub file: Option<String>,
    pub folder: Option<String>,
    /// Part of "update all": installs without showing the summary first.
    pub quiet: bool,
    /// Brings back lost files, so the version that is installed will do.
    pub repair: bool,
}

pub struct Ready {
    pub id: String,
    pub m: Mod,
    pub puts: Vec<(PathBuf, String)>,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
    /// Installed mods that have to go first, because they use the same files.
    pub gone: Vec<String>,
    /// What an update changes, in its author's words.
    pub news: String,
    /// The checksum of the download.
    pub sha: String,
    /// Where the file is from, when not from its author.
    pub origin: String,
    /// Whether virus scanners saw it: Defender on this computer, or those of the site that it comes from.
    pub scanned: bool,
    /// VISE's unpacked bundle, which installs itself.
    vise: Option<PathBuf>,
}

#[cfg(test)]
impl Ready {
    pub fn over(old: &str, m: Mod, puts: Vec<(PathBuf, String)>) -> Ready {
        Ready { id: "new".into(), m, puts, notes: vec![], warnings: vec![], gone: vec![old.into()], news: String::new(), sha: String::new(), origin: String::new(), scanned: false, vise: None }
    }
    pub fn vise(m: Mod, bundle: PathBuf) -> Ready {
        Ready { id: VISE.into(), m, puts: vec![], notes: vec![], warnings: vec![], gone: vec![], news: String::new(), sha: String::new(), origin: String::new(), scanned: false, vise: Some(bundle) }
    }
}

pub enum Step {
    Ready(Box<Ready>),
    /// Several files or folders fit and only the user can tell which.
    Ask { folder: bool, options: Vec<String> },
}

/// What everybody reads before an install. `stars` is what the mod has, if a site counts them.
pub fn risk(scanned: bool, stars: Option<u32>) -> String {
    let scan = if scanned { "" } else { " It was not scanned for viruses." };
    let stars = stars.map_or(String::new(), |n| format!(" ({n} so far)"));
    format!("You download and install mods at your own responsibility.{scan} Look at its page first: how many stars it has{stars}, and how good the mod and its author look.")
}

/// The file that a mod site hands out for this mod itself, if that is the one to take. A reviewed file and the author's own
/// repository go first. One site decides, because versions of two sites do not compare: the one that an installed mod came
/// from, else the first that has a file. That also goes for a mod from a repository, which has nothing any more (`settled`).
pub fn held<'a>(it: &'a Item, old: Option<&Mod>) -> Option<&'a Held> {
    if it.card.is_some() || it.home() {
        return None;
    }
    let files = || it.held.iter().filter(|h| h.usable());
    let site = old.filter(|m| m.repo.is_empty()).map_or_else(|| files().next().map(|h| &h.page), |m| Some(&m.page)).and_then(|p| Src::of(p))?;
    files().filter(|h| Src::of(&h.page) == Some(site)).reduce(|a, b| if newer(&b.version, &a.version) { b } else { a })
}

/// The page where only a browser can fetch the mod's file, and what that page says about it. An installed mod stays with
/// the site it came from. Otherwise a page that says what the file must be goes first.
pub fn page_of(it: &Item, old: Option<&Mod>) -> Held {
    let site = old.and_then(|m| Src::of(&m.page));
    let mine = |page: &str| site.is_some() && Src::of(page) == site;
    let said = |f: &(Src, String, String)| Held { page: f.1.clone(), version: f.2.clone(), ..Default::default() };
    let own = it.held.iter().find(|h| mine(&h.page)).cloned().or_else(|| it.from.iter().find(|f| mine(&f.1)).map(said));
    let any = || it.held.first().cloned().or_else(|| it.from.first().map(said));
    own.or_else(any).unwrap_or(Held { page: it.page.clone(), ..Default::default() })
}

/// The repository to take a mod from. An installed mod stays with the one it came from, because anybody can put one of the
/// same name elsewhere. Authors do move, so the one on the list counts when a reviewed list names it and it has something
/// newer, or when the old one is gone.
fn repo_of<'a>(net: &Net, it: &'a Item, old: Option<&'a Mod>) -> (&'a str, &'a str) {
    let listed = (it.forge.as_str(), it.repo.as_str());
    // VISE's own installer runs, so that one only ever comes from its author's repository.
    if it.id == VISE {
        return if VISE == format!("{}:{}", listed.0, listed.1.to_lowercase()) { listed } else { VISE.split_once(':').unwrap() };
    }
    let came = old.filter(|m| it.home() && !m.repo.is_empty()).map(|m| (m.forge.as_str(), m.repo.as_str()));
    let Some(came) = came.filter(|c| c.0 != listed.0 || !c.1.eq_ignore_ascii_case(listed.1)) else { return listed };
    let moved = match net.newest(came.0, came.1) {
        Ok(tag) => it.reviewed() && net.newest(listed.0, listed.1).is_ok_and(|t| newer(&t, &tag)),
        Err(e) => empty(&e),
    };
    if moved { listed } else { came }
}

/// Whether this answer means that there is nothing to install: the repository is gone, or its author never released anything.
fn empty(e: &str) -> bool {
    e.ends_with(" 404") || e.ends_with("has no release")
}

/// The mod without its repository, when that is empty and a site has the file itself.
fn settled<'a>(net: &Net, it: &'a Item, old: Option<&Mod>) -> Cow<'a, Item> {
    let bare = it.id != VISE && it.card.is_none() && it.home() && it.held.iter().any(Held::usable) && {
        let (forge, repo) = repo_of(net, it, old);
        net.newest(forge, repo).is_err_and(|e| empty(&e))
    };
    if bare { Cow::Owned(Item { forge: String::new(), repo: String::new(), ..it.clone() }) } else { Cow::Borrowed(it) }
}

/// Where a mod was fetched: its repository, or the site that hands out the file.
fn place(m: &Mod) -> String {
    match net::host(&m.forge) {
        Ok(host) if !m.repo.is_empty() => format!("{host}/{}", m.repo),
        _ => Src::of(&m.page).map_or("another place", Src::name).into(),
    }
}

/// The version that an install of this mod brings now. `prepare` takes its file by the same rules, so that what is offered
/// is what gets installed, and nothing is offered twice.
fn offered(net: &Net, it: &Item, m: &Mod, off: &[String]) -> Res<String> {
    let it = &*settled(net, it, Some(m));
    if let Some(h) = held(it, Some(m)) {
        return Ok(h.version.clone());
    }
    // VISE's own installer runs, so that one only ever comes from its author's repository.
    let card = it.card.as_ref().filter(|_| it.id != VISE).map(|c| c.version.clone());
    if it.home() {
        let (forge, repo) = repo_of(net, it, Some(m));
        let tag = net.newest(forge, repo)?;
        return Ok(card.filter(|c| newer(c, &tag)).unwrap_or(tag));
    }
    if card.is_some() || m.tag.is_empty() {
        return Ok(card.unwrap_or_default());
    }
    // Only its page tells: the one that `page_of` opens for an update, as long as it is on the site the mod came from.
    let h = page_of(it, Some(m));
    match Src::of(&h.page).filter(|s| Src::of(&m.page) == Some(*s) && s.on(off)) {
        None => Ok(String::new()),
        // The list of GTA6-Mods.io is made of these pages, so there is nothing more to learn from this one.
        Some(Src::Io) => Ok(h.version),
        // LibertyCity's list names no versions, so what is known may be old.
        Some(site) if site == Src::Liberty || h.version.is_empty() => Ok(own_page(site, net, &h.page)?.unwrap_or_default().tag),
        Some(_) => Ok(h.version),
    }
}

/// Whether only the user can fetch an update: from the page that the mod came from, or because its own installer has to run.
pub fn by_hand(it: &Item, m: &Mod) -> bool {
    it.id == CAR_LOGOS || it.card.is_none() && !it.home() && held(it, Some(m)).is_none()
}

pub fn prepare(net: &Net, home: &Path, st: &State, list: &[Item], w: &Want, say: &dyn Fn(String)) -> Res<Step> {
    let it = &w.item;
    let brought = w.local.as_ref().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy();
    if let Some(why) = refused(it).or_else(|| refused(&Item { name: brought.to_string(), ..Default::default() })) {
        return Err(format!("Mangrove does not install this mod: {why}."));
    }
    let old = st.mods.get(&it.id);
    let whole = if w.local.is_some() { Cow::Borrowed(it) } else { settled(net, it, old) };
    let it = &*whole;
    let safe: String = it.id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let dir = home.join("tmp").join(safe);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).why("Could not create a work folder")?;
    let mut m = Mod { name: it.name.clone(), author: it.author.clone(), forge: it.forge.clone(), repo: it.repo.clone(), page: it.page.clone(), ..Default::default() };
    let (mut notes, mut warnings, mut rules, mut said, mut origin) = (vec![], vec![], None, String::new(), String::new());

    if let Some(c) = &it.card {
        m.keep = c.keep.iter().cloned().collect();
    }
    // What the site found when it scanned its file.
    let mut scanned = st.scan;
    let mut scan = |h: &Held| {
        scanned = true;
        let (found, bad) = h.scanned();
        let line = format!("{} says: {found}.", Src::of(&h.page).map_or("Its page", Src::name));
        if bad { warnings.push(line + " That can be a false alarm. If you are not sure, do not install it.") } else { notes.push(line) }
        bad
    };

    let (file, sha) = if let Some(p) = &w.local {
        let (to, sum) = net::local(p, &dir)?;
        m.asset = to.file_name().unwrap().to_string_lossy().into();
        let named = w.from.as_ref().and_then(|h| h.file.sha.as_ref());
        match &w.from {
            Some(h) if named.is_none_or(|s| s.eq_ignore_ascii_case(&sum)) => {
                (m.tag, m.page) = (h.version.clone(), h.page.clone());
                if h.scan.is_some() {
                    scan(h);
                }
            }
            _ => {}
        }
        match named {
            Some(s) if s.eq_ignore_ascii_case(&sum) => notes.push("The file matches the checksum on its page.".into()),
            Some(_) => warnings.push("This is not the file that the mod's page describes: its checksum is another one.".into()),
            None if w.from.is_some() => warnings.push(format!("This is {brought} from your Downloads folder. Its page names no checksum, so make sure that it is the right file.")),
            None => warnings.push("You brought this file yourself, so there is no published checksum to compare it with.".into()),
        }
        (to, sum)
    } else {
        let asset = if let Some(h) = held(it, old) {
            (m.tag, m.page, said) = (h.version.clone(), h.page.clone(), h.news.clone());
            if scan(h) && w.quiet {
                return Err(format!("{}. Look at it in its panel first.", h.scanned().0));
            }
            origin = format!("The file comes from the server of {}, not from its author's own page.", Src::of(&h.page).map_or("its site", Src::name));
            h.file.clone()
        } else {
            let mut at = repo_of(net, it, old);
            // A repair wants the installed version. Only when its author took that one down, the newest has to do.
            let same = old.filter(|_| w.repair).and_then(|o| [(&*o.forge, &*o.repo), at].into_iter().find_map(|r| Some((r, net.tagged(r.0, r.1, &o.tag).ok()?))));
            let exact = same.is_some();
            let release = match same {
                Some((r, release)) => {
                    at = r;
                    Ok(release)
                }
                None if at.1.is_empty() => Err("Mangrove cannot fetch this mod. Open its page and download it there.".to_string()),
                None => net.release(at.0, at.1),
            };
            (m.forge, m.repo) = (at.0.into(), at.1.into());
            // The reviewed file is preferred unless the author has something newer. VISE's own installer runs,
            // so that one only ever comes from its author's repository.
            let card = it.card.as_ref().filter(|c| w.file.is_none() && it.id != VISE && release.as_ref().map_or(true, |r| !newer(&r.tag, &c.version) && !(exact && newer(&c.version, &r.tag))));
            if let Some(c) = card {
                m.tag = release.as_ref().map_or(c.version.clone(), |r| if newer(&c.version, &r.tag) { c.version.clone() } else { r.tag.clone() });
                rules = Some(c.rules.clone());
                said = c.news.clone();
                notes.push("Reviewed by aVIary, and the file matches the one they checked.".into());
                Asset { name: c.url.rsplit('/').next().unwrap().into(), url: c.url.clone(), sha: Some(c.sha.clone()) }
            } else {
                let r = release.map_err(|e| if empty(&e) { format!("{} has no file to download. Open the mod's page to see what its author says.", place(&m)) } else { e })?;
                let names: Vec<&str> = r.assets.iter().map(|a| a.name.as_str()).collect();
                // For a first install, the reviewed version says which of the author's files is the mod.
                let seen = it.card.as_ref().and_then(|c| c.url.rsplit('/').next()).filter(|f| names.iter().any(|n| plan::same_file(n, f)));
                let last = old.map_or(seen.unwrap_or_default(), |o| &o.asset);
                let fits = match &w.file {
                    Some(f) => vec![f.as_str()],
                    None if exact && names.contains(&last) => vec![last],
                    // The other two files are for mod authors and for another launcher.
                    None if it.id == VISE => names.iter().filter(|n| n.starts_with("VISE-Runner-Bundle")).copied().collect(),
                    None => plan::pick(&names, last, &st.runner.words()),
                };
                let one = match fits[..] {
                    [] => return Err(format!("{} {} has no file Mangrove can install. Open its page to see what the author offers.", it.name, r.tag)),
                    [one] => one,
                    _ => return Ok(Step::Ask { folder: false, options: fits.iter().map(|s| s.to_string()).collect() }),
                };
                if w.quiet && it.id != VISE && !last.is_empty() && !plan::same_file(one, last) {
                    return Err(format!("the author now offers {one} instead of {last}. Update it from its panel to see what that changes."));
                }
                m.tag = r.tag.clone();
                said = r.notes.clone();
                // VISE comes from here also in the version that they reviewed.
                if let Some(c) = it.card.as_ref().filter(|c| newer(&r.tag, &c.version)) {
                    notes.push(format!("aVIary reviewed {}, not yet {}.", c.version, r.tag));
                }
                r.assets.iter().find(|a| a.name == one).cloned().ok_or("That file is no longer in the release.")?
            }
        };
        // GitHub's answers can lag behind its own release page. Older files must never pass as an update.
        if w.quiet && old.is_some_and(|o| if w.repair { newer(&o.tag, &m.tag) } else { !newer(&m.tag, &o.tag) }) {
            return Err("the new version cannot be read yet. Try again in a while.".into());
        }
        if let Some(o) = old.filter(|o| w.repair && o.hold && o.tag != m.tag) {
            return Err(format!("you keep it at {}, and its page now offers {}. Reinstall it from its panel if you want that one.", o.tag, m.tag));
        }
        if let Some(o) = old.filter(|o| newer(&o.tag, &m.tag)) {
            warnings.push(format!("This is {}, which is older than your {}.", m.tag, o.tag));
        }
        // What aVIary checked is the mod, wherever it lies.
        if let Some((new, was)) = old.filter(|_| rules.is_none()).map(|o| (place(&m), place(o))).filter(|(new, was)| !new.eq_ignore_ascii_case(was)) {
            if w.quiet {
                return Err(format!("{} comes from {new}, and yours came from {was}. Look at it in its panel first.", if m.tag.is_empty() { "the file" } else { &m.tag }));
            }
            warnings.push(format!("This comes from {new}, and yours came from {was}. Anybody can use the same name, so make sure that it is the same mod."));
        }
        m.asset = asset.name.clone();
        let bare = |n: &str| Some(dir.join(n)).filter(|_| core::clean(n) && !n.contains('/')).ok_or("The release has an unsafe file name.");
        let to = bare(&asset.name)?;
        say(format!("Downloading {}", it.name));
        let sum = net.download(&asset, &to, &|n, all| say(progress(&it.name, n, all)))?;
        match asset.sha {
            Some(_) => notes.push("The download matches its published SHA-256.".into()),
            None => warnings.push("The author's site publishes no checksum for this file.".into()),
        }
        (to, sum)
    };
    // Only an update changes something for whoever has the mod.
    let news = if old.is_some_and(|o| o.tag != m.tag) { news(&said) } else { String::new() };

    say(format!("Unpacking {}", it.name));
    let files = net::unpack(&file, &dir.join("x"))?;
    if st.scan {
        say(format!("Defender is checking {}", it.name));
        net::scan(&dir)?;
        notes.push("Microsoft Defender found nothing.".into());
    }

    if it.id == VISE {
        let cmd = files.iter().find(|f| f.ends_with("Install-VISE.cmd")).ok_or("This VISE download has no installer.")?;
        let at = dir.join("x").join(cmd).parent().unwrap().to_path_buf();
        return Ok(Step::Ready(Box::new(Ready { id: it.id.clone(), m, puts: vec![], notes, warnings, gone: vec![], news, sha, origin, scanned, vise: Some(at) })));
    }
    // Reviewed rules name one version's folders. For a newer release they are tried with its number.
    let carried = || {
        let c = it.card.as_ref().filter(|_| w.local.is_none() && w.folder.is_none())?;
        let (old, new) = (c.version.trim_start_matches('v'), m.tag.trim_start_matches('v'));
        let r: Vec<_> = c.rules.iter().map(|r| plan::Rule { from: r.from.replace(old, new), to: r.to.clone() }).collect();
        plan::by_rules(&files, &r).ok()
    };
    let mut p = match rules {
        Some(r) => plan::by_rules(&files, &r)?,
        None => carried().unwrap_or_else(|| plan::guess(&files, w.folder.as_deref(), &st.runner.words())),
    };
    if !p.choices.is_empty() {
        return Ok(Step::Ask { folder: true, options: p.choices });
    }
    if for_vise(st, it, &p.puts) {
        p.puts.iter_mut().for_each(|x| x.1 = to_plugins(&x.1));
        m.keep = m.keep.iter().map(|f| to_plugins(f)).collect();
    }
    if !p.programs.is_empty() {
        warnings.push(format!("Left out {}. Mangrove does not copy programs; run them from the author's download if the mod needs them.", some(&p.programs)));
    }
    let helpers: Vec<String> = p.puts.iter().filter(|x| plan::is_program(&x.0)).map(|x| crate::core::base(&x.0).to_string()).collect();
    if !helpers.is_empty() {
        warnings.push(format!("It brings its own program: {}.", some(&helpers)));
    }
    let puts: Vec<_> = p.puts.into_iter().map(|(f, rel)| (dir.join("x").join(f), rel)).collect();
    let id = it.id.clone();
    warnings.extend(fit(st, list, it, &puts));
    let mut gone = vec![];
    // An update that nobody looks at never takes another mod away. It stops instead, and says why.
    if !w.quiet && !st.leave_conflicts {
        for (_, rel) in &puts {
            if let Some((o, m)) = st.owner(rel, &id).filter(|(o, m)| *o != VISE && !m.own_installer && !gone.contains(*o)) {
                warnings.push(format!("{} also uses {rel}, and only one can have it. {} is removed first. You can undo that.", m.name, m.name));
                gone.push(o.clone());
            }
        }
    }
    Ok(Step::Ready(Box::new(Ready { id, m, puts, notes, warnings, gone, news, sha, origin, scanned, vise: None })))
}

/// An author's notes as plain lines: without markup, pictures and addresses, and not without end.
fn news(md: &str) -> String {
    let clean = |l: &str| {
        // Tags go, and of `[a word](its address)` only the word stays.
        let mut out = String::new();
        let mut rest = l.trim().trim_start_matches(['#', '>', ' ']);
        while let Some(i) = rest.find(['<', '[', '!']) {
            let (text, from) = rest.split_at(i);
            out += text;
            let link = |t: &str| t.strip_prefix('[')?.split_once("](").and_then(|(word, x)| x.split_once(')').map(|x| (word.to_string(), x.1.len())));
            rest = match from.chars().next() {
                Some('<') if from[1..].starts_with(|c: char| c.is_ascii_alphabetic() || "/!".contains(c)) && from.contains('>') => from.split_once('>').unwrap().1,
                Some('!') if link(&from[1..]).is_some() => &from[from.len() - link(&from[1..]).unwrap().1..],
                Some('[') if link(from).is_some() => {
                    let (word, left) = link(from).unwrap();
                    out += &word;
                    &from[from.len() - left..]
                }
                _ => {
                    out.push_str(&from[..1]);
                    &from[1..]
                }
            };
        }
        out += rest;
        let out = out.replace("**", "").replace("__", "").replace('`', "");
        let out = out.trim();
        match out.strip_prefix(['*', '-', '+']).filter(|r| r.starts_with(' ')) {
            Some(point) => format!("\u{2022} {}", point.trim()),
            None => out.to_string(),
        }
    };
    let rule = |l: &String| l.chars().all(|c| "-=*_|: ".contains(c));
    let all: Vec<String> = md.lines().map(clean).filter(|l| !rule(l)).collect();
    let mut out = String::new();
    for l in all {
        if out.len() + l.len() > 1500 {
            out += if out.is_empty() { "" } else { "\n" };
            out.extend(l.chars().take(300));
            return out + " \u{2026}";
        }
        out = if out.is_empty() { l } else { format!("{out}\n{l}") };
    }
    out
}

/// VISE brings its own ViceHook, but only after the runner has loaded `mods`. A plugin made for ViceHook does not start
/// there (Windows error 1114), whatever its reviewed rules say. VISE loads it from `plugins`.
pub fn for_vise(st: &State, it: &Item, puts: &[(String, String)]) -> bool {
    let there = |f: &str| st.runner.at(f).is_file();
    let plugin = |f: &str| f.strip_prefix("mods/").is_some_and(|n| !n.contains('/') && n.to_lowercase().ends_with(".asi"));
    there("vise_core.dll") && there("ViceHook.dll") && !there("mods/ViceHook.dll")
        && it.card.as_ref().is_some_and(|c| c.needs.iter().any(|n| n == "vicehook"))
        && puts.iter().any(|p| plugin(&p.1))
}

/// The whole mod moves, because a plugin looks for its settings and pictures beside itself.
pub fn to_plugins(f: &str) -> String {
    f.strip_prefix("mods/").map_or(f.into(), |n| format!("plugins/{n}"))
}

/// How large a download is, in words.
pub fn mb(n: u64) -> String {
    if n < 1_000_000 { "less than 1 MB".into() } else { format!("{} MB", n / 1_000_000) }
}

pub fn progress(name: &str, n: u64, all: u64) -> String {
    if all == 0 { format!("Downloading {name}, {:.1} MB", n as f64 / 1e6) } else { format!("Downloading {name}, {}%", n * 100 / all) }
}

pub fn some(v: &[String]) -> String {
    match v {
        [a, b, c, rest @ ..] if rest.len() > 1 => format!("{a}, {b}, {c} and {} more", rest.len()),
        _ => v.join(", "),
    }
}

/// aVIary lists these two as not working together.
pub fn against(a: &Item, b: &Item) -> bool {
    let (Some(a), Some(b)) = (&a.card, &b.card) else { return false };
    a.conflicts.contains(&b.id) || b.conflicts.contains(&a.id)
}

/// The keys of an installed mod, with the ones that Mangrove changed.
pub fn keys(i: &Item, m: &Mod) -> Vec<String> {
    i.keys().iter().map(|k| m.keys.get(k).unwrap_or(k).clone()).collect()
}

/// Keys that both use, and that mean one thing in the whole game.
pub fn shared(a: &[String], b: &[String]) -> Vec<String> {
    a.iter().filter(|k| b.contains(k) && core::code(k.rsplit('+').next().unwrap()).is_some()).cloned().collect()
}

/// A key that no installed mod uses. The other function keys belong to VISE (F2, F4) and to runners (F5 to F11).
fn spare(key: &str, used: &[String]) -> Option<String> {
    let with = key.rfind('+').map_or("", |i| &key[..=i]);
    ["F3", "F1", "End", "Delete", "F12"].iter().map(|k| format!("{with}{k}")).find(|k| !used.contains(k))
}

/// Settles what gets in each other's way. Of two mods that do not work together one stays on: `last`, which somebody
/// just switched on or installed, else the one that won before, else the one that others need, else the newer one.
/// A key that two mods use is changed in the settings of one of them. Without `last` or `again`, each case is
/// settled once, so that whoever undoes it keeps it that way.
pub fn settle(c: &mut Core, list: &[Item], last: Option<&str>, again: bool) -> Res<String> {
    if c.ready().is_err() {
        return Ok(String::new());
    }
    let mut said = vec![];
    if c.mind_menu(false)? {
        said.push("Switched off VISE's own menu, because Flamingo takes its place.".to_string());
    }
    if c.st.leave_conflicts {
        return Ok(said.concat());
    }
    let all: Vec<(String, &Item)> = c.st.mods.keys().filter_map(|id| Some((id.clone(), list.iter().find(|i| i.is(id))?))).collect();
    // The keys come second, so that no key is changed of a mod that is then switched off.
    let pairs: Vec<_> = (0..all.len()).flat_map(|n| (n + 1..all.len()).map(move |o| (n, o))).collect();
    for by_key in [false, true] {
        for &(n, o) in &pairs {
            let ((a, x), (b, y)) = (&all[n], &all[o]);
            let both = |c: &Core| c.is_on(a) == Some(true) && c.is_on(b) == Some(true);
            let name = |c: &Core, id: &String| c.st.mods[id].name.clone();
            let mine = last.filter(|l| l == a || l == b);
            let pair = format!("{a}|{b}");
            let before = c.st.settled.get(&pair).cloned();
            if !by_key && both(c) && against(x, y) && (mine.is_some() || again || before.is_none()) {
                let weight = |c: &Core, id: &String, i: &Item| {
                    let card = i.card.as_ref().map_or("", |c| &c.id);
                    (id == VISE, mine == Some(id), before.as_ref() == Some(id), all.iter().any(|(o, k)| c.is_on(o) == Some(true) && k.card.as_ref().is_some_and(|k| k.needs.iter().any(|n| n == card))), c.st.mods[id].at)
                };
                let (win, lose) = if weight(c, a, x) >= weight(c, b, y) { (a, b) } else { (b, a) };
                c.set_on(lose, false)?;
                c.st.settled.insert(pair.clone(), win.clone());
                said.push(format!("Switched off {}, because it does not work together with {}.", name(c, lose), name(c, win)));
            }
            for k in shared(&keys(x, &c.st.mods[a]), &keys(y, &c.st.mods[b])) {
                let case = format!("{pair}|{k}");
                if !by_key || !both(c) || c.st.settled.contains_key(&case) {
                    continue;
                }
                let used: Vec<String> = all.iter().flat_map(|(id, i)| keys(i, &c.st.mods[id])).collect();
                // Whoever was there first keeps the key that the user knows.
                let (old, new) = if mine == Some(a) || mine.is_none() && c.st.mods[a].at > c.st.mods[b].at { (b, a) } else { (a, b) };
                let mut changed = None;
                if let Some(to) = spare(&k, &used) {
                    for id in [new, old] {
                        if changed.is_none() && c.rekey(id, &k, &to)? {
                            changed = Some((id, to.clone()));
                        }
                    }
                }
                let (o, n) = (name(c, old), name(c, new));
                said.push(match &changed {
                    Some((id, to)) => format!("{o} and {n} both used {k}. {} now uses {to}.", name(c, id)),
                    None => format!("{o} and {n} both use {k}. Mangrove cannot change that, so look for the key in their own settings."),
                });
                c.st.settled.insert(case, changed.map_or(String::new(), |x| x.0.clone()));
            }
        }
    }
    if !said.is_empty() {
        c.save()?;
    }
    Ok(said.join(" "))
}

/// What a mod does not work without: its name, and its entry when a site lists it. aVIary knows best, else its page tells.
pub fn needs<'a>(it: &Item, list: &'a [Item]) -> Vec<(String, Option<&'a Item>)> {
    let card = |id: &str| list.iter().find(|i| i.card.as_ref().is_some_and(|c| c.id == id));
    let mut out: Vec<(String, Option<&Item>)> = vec![];
    let mut add = |name: &str, i: Option<&'a Item>| {
        if !out.iter().any(|o| o.0 == name) {
            out.push((name.to_string(), i));
        }
    };
    if let Some(c) = &it.card {
        for n in &c.needs {
            let i = card(n);
            add(i.map_or(n, |i| &i.name), i);
        }
        return out;
    }
    for (id, name) in &it.needs {
        let low = name.to_lowercase();
        let one = |id: &str, also: Option<&str>| list.iter().find(|i| i.is(id)).or_else(|| card(also?));
        // Pages write it with a version, or both in one line: "ViceHook 0.20.0 or VISE 0.9".
        let hook = ["vicehook", "vice hook"].iter().any(|w| low.contains(w));
        let vise = low.split(|c: char| !c.is_alphanumeric()).any(|w| w == "vise");
        if hook {
            add("ViceHook", one("github:0x000null/vicehook", Some("vicehook")));
        }
        if vise {
            add("VISE", one(VISE, Some("vise")));
        }
        if !hook && !vise {
            let i = one(id, None);
            add(i.map_or(name, |i| &i.name), i);
        }
    }
    // A mod does not need itself.
    out.retain(|o| o.1.is_none_or(|i| i.id != it.id));
    out
}

/// Does it get along with what is installed?
fn fit(st: &State, list: &[Item], it: &Item, puts: &[(PathBuf, String)]) -> Vec<String> {
    let mut out = vec![];
    let there = |f: &str| st.runner.at(f).is_file();
    let vise = there("xinput1_4.dll") && there("vise_core.dll");
    let needs = needs(it, list);
    let card = |i: &Option<&Item>, id: &str| i.is_some_and(|i| i.card.as_ref().is_some_and(|c| c.id == id));
    // aVIary names it for mods that also run without it. A page that names it means it.
    let named = it.card.is_none() && needs.iter().any(|(name, i)| name == "VISE" || i.is_some_and(|i| i.id == VISE));
    if !vise && (named || puts.iter().any(|p| p.1.starts_with("plugins/") || p.1.starts_with("scripts/"))) {
        out.push("It needs VISE, which is missing or switched off. It will not load until VISE is on.".into());
    }
    for (name, i) in &needs {
        let is_vise = name == "VISE" || name == "vise" || card(i, "vise") || i.is_some_and(|i| i.id == VISE);
        let hook = (name == "ViceHook" || name == "vicehook" || card(i, "vicehook")) && (there("ViceHook.dll") || there("mods/ViceHook.dll"));
        let here = i.is_some_and(|i| st.mods.keys().any(|id| i.is(id)));
        // A page can name anything. What no site lists may well be the runner.
        if !is_vise && !hook && !here && (it.card.is_some() || i.is_some()) {
            out.push(format!("It needs {name}, which is not installed."));
        }
    }
    for (id, m) in st.mods.iter().filter(|(id, _)| **id != it.id) {
        let Some(o) = list.iter().find(|i| i.is(id)) else { continue };
        if against(it, o) {
            let off = if st.leave_conflicts || *id == VISE || core::on(&st.runner, m) != Some(true) { String::new() } else { format!(" {} is switched off.", m.name) };
            out.push(format!("aVIary says it does not work together with {}.{off}", m.name));
        }
        let theirs = keys(o, m);
        let both: Vec<String> = it.keys().iter().filter(|k| theirs.contains(k)).cloned().collect();
        if !both.is_empty() {
            out.push(format!("{} also uses {}.", m.name, some(&both)));
        }
    }
    out
}

pub fn commit(core: &mut Core, r: Ready) -> Res<String> {
    core.ready()?;
    // A mod can damage a save, so there is always a copy from before.
    core.copy_saves()?;
    let title = format!("{} {}", r.m.name, r.m.tag).trim().to_string();
    let (mut out_of_the_way, mut names) = (vec![], vec![]);
    let mut place = |core: &mut Core| {
        for id in &r.gone {
            names.push(core.st.mods.get(id).map_or(id.clone(), |m| m.name.clone()));
            core.uninstall(id)?;
            out_of_the_way.extend(core.history().first().map(|u| u.dir.clone()));
        }
        match &r.vise {
            Some(bundle) => core.install_vise(r.m.clone(), walk(bundle), |dir| run_vise(bundle, dir)).map(|_| vec![]),
            None => core.install(&r.id, r.m.clone(), &r.puts),
        }
    };
    let mut notes = match place(core) {
        Ok(n) => n,
        Err(e) => {
            for dir in out_of_the_way.iter().rev() {
                core.undo(dir)?;
            }
            return Err(e);
        }
    };
    if !names.is_empty() {
        notes.push(format!("Removed {} for it", some(&names)));
    }
    let _ = fs::remove_dir_all(core.home.join("tmp"));
    core.st.latest.remove(&r.id);
    core.save()?;
    Ok([vec![format!("{title} is installed")], notes].concat().join(". ") + ".")
}

/// Brings back every mod that lost files, as after an update of the runner that replaced its folders: from the staging
/// folder, or as a new download of the same version where that has none. One that cannot be fixed does not stop the others. The folder is only locked while files are placed.
pub fn repair(net: &Net, home: &Path, core: &Mutex<Core>, list: &[Item], say: &dyn Fn(String)) -> Res<String> {
    let core = || core.lock().unwrap_or_else(|e| e.into_inner());
    core().ready()?;
    core().copy_saves()?;
    let fix = |id: &str, st: &State| -> Res<()> {
        let (m, item) = (&st.mods[id], item_of(list, id, &st.mods[id]));
        if m.own_installer {
            return Err("run its own installer again, because that one places its files.".into());
        }
        if !core().restore(id)? {
            if m.tag.is_empty() || by_hand(&item, m) {
                return Err("Mangrove has no copy of it. Add its file again.".into());
            }
            match prepare(net, home, st, list, &Want { item, quiet: true, repair: true, ..Default::default() }, say)? {
                Step::Ask { .. } => return Err("several of its files fit. Reinstall it from its panel.".into()),
                Step::Ready(r) => commit(&mut core(), *r)?,
            };
        }
        let gone = core().missing(id);
        if gone.is_empty() { Ok(()) } else { Err(format!("{} is gone again. A virus scanner may have taken it.", some(&gone))) }
    };
    let mut ids: Vec<String> = core().st.mods.keys().cloned().collect();
    // The others load through VISE, and its installer works in the same folders.
    ids.sort_by_key(|id| id != VISE);
    let (mut n, mut moved, mut failed) = (0, vec![], vec![]);
    for id in ids {
        if net.stop.load(Relaxed) {
            break;
        }
        let st = core().st.clone();
        if core().missing(&id).is_empty() {
            continue;
        }
        let m = &st.mods[&id];
        say(format!("Fixing {}", m.name));
        if let Err(e) = fix(&id, &st) {
            failed.push(format!("{}: {e}", m.name));
            continue;
        }
        n += 1;
        let tag = core().st.mods[&id].tag.clone();
        if tag != m.tag {
            moved.push(format!("{} is now {tag}.", m.name));
        }
    }
    if n == 0 && failed.is_empty() {
        return Ok("No mod has lost files.".into());
    }
    let more = settle(&mut core(), list, None, true).unwrap_or_else(|e| e);
    let fixed = format!("Fixed {n} {}. {}", if n == 1 { "mod" } else { "mods" }, [moved, vec![more]].concat().join(" ")).trim().to_string();
    if failed.is_empty() { Ok(fixed) } else { Err(format!("{fixed} Not fixed: {}", failed.join(" "))) }
}

fn run_vise(bundle: &Path, dir: &Path) -> Res<()> {
    // Started by its own name, because only then are characters like & in a folder name made safe.
    let out = Command::new(bundle.join("Install-VISE.cmd"))
        .arg("--install")
        .arg(dir)
        .current_dir(bundle)
        .env("VISE_MENU", "vise")
        .stdin(std::process::Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()
        .why("VISE's installer did not start")?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(2) => Err("VISE's installer says the bundle lacks files".into()),
        Some(3) => Err("VISE's installer says the game is still running".into()),
        c => Err(format!("VISE's installer stopped with code {}", c.unwrap_or(-1))),
    }
}

/// Asks which version of every installed mod there is to get. Returns what could not be asked too.
pub fn check(net: &Net, st: &State, list: &[Item]) -> (Vec<(String, String)>, Vec<String>) {
    let results: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = st.mods.iter().map(|(id, m)| s.spawn(move || (id.clone(), m.name.clone(), offered(net, &item_of(list, id, m), m, &st.off)))).collect();
        all.into_iter().filter_map(|t| t.join().ok()).collect()
    });
    let mut out = (vec![], vec![]);
    for (id, name, r) in results {
        match r {
            // An empty one counts too: what an earlier look found is no longer offered. Unless its site gave no answer.
            Ok(tag) if tag.is_empty() && !list.iter().any(|i| i.is(&id)) => {}
            Ok(tag) => out.0.push((id, tag)),
            // The mod still works. Only its page is gone.
            Err(e) if e.ends_with("answered 404") => out.1.push(format!("{name}: its page is gone, so the author took it down or moved it")),
            Err(e) => out.1.push(format!("{name}: {e}")),
        }
    }
    out
}

pub fn has_update(st: &State, id: &str) -> Option<String> {
    let (m, tag) = (st.mods.get(id)?, st.latest.get(id)?);
    newer(tag, &m.tag).then(|| tag.clone())
}

/// Whether aVIary's reviewers checked the version that waits. The rest is only the author's word, and somebody else
/// can get into an author's account, so it never installs while nobody looks.
pub fn reviewed(st: &State, list: &[Item], id: &str) -> bool {
    let card = list.iter().find(|i| i.is(id)).and_then(|i| i.card.as_ref());
    st.latest.get(id).zip(card).is_some_and(|(tag, c)| !newer(tag, &c.version))
}

/// Whether an update may install without anyone looking. VISE carries the other mods, so it asks.
/// So does a file the user brought: nobody knows whether the release is newer.
pub fn by_itself(id: &str, m: &Mod) -> bool {
    !m.hold && !m.own_installer && id != VISE && !m.tag.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_plain_words() {
        let md = "## What is **new**\r\n\r\n- A [faster](https://a.b/c) `start`\n* <b>Fixed</b> 2 < 3 ![shot](https://a/b.png)\n---\n> [ ] é [open";
        assert_eq!(news(md), "What is new\n\u{2022} A faster start\n\u{2022} Fixed 2 < 3\n[ ] é [open");
        assert!(news(&"many words\n".repeat(2000)).ends_with(" \u{2026}") && news(&"é".repeat(9000)).chars().count() < 400);
        assert_eq!(news(""), "");
    }
}
