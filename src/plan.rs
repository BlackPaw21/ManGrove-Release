//! Where the files of a download belong.

use crate::core::{Res, base, clean, ext};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// One of aVIary's install rules: files matching `from` go below `to`.
#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Rule {
    pub from: String,
    pub to: String,
}

#[derive(Default, Debug, PartialEq)]
pub struct Plan {
    /// File in the download, and its place below the runner's folder.
    pub puts: Vec<(String, String)>,
    /// Programs and scripts for Windows that were left out.
    pub programs: Vec<String>,
    /// Folders holding different versions of the same files, when the user has to choose one.
    pub choices: Vec<String>,
}

/// The files that can hold a mod.
pub const TYPES: [&str; 7] = ["zip", "7z", "rar", "dll", "asi", "luau", "lua"];
const ROOTS: [&str; 4] = ["mods", "plugins", "scripts", "packages"];
const PROGRAMS: [&str; 12] = ["exe", "msi", "bat", "cmd", "ps1", "vbs", "js", "jar", "com", "scr", "lnk", "reg"];
const ASIDE: [&str; 13] = ["source", "src", "docs", "doc", "installer", "install", "sdk", "test", "tests", "screenshots", "licenses", "examples", "__macosx"];
/// VISE's own parts and other stand-in system files. Copies packed into a mod would break the real ones.
const NOT_YOURS: [&str; 10] =
    ["xinput1_4.dll", "xinput1_3.dll", "vise_core.dll", "vicehook.dll", "winmm.dll", "dinput8.dll", "version.dll", "dxgi.dll", "d3d12.dll", "sdl3.dll"];

pub fn is_program(f: &str) -> bool {
    PROGRAMS.contains(&&*ext(f))
}

/// `{exe}/plugins/` as aVIary writes it, as a path below the runner's folder.
pub fn place(to: &str) -> Res<String> {
    let rel = to.replace("{mods}", "mods").replace("{exe}/", "");
    if rel.contains(['{', '}']) { Err(format!("Unknown folder in the install rules: {to}")) } else { Ok(rel) }
}

pub fn by_rules(files: &[String], rules: &[Rule]) -> Res<Plan> {
    let mut p = Plan::default();
    for r in rules {
        let (to, mut hit) = (place(&r.to)?, false);
        for f in files {
            let rest = match r.from.strip_suffix("**") {
                Some(dir) => f.strip_prefix(dir),
                None => glob(&r.from, f).then(|| base(f)),
            };
            if let Some(rest) = rest {
                hit = true;
                let rel = if to.is_empty() || to.ends_with('/') { format!("{to}{rest}") } else { to.clone() };
                // Rules overlap: a folder, then one file of it with a flag.
                if !p.puts.iter().any(|x| x.1.eq_ignore_ascii_case(&rel)) {
                    p.puts.push((f.clone(), rel));
                }
            }
        }
        if !hit {
            return Err(format!("The install rules name {}, which is not in the download.", r.from));
        }
    }
    Ok(p)
}

/// `*` stands for anything within one folder.
fn glob(pat: &str, s: &str) -> bool {
    match pat.split_once('*') {
        None => pat == s,
        Some((head, tail)) => s.strip_prefix(head).is_some_and(|rest| {
            (0..=rest.len()).filter(|i| rest.is_char_boundary(*i)).take_while(|i| !rest[..*i].contains('/')).any(|i| glob(tail, &rest[i..]))
        }),
    }
}

/// Without rules: the archive's own `mods`, `plugins` and `scripts` folders, else the file types.
/// `own` are the words that name the chosen runner.
pub fn guess(files: &[String], choice: Option<&str>, own: &[String]) -> Plan {
    let mut p = Plan::default();
    // Which top folder a file came from, to tell versions apart that hold the same file.
    let mut found: Vec<(String, String, String)> = vec![];
    let libs: BTreeSet<String> = files.iter().filter(|f| ["dll", "asi"].contains(&&*ext(f))).map(|f| stem(f)).collect();
    // Resource packs for online servers hold scripts too, but runners and VISE cannot load those.
    let packs: Vec<&str> = files.iter().filter_map(|f| f.strip_suffix("resource.toml").or(f.strip_suffix("fxmanifest.lua"))).collect();
    for f in files {
        if packs.iter().any(|d| f.starts_with(d)) {
            continue;
        }
        let parts: Vec<&str> = f.split('/').collect();
        let dirs = &parts[..parts.len() - 1];
        let root = dirs.iter().position(|d| ROOTS.contains(&&*d.to_lowercase()));
        let head = &dirs[..root.unwrap_or(dirs.len())];
        if head.iter().any(|d| d.starts_with('.') || ASIDE.contains(&&*d.to_lowercase())) {
            continue;
        }
        if NOT_YOURS.contains(&&*base(f).to_lowercase()) {
            continue;
        }
        if is_program(f) {
            p.programs.push(base(f).into());
            continue;
        }
        let rel = match (root, &*ext(f)) {
            (Some(i), _) => format!("{}/{}", dirs[i].to_lowercase(), parts[i + 1..].join("/")),
            (None, "asi") => format!("plugins/{}", base(f)),
            (None, "dll") => format!("mods/{}", base(f)),
            (None, "luau" | "lua") => format!("scripts/{}", base(f)),
            // Settings go beside the library they are named after.
            (None, "ini" | "toml" | "json" | "cfg") if libs.contains(&stem(f)) => {
                let asi = files.iter().any(|l| ext(l) == "asi" && stem(l) == stem(f));
                format!("{}/{}", if asi { "plugins" } else { "mods" }, base(f))
            }
            _ => continue,
        };
        // Every archive has these, and nobody needs them in a loader folder.
        let paper = ["readme", "license", "licence", "changelog"].iter().any(|w| stem(f).starts_with(w));
        if clean(&rel) && !paper {
            found.push((head.join("/"), f.clone(), rel));
        }
    }
    let mut by_rel: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for (head, _, rel) in &found {
        by_rel.entry(rel.to_lowercase()).or_default().insert(head);
    }
    let clash: BTreeSet<&str> = by_rel.values().filter(|h| h.len() > 1).flatten().copied().collect();
    let chosen = choice.or_else(|| {
        let ours: Vec<_> = clash.iter().filter(|h| own.iter().any(|w| h.to_lowercase().contains(w))).copied().collect();
        if let [one] = ours[..] { Some(one) } else { None }
    });
    if !clash.is_empty() && chosen.is_none_or(|c| !clash.contains(c)) {
        p.choices = clash.iter().map(|s| s.to_string()).collect();
        return p;
    }
    p.puts = found.iter().filter(|(h, ..)| !clash.contains(&**h) || chosen == Some(h)).map(|(_, f, r)| (f.clone(), r.clone())).collect();
    p
}

fn stem(f: &str) -> String {
    let b = base(f).to_lowercase();
    b.rsplit_once('.').map_or(b.clone(), |x| x.0.into())
}

/// "Mod-1.2.zip" and "Mod-1.3.zip" are the same file of two releases.
pub fn same_file(a: &str, b: &str) -> bool {
    let key = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphabetic()).collect::<String>();
    key(a) == key(b)
}

/// Which file of a release to take. Several left means the user has to say.
pub fn pick<'a>(names: &[&'a str], last: &str, own: &[String]) -> Vec<&'a str> {
    let bad = ["linux", "macos", "source", "src", "symbols", "pdb", "debug", "steamdeck", "ps4", "ps5", "build-assets", "arm64", "aarch64"];
    let fits = |n: &&&str| TYPES.contains(&&*ext(n)) && !bad.iter().any(|b| n.to_lowercase().contains(b));
    let all: Vec<&str> = names.iter().filter(fits).copied().collect();
    let only = |v: Vec<&'a str>| if v.len() == 1 { Some(v) } else { None };
    let with = |f: &dyn Fn(&str) -> bool| all.iter().filter(|n| f(n)).copied().collect::<Vec<_>>();
    // Somebody chose a file before, and it is not here. Guessing could swap one variant for another.
    if !last.is_empty() && !all.iter().any(|n| same_file(n, last)) {
        return all;
    }
    only(with(&|n| same_file(n, last)))
        .or_else(|| only(with(&|n| own.iter().any(|w| n.to_lowercase().contains(w)))))
        .or_else(|| only(with(&|n| ext(n) == "zip")))
        .or_else(|| only(with(&|n| n.to_lowercase().contains("windows"))))
        .unwrap_or(all)
}
