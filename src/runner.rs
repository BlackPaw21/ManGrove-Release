//! The program that runs the game, and the folders it reads mods from. No runner is known by name here:
//! aVIary's public registry describes them, and any other counts as a program with a `mods` folder beside it.

use crate::{
    core::{Res, base, clean},
    net::Net,
    sources::{Item, registry},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Kind {
    pub id: String,
    pub name: String,
    /// Who makes it. Two runners can share a name.
    pub by: String,
    /// File names of its program, the usual one first.
    pub exe: Vec<String>,
    /// Other names under which the game runs.
    pub runs: Vec<String>,
    /// Where it looks for mods, such as `{exe}/mods`.
    pub mods: String,
    /// It ignores `plugins` and `scripts`: its program lies among the game's own files.
    pub mods_only: bool,
    /// Its launcher.
    pub play: String,
    /// Files that tell it from another runner whose program has the same name.
    pub near: Vec<String>,
    /// Runners with the same word here are built from the same base.
    pub family: String,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Runner {
    pub kind: Kind,
    /// The program itself.
    pub exe: PathBuf,
    /// Fixed when it was chosen, so that files are found again whatever the registry says later.
    pub mods: PathBuf,
    /// The user said in Settings which kind it is, so nothing guesses again.
    pub told: bool,
}

fn local() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").unwrap_or_default().into()
}

fn name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// All runners in the registry. An entry without a program or a usable mods folder is left out.
pub fn kinds(net: &Net) -> Res<Vec<Kind>> {
    Ok(parse(&serde_json::from_slice(&registry(net)?).unwrap_or_default()))
}

pub fn parse(list: &Value) -> Vec<Kind> {
    let one = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let all = |v: &Value| v.as_array().into_iter().flatten().map(one).filter(|s| !s.is_empty()).collect::<Vec<_>>();
    let programs = |v: &Value| all(v).into_iter().filter(|f| clean(f) && !f.contains('/')).collect::<Vec<_>>();
    let entry = |b: &Value| {
        let play = one(&b["play"]["path"]);
        let k = Kind {
            id: one(&b["id"]).to_lowercase(),
            name: one(&b["name"]),
            by: one(&b["detect"]["repo"]).split('/').next().unwrap_or_default().into(),
            exe: programs(&b["exe"]),
            runs: programs(&b["processes"]).into_iter().filter(|p| !p.eq_ignore_ascii_case(base(&play))).collect(),
            mods: all(&b["mods_dirs"]).into_iter().find(|t| split(t).is_some())?,
            mods_only: b["exe_files"] == false,
            play,
            near: all(&b["detect"]["files_near_exe"]),
            family: one(&b["family"]),
        };
        (!k.id.is_empty() && !k.name.is_empty() && !k.exe.is_empty()).then_some(k)
    };
    list["builds"].as_array().into_iter().flatten().filter_map(entry).collect()
}

/// `{exe}/mods` as its two parts, when both are what they should be.
fn split(t: &str) -> Option<(&str, &str)> {
    t.split_once('/').filter(|(b, rest)| ["{exe}", "{root}", "{localappdata}"].contains(b) && clean(rest))
}

/// The launcher that many runners have next to their program, named after it.
fn beside(exe: &Path) -> PathBuf {
    exe.with_file_name(format!("{}-launcher.exe", exe.file_stem().unwrap_or_default().to_string_lossy()))
}

/// The runner behind a program that somebody picked: the program itself, or a launcher near it.
pub fn find(kinds: &[Kind], picked: &Path) -> Runner {
    let run = name(picked).to_lowercase().strip_suffix("-launcher.exe").map(|s| picked.with_file_name(format!("{s}.exe")));
    let picked = run.as_deref().filter(|p| p.is_file()).unwrap_or(picked);
    let dir = picked.parent().unwrap_or(Path::new(""));
    let is = |k: &Kind, p: &Path| k.exe.iter().any(|e| e.eq_ignore_ascii_case(&name(p)));
    let near = |k: &Kind, p: &Path| k.near.iter().all(|n| p.parent().is_some_and(|d| d.join(n).exists()));
    // Two runners can share a program name. One that comes with a launcher of its own instead of this kind's is another.
    let other = |k: &Kind, p: &Path| !k.play.is_empty() && beside(p).is_file() && {
        let r = Runner::new(k.clone(), p.into());
        !r.path(&k.play).is_some_and(|l| r.starts(&l))
    };
    let mut all: Vec<(&Kind, PathBuf)> = kinds.iter().filter(|k| is(k, picked) && !other(k, picked)).map(|k| (k, picked.into())).collect();
    // The files that belong around it are missing, so this can be a launcher that is named like its program.
    if !all.iter().any(|(k, p)| near(k, p)) && !beside(picked).is_file() {
        let below = |d: &Path| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>();
        // Only a launcher speaks for a program elsewhere. Anything else is what somebody picked.
        let starts = |k: &Kind| base(&k.play).eq_ignore_ascii_case(&name(picked)) || name(picked).to_lowercase().contains("launcher");
        let known: Vec<&Kind> = kinds.iter().filter(|k| starts(k)).collect();
        let subs = if known.is_empty() { vec![] } else { below(dir) };
        let deep: Vec<PathBuf> = subs.iter().flat_map(|d| below(d)).collect();
        for d in std::iter::once(dir.to_path_buf()).chain(subs).chain(deep).chain(dir.parent().map(|p| p.into())) {
            all.extend(known.iter().filter_map(|k| Some((*k, k.exe.iter().map(|e| d.join(e)).find(|p| p.is_file() && !p.as_os_str().eq_ignore_ascii_case(picked))?))));
        }
    }
    let sure = |(k, p): &&(&Kind, PathBuf)| !k.near.is_empty() && near(k, p);
    match all.iter().find(sure).or(all.iter().find(|(k, _)| k.near.is_empty())).or(all.first()) {
        Some((k, p)) => Runner::new((*k).clone(), p.clone()),
        None => Runner::unlisted(picked),
    }
}

/// One that is installed in its usual place, a folder of its own name.
pub fn usual(kinds: &[Kind]) -> Option<Runner> {
    let at = |e: &String| local().join(e.rsplit_once('.').map_or(e.as_str(), |x| x.0)).join(e);
    let exe = kinds.iter().flat_map(|k| &k.exe).map(at).find(|p| p.is_file())?;
    Some(find(kinds, &exe))
}

/// Where to look for runners, and how many folders deep: the user's own folders, then every built-in drive.
pub fn places() -> Vec<(PathBuf, usize)> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    let built_in = |d: &String| {
        let wide: Vec<u16> = d.encode_utf16().chain([0]).collect();
        // Safe: the text ends with a zero and outlives the call. 3 is a disk that stays in the computer.
        unsafe { GetDriveTypeW(wide.as_ptr()) == 3 }
    };
    let drives = ('A'..='Z').map(|d| format!("{d}:\\")).filter(built_in).map(|d| (d.into(), 4));
    let own = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    [(local(), 3), (own, 4)].into_iter().filter(|p| p.0.is_dir()).chain(drives).collect()
}

/// Every runner in these folders. Copies kept as a backup are not meant to be played, so those are left out.
pub fn search(kinds: &[Kind], places: &[(PathBuf, usize)]) -> Vec<Runner> {
    let names: HashSet<String> = kinds.iter().flat_map(|k| &k.exe).map(|e| e.to_lowercase()).collect();
    let skip = |n: &str| {
        n.starts_with(['.', '$']) || n.contains("backup")
            || ["windows", "programdata", "appdata", "temp", "node_modules", "system volume information", "recovery", "perflogs"].contains(&n)
    };
    let program = |p: &Path| {
        let mut b = [0; 2];
        fs::File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && b == *b"MZ"
    };
    let (mut seen, mut out) = (HashSet::new(), Vec::<Runner>::new());
    for (top, deep) in places {
        let mut todo = vec![(top.clone(), *deep)];
        while let Some((dir, left)) = todo.pop() {
            if !seen.insert(dir.to_string_lossy().to_lowercase()) {
                continue;
            }
            for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                // A link to a folder is neither a folder nor a file here, so nothing goes in circles.
                match e.file_type() {
                    Ok(t) if t.is_dir() && left > 0 && !skip(&n) => todo.push((e.path(), left - 1)),
                    Ok(t) if t.is_file() && names.contains(&n) && program(&e.path()) => {
                        let r = find(kinds, &e.path());
                        if !out.iter().any(|o| o.same(&r)) {
                            out.push(r);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out.sort_by_key(|r| r.exe.to_string_lossy().to_lowercase());
    out
}

impl Runner {
    pub fn new(kind: Kind, exe: PathBuf) -> Runner {
        let mut r = Runner { kind, exe, ..Default::default() };
        r.mods = r.path(&r.kind.mods).unwrap_or_else(|| r.dir().join("mods"));
        r
    }

    /// One that aVIary does not list. It goes by the name of its program.
    pub fn unlisted(exe: &Path) -> Runner {
        let kind = Kind { name: exe.file_stem().unwrap_or_default().to_string_lossy().into(), exe: vec![name(exe)], mods: "{exe}/mods".into(), ..Default::default() };
        Runner::new(kind, exe.into())
    }

    pub fn dir(&self) -> PathBuf {
        self.exe.parent().unwrap_or(Path::new("")).into()
    }

    /// The folder that was unpacked. Its launcher marks it, up to two folders above the program.
    fn root(&self) -> PathBuf {
        let (dir, top) = (self.dir(), self.kind.play.strip_prefix("{root}/"));
        dir.ancestors().take(3).find(|d| top.is_some_and(|t| self.starts(&d.join(t)))).unwrap_or(&dir).into()
    }

    /// A launcher, and not the program itself, which can have the same name.
    fn starts(&self, p: &Path) -> bool {
        p.is_file() && !p.as_os_str().eq_ignore_ascii_case(&self.exe)
    }

    /// A launcher can lie one folder higher, as in `{exe}/../launch.exe`. Mods folders with that are left out by `parse`.
    fn path(&self, t: &str) -> Option<PathBuf> {
        let up = t.replacen("/../", "/", 1);
        let (from, rest) = split(&up)?;
        let dir = match from { "{exe}" => self.dir(), "{root}" => self.root(), _ => local() };
        Some(if up == t { dir } else { dir.parent()?.into() }.join(rest))
    }

    /// Where a mod's file goes: `mods/…` into the mods folder, everything else beside the program.
    pub fn at(&self, rel: &str) -> PathBuf {
        let (top, rest) = rel.split_once('/').unwrap_or((rel, ""));
        match top.eq_ignore_ascii_case("mods") {
            true if rest.is_empty() => self.mods.clone(),
            true => self.mods.join(rest),
            false => self.dir().join(rel),
        }
    }

    pub fn takes(&self, rel: &str) -> bool {
        !self.kind.mods_only || rel.to_lowercase().starts_with("mods/")
    }

    /// Its own programs, which no mod may replace. Those named after it count too, such as its launcher.
    pub fn owns(&self, rel: &str) -> bool {
        let stem = self.exe.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        if rel.to_lowercase().strip_prefix(&*stem).is_some_and(|r| r.starts_with('-') && r.ends_with(".exe") && !r.contains('/')) {
            return true;
        }
        let mine = self.kind.exe.iter().chain(&self.kind.runs).map(|s| s.as_str()).chain([base(&self.kind.play)]);
        mine.chain([&*name(&self.exe)]).any(|f| f.eq_ignore_ascii_case(rel))
    }

    pub fn found(&self) -> bool {
        self.exe.is_file()
    }

    pub fn same(&self, o: &Runner) -> bool {
        let key = |r: &Runner| (r.exe.to_string_lossy().to_lowercase(), r.mods.to_string_lossy().to_lowercase());
        key(self) == key(o)
    }

    /// Windows refuses to open a running program for writing. Asking changes nothing in the file.
    /// Append mode would not do: Windows allows that one.
    pub fn running(&self) -> bool {
        let locked = |p: PathBuf| fs::OpenOptions::new().write(true).open(p).is_err_and(|e| e.raw_os_error() == Some(32));
        locked(self.exe.clone()) || self.kind.runs.iter().any(|f| locked(self.dir().join(f)))
    }

    /// The folder whose subfolders hold `saves`. Not every runner is known to keep them in one of these.
    pub fn data(&self) -> PathBuf {
        let own = local().join(self.exe.file_stem().unwrap_or_default());
        let full = |d: &PathBuf| fs::read_dir(d).into_iter().flatten().flatten().any(|t| ["saves", "saves.mangrove-old"].iter().any(|s| t.path().join(s).is_dir()));
        [self.dir().join("data"), self.root().join("data"), own.join("data"), own].into_iter().find(full).unwrap_or(self.dir().join("data"))
    }

    pub fn launcher(&self) -> Option<PathBuf> {
        [self.path(&self.kind.play), Some(beside(&self.exe))].into_iter().flatten().find(|p| self.starts(p))
    }

    /// What releases call it when they offer one file per runner.
    pub fn words(&self) -> Vec<String> {
        let stem = self.exe.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        [self.kind.id.clone(), stem].into_iter().filter(|w| w.len() > 2).collect()
    }

    /// What it is built from, if the registry says so. An unlisted one goes by a listed one whose program has the same name.
    pub fn family<'a>(&self, kinds: &'a [Kind]) -> &'a str {
        let alike = |k: &&Kind| if self.kind.id.is_empty() { k.exe.iter().any(|e| e.eq_ignore_ascii_case(&name(&self.exe))) } else { k.id == self.kind.id };
        kinds.iter().find(alike).map_or("", |k| &k.family)
    }

    /// VISE's installer puts its files beside the program and expects the mods folder there.
    pub fn takes_vise(&self) -> bool {
        !self.kind.mods_only && self.mods == self.dir().join("mods")
    }

    /// Whether a mod works on it, as far as anybody said. A fork that runs a mod speaks for it, one that does not says nothing.
    pub fn works(&self, i: &Item, kinds: &[Kind]) -> Option<bool> {
        if self.kind.mods_only && i.card.as_ref().is_some_and(|c| c.rules.iter().any(|r| r.to.starts_with("{exe}"))) {
            return Some(false);
        }
        let fork = |b: &str| !self.kind.id.is_empty() && b.strip_prefix(&self.kind.id).is_some_and(|x| x.starts_with('-')) && !kinds.iter().any(|k| k.id == b);
        let named = [self.kind.id.clone(), self.kind.name.to_lowercase()].iter().find_map(|k| i.works.get(k).copied());
        named.or_else(|| i.works.iter().any(|(b, ok)| *ok && fork(b)).then_some(true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{plan::Rule, sources::Card, tests::write};

    #[test]
    fn runners_from_the_registry() {
        let v = serde_json::json!({"builds": [
            {"id": "alpha", "name": "Alpha", "exe": ["run.exe"], "mods_dirs": ["{exe}/mods"], "processes": ["run.exe", "run-zen.exe", "alpha-launcher.exe"], "play": {"path": "{exe}/alpha-launcher.exe"}},
            {"id": "beta", "name": "Beta", "exe": ["run.exe"], "mods_dirs": ["{root}/mods"], "play": {"path": "{root}/Beta Launcher.exe"}, "detect": {"files_near_exe": ["../Beta Launcher.exe"]}},
            {"id": "gamma", "name": "Gamma", "exe": ["gamma.exe"], "mods_dirs": ["{localappdata}/gamma/mods"], "exe_files": false},
            {"id": "bad", "name": "Bad", "exe": ["bad.exe"], "mods_dirs": ["{exe}/../../Windows", "C:/x", "{home}/mods"]},
            {"id": "bad2", "name": "Bad", "exe": ["../bad.exe"], "mods_dirs": ["{exe}/mods"]}]});
        let all = parse(&v);
        assert_eq!(all.iter().map(|k| &*k.id).collect::<Vec<_>>(), ["alpha", "beta", "gamma"], "no folder outside, no program with a path");

        let d = std::env::temp_dir().join(format!("mangrove-runner-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for f in ["a/run.exe", "a/alpha-launcher.exe", "b/bin/run.exe", "b/Beta Launcher.exe", "g/gamma.exe", "o/other.exe"] {
            write(&d.join(f), "x");
        }
        let a = find(&all, &d.join("a/run.exe"));
        assert_eq!((&*a.kind.id, a.at("mods/x.dll"), a.at("plugins/y.asi")), ("alpha", d.join("a").join("mods").join("x.dll"), d.join("a").join("plugins/y.asi")));
        assert_eq!(a.launcher(), Some(d.join("a").join("alpha-launcher.exe")));
        assert!(a.owns("RUN.exe") && a.owns("run-zen.exe") && a.owns("alpha-launcher.exe") && !a.owns("x.dll"));
        // The launcher was picked, and the program lies in a folder below it.
        let b = find(&all, &d.join("b/Beta Launcher.exe"));
        assert_eq!((&*b.kind.id, b.exe.clone(), b.at("mods/x.dll")), ("beta", d.join("b").join("bin").join("run.exe"), d.join("b").join("mods").join("x.dll")));
        let g = find(&all, &d.join("g/gamma.exe"));
        assert!(g.at("mods/x.dll") == local().join("gamma/mods").join("x.dll") && g.takes("mods/x.dll") && !g.takes("plugins/y.asi"));
        let o = find(&all, &d.join("o/other.exe"));
        assert!(o.kind.id.is_empty() && o.kind.name == "other" && o.at("mods/x.dll") == d.join("o").join("mods").join("x.dll") && o.found());
        assert!(a.same(&find(&[], &d.join("A/RUN.exe"))) && !a.same(&b));

        let mod_ = |w: &[(&str, bool)]| Item { works: w.iter().map(|x| (x.0.to_string(), x.1)).collect(), ..Default::default() };
        assert_eq!(a.works(&mod_(&[("alpha", false), ("alpha-amd", true)]), &all), Some(false));
        assert_eq!(a.works(&mod_(&[("alpha-amd", true)]), &all), Some(true));
        assert_eq!(a.works(&mod_(&[("alpha-amd", false), ("beta", true), ("alphabet", true)]), &all), None);
        let plugin = Item { card: Some(Card { rules: vec![Rule { from: "a".into(), to: "{exe}/plugins/".into() }], ..Default::default() }), ..mod_(&[("gamma", true)]) };
        assert_eq!((g.works(&plugin, &all), a.works(&plugin, &all)), (Some(false), None));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn runners_are_found_by_themselves() {
        let v = serde_json::json!({"builds": [
            {"id": "gin", "name": "GIN", "exe": ["gin.exe"], "mods_dirs": ["{exe}/mods"], "family": "spirit"},
            {"id": "rum", "name": "Rum", "exe": ["rum.exe"], "mods_dirs": ["{root}/mods"], "play": {"path": "{root}/Rum.exe"}, "detect": {"files_near_exe": ["../Rum.exe"]}}]});
        let all = parse(&v);
        let d = std::env::temp_dir().join(format!("mangrove-search-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for f in ["Games/GIN/gin.exe", "rum/Rum.exe", "rum/bin/rum.exe", "Backups/gin/gin.exe", "my gin backup/gin.exe", "a/b/c/d/gin.exe", "Windows/gin.exe", "x/other.exe"] {
            write(&d.join(f), "MZ program");
        }
        write(&d.join("empty/gin.exe"), "");
        write(&d.join("text/gin.exe"), "no program");
        let r = search(&all, &[(d.join("Games"), 2), (d.clone(), 3)]);
        let found: Vec<_> = r.iter().map(|r| (&*r.kind.id, r.exe.strip_prefix(&d).unwrap().to_string_lossy().replace('\\', "/"))).collect();
        assert_eq!(found, [("gin", "Games/GIN/gin.exe".to_string()), ("rum", "rum/bin/rum.exe".into())], "a launcher and its program are one, each folder is read once");
        assert_eq!((r[0].family(&all), r[1].family(&all)), ("spirit", ""));
        assert!(r[0].takes_vise() && !r[1].takes_vise());
        assert!(search(&all, &[(d.join("nothing"), 3)]).is_empty());
        assert!(places().iter().any(|p| p.0.has_root() && p.1 == 4));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn runners_that_look_alike() {
        let v = serde_json::json!({"builds": [
            {"id": "gin", "name": "GIN", "exe": ["gin.exe"], "mods_dirs": ["{exe}/mods"], "play": {"path": "{root}/../launch.exe"}},
            {"id": "rum", "name": "Rum", "exe": ["rum.exe"], "mods_dirs": ["{root}/mods"], "play": {"path": "{root}/Rum.exe"}, "detect": {"files_near_exe": ["../Rum.exe"]}}]});
        let all = parse(&v);
        let d = std::env::temp_dir().join(format!("mangrove-alike-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for f in ["one/launch.exe", "one/app/gin.exe", "two/gin.exe", "two/gin-launcher.exe", "three/Rum.exe", "three/bin/rum.exe", "five/launch.exe", "five/a/b/gin.exe", "six/other.exe", "six/gin/gin.exe", "four/ale.exe", "four/ale-launcher.exe"] {
            write(&d.join(f), "x");
        }
        // The listed one, whose launcher lies a folder higher. Either program may be picked.
        for f in ["one/app/gin.exe", "one/launch.exe"] {
            let r = find(&all, &d.join(f));
            assert_eq!((&*r.kind.id, r.exe.exists() && r.exe.ends_with("app/gin.exe"), r.launcher()), ("gin", true, Some(d.join("one").join("launch.exe"))), "{f}");
        }
        // Another one of that name brings its own launcher, and is not taken for it.
        for f in ["two/gin.exe", "two/gin-launcher.exe"] {
            let r = find(&all, &d.join(f));
            assert_eq!((&*r.kind.id, &*r.kind.name, r.exe.ends_with("two/gin.exe")), ("", "gin", true), "{f}");
            assert_eq!(r.launcher(), Some(d.join("two").join("gin-launcher.exe")));
            assert!(r.owns("gin-launcher.exe") && r.owns("Gin-mods.exe") && !r.owns("ginger.exe") && !r.owns("gin-fix.dll"));
        }
        // The launcher has the same name as the program in the folder below it.
        let r = find(&all, &d.join("three/Rum.exe"));
        assert_eq!((&*r.kind.id, r.exe.ends_with("bin/rum.exe"), r.launcher()), ("rum", true, Some(d.join("three").join("Rum.exe"))));
        assert_eq!(r.mods, d.join("three").join("mods"));
        assert!(find(&all, &d.join("five/launch.exe")).exe.ends_with("a/b/gin.exe"));
        // Not a launcher, so the runner next to it has nothing to do with it.
        assert!(find(&all, &d.join("six/other.exe")).exe.ends_with("six/other.exe"));
        // Nobody lists this one, and its launcher was picked.
        let r = find(&all, &d.join("four/ale-launcher.exe"));
        assert_eq!((&*r.kind.name, r.exe.ends_with("four/ale.exe")), ("ale", true));
        fs::remove_dir_all(d).unwrap();
    }
}
