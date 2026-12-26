//! From "install this" to files ready to place, with every check in between.

use crate::{
    core::{self, Core, Mod, Res, State, VISE, Why, newer, walk},
    net::{self, Asset, NO_WINDOW, Net},
    plan,
    sources::{Item, refused},
};
use std::{
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};

/// Its installer builds gigabytes of patches from the game's own files, so updates are done by hand.
pub const CAR_LOGOS: &str = "github:robin00795/gta6-real-car-logos";

#[derive(Clone, Default)]
pub struct Want {
    pub item: Item,
    /// A file the user brought instead of a download.
    pub local: Option<PathBuf>,
    /// Answers to earlier questions.
    pub file: Option<String>,
    pub folder: Option<String>,
    /// Part of "update all": installs without showing the summary first.
    pub quiet: bool,
}

pub struct Ready {
    pub id: String,
    pub m: Mod,
    pub puts: Vec<(PathBuf, String)>,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
    /// Installed mods that have to go first, because they use the same files.
    pub gone: Vec<String>,
    /// VISE's unpacked bundle, which installs itself.
    vise: Option<PathBuf>,
}

#[cfg(test)]
impl Ready {
    pub fn over(old: &str, m: Mod, puts: Vec<(PathBuf, String)>) -> Ready {
        Ready { id: "new".into(), m, puts, notes: vec![], warnings: vec![], gone: vec![old.into()], vise: None }
    }
    pub fn vise(m: Mod, bundle: PathBuf) -> Ready {
        Ready { id: VISE.into(), m, puts: vec![], notes: vec![], warnings: vec![], gone: vec![], vise: Some(bundle) }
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

pub fn prepare(net: &Net, home: &Path, st: &State, list: &[Item], w: &Want, say: &dyn Fn(String)) -> Res<Step> {
    let it = &w.item;
    let brought = w.local.as_ref().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy();
    if let Some(why) = refused(it).or_else(|| refused(&Item { name: brought.into(), ..Default::default() })) {
        return Err(format!("Mangrove does not install this mod: {why}."));
    }
    let old = st.mods.get(&it.id);
    let safe: String = it.id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let dir = home.join("tmp").join(safe);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).why("Could not create a work folder")?;
    let mut m = Mod { name: it.name.clone(), author: it.author.clone(), forge: it.forge.clone(), repo: it.repo.clone(), page: it.page.clone(), ..Default::default() };
    let (mut notes, mut warnings, mut rules) = (vec![], vec![], None);

    if let Some(c) = &it.card {
        m.keep = c.keep.iter().cloned().collect();
    }

    let file = if let Some(p) = &w.local {
        let (to, _) = net::local(p, &dir)?;
        m.asset = to.file_name().unwrap().to_string_lossy().into();
        warnings.push("You brought this file yourself, so there is no published checksum to compare it with.".into());
        to
    } else {
        let release = if it.repo.is_empty() { Err("no repository".to_string()) } else { net.release(&it.forge, &it.repo) };
        // The reviewed file is preferred unless the author has something newer. VISE's own installer runs,
        // so that one only ever comes from its author's repository.
        let card = it.card.as_ref().filter(|c| w.file.is_none() && it.id != VISE && release.as_ref().map_or(true, |r| !newer(&r.tag, &c.version)));
        let asset = if let Some(c) = card {
            m.tag = release.as_ref().map_or(c.version.clone(), |r| if newer(&c.version, &r.tag) { c.version.clone() } else { r.tag.clone() });
            rules = Some(c.rules.clone());
            notes.push("Reviewed by aVIary, and the file matches the one they checked.".into());
            Asset { name: c.url.rsplit('/').next().unwrap().into(), url: c.url.clone(), sha: Some(c.sha.clone()) }
        } else {
            let r = release?;
            let names: Vec<&str> = r.assets.iter().map(|a| a.name.as_str()).collect();
            // For a first install, the reviewed version says which of the author's files is the mod.
            let seen = it.card.as_ref().and_then(|c| c.url.rsplit('/').next()).filter(|f| names.iter().any(|n| plan::same_file(n, f)));
            let last = old.map_or(seen.unwrap_or_default(), |o| &o.asset);
            let fits = match &w.file {
                Some(f) => vec![f.as_str()],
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
            if let Some(c) = &it.card {
                notes.push(format!("aVIary reviewed {}, not yet {}.", c.version, r.tag));
            }
            r.assets.iter().find(|a| a.name == one).cloned().ok_or("That file is no longer in the release.")?
        };
        // GitHub's answers can lag behind its own release page. Older files must never pass as an update.
        if w.quiet && old.is_some_and(|o| !newer(&m.tag, &o.tag)) {
            return Err("the new version cannot be read yet. Try again in a while.".into());
        }
        if let Some(o) = old.filter(|o| newer(&o.tag, &m.tag)) {
            warnings.push(format!("This is {}, which is older than your {}.", m.tag, o.tag));
        }
        m.asset = asset.name.clone();
        let bare = Path::new(&asset.name).file_name().filter(|n| n.to_str() == Some(&asset.name)).ok_or("The release has an unsafe file name.")?;
        let to = dir.join(bare);
        say(format!("Downloading {}", it.name));
        net.download(&asset, &to, &|n, all| say(progress(&it.name, n, all)))?;
        match asset.sha {
            Some(_) => notes.push("The download matches its published SHA-256.".into()),
            None => warnings.push("The author's site publishes no checksum for this file.".into()),
        }
        to
    };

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
        return Ok(Step::Ready(Box::new(Ready { id: it.id.clone(), m, puts: vec![], notes, warnings, gone: vec![], vise: Some(at) })));
    }
    // Reviewed rules name one version's folders. For a newer release they are tried with its number.
    let carried = || {
        let c = it.card.as_ref().filter(|_| w.local.is_none() && w.folder.is_none())?;
        let (old, new) = (c.version.trim_start_matches('v'), m.tag.trim_start_matches('v'));
        let r: Vec<_> = c.rules.iter().map(|r| plan::Rule { from: r.from.replace(old, new), to: r.to.clone() }).collect();
        plan::by_rules(&files, &r).ok()
    };
    let p = match rules {
        Some(r) => plan::by_rules(&files, &r)?,
        None => carried().unwrap_or_else(|| plan::guess(&files, w.folder.as_deref(), &st.runner.words())),
    };
    if !p.choices.is_empty() {
        return Ok(Step::Ask { folder: true, options: p.choices });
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
    Ok(Step::Ready(Box::new(Ready { id, m, puts, notes, warnings, gone, vise: None })))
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
    let all: Vec<(String, &Item)> = c.st.mods.keys().filter_map(|id| Some((id.clone(), list.iter().find(|i| i.id == *id)?))).collect();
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

/// Does it get along with what is installed?
fn fit(st: &State, list: &[Item], it: &Item, puts: &[(PathBuf, String)]) -> Vec<String> {
    let mut out = vec![];
    let there = |f: &str| st.runner.at(f).is_file();
    let vise = there("xinput1_4.dll") && there("vise_core.dll");
    if !vise && puts.iter().any(|p| p.1.starts_with("plugins/") || p.1.starts_with("scripts/")) {
        out.push("It needs VISE, which is missing or switched off. It will not load until VISE is on.".into());
    }
    let named = |card: &str| list.iter().find(|i| i.card.as_ref().is_some_and(|c| c.id == card));
    if let Some(c) = &it.card {
        for need in c.needs.iter().filter(|n| *n != "vise") {
            let hook = need == "vicehook" && (there("ViceHook.dll") || there("mods/ViceHook.dll"));
            if !hook && !named(need).is_some_and(|i| st.mods.contains_key(&i.id)) {
                out.push(format!("It needs {}, which is not installed.", named(need).map_or(need.as_str(), |i| &i.name)));
            }
        }
    }
    for (id, m) in st.mods.iter().filter(|(id, _)| **id != it.id) {
        let Some(o) = list.iter().find(|i| i.id == *id) else { continue };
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

/// Asks for the newest version of every mod that has a home. Returns what could not be asked.
/// Mods from a repository that holds several are looked up in the reviewed list instead.
pub fn check(net: &Net, st: &State, list: &[Item]) -> (Vec<(String, String)>, Vec<String>) {
    let todo: Vec<_> = st.mods.iter().filter(|(_, m)| !m.repo.is_empty()).collect();
    let results: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = todo.iter().map(|(id, m)| s.spawn(move || (id.to_string(), m.name.clone(), net.newest(&m.forge, &m.repo)))).collect();
        all.into_iter().filter_map(|t| t.join().ok()).collect()
    });
    let reviewed = st.mods.iter().filter(|(_, m)| m.repo.is_empty()).filter_map(|(id, _)| Some((id.clone(), list.iter().find(|i| i.id == *id)?.card.as_ref()?.version.clone())));
    let mut out = (reviewed.collect::<Vec<_>>(), vec![]);
    for (id, name, r) in results {
        match r {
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
    let card = list.iter().find(|i| i.id == id).and_then(|i| i.card.as_ref());
    st.latest.get(id).zip(card).is_some_and(|(tag, c)| !newer(tag, &c.version))
}

/// Whether an update may install without anyone looking. VISE carries the other mods, so it asks.
/// So does a file the user brought: nobody knows whether the release is newer.
pub fn by_itself(id: &str, m: &Mod) -> bool {
    !m.hold && !m.own_installer && id != VISE && !m.tag.is_empty()
}
