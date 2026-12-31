//! Which mods of one runner can go to another, and why not.

use crate::{
    cli::item_of,
    core::{Mod, State, VISE, allowed, placed},
    flow::{self, against},
    runner::{Kind, Runner},
    sources::Item,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fit {
    /// Somebody reported that it works there.
    Works,
    /// It works on a runner with the same base.
    Likely,
    Unknown,
    /// Something speaks against it. The user may still try.
    Doubt,
    Never,
    There,
}

pub struct Line {
    pub id: String,
    pub name: String,
    pub fit: Fit,
    pub why: String,
    pub take: bool,
    /// The author makes one file for each runner, so this one has to be downloaded again.
    pub fetch: bool,
    /// Mods in this list that it does not work without.
    needs: Vec<String>,
}

impl Line {
    pub fn can(&self) -> bool {
        !matches!(self.fit, Fit::Never | Fit::There)
    }
}

struct Trip<'a> {
    from: &'a Runner,
    mine: BTreeMap<String, Mod>,
    /// The other runner and its mods.
    to: State,
    kinds: &'a [Kind],
    list: &'a [Item],
}

/// Checks every mod of `from` against `to` and the mods that are there.
pub fn check(st: &State, from: &Runner, to: &Runner, kinds: &[Kind], list: &[Item]) -> Vec<Line> {
    let t = Trip { from, mine: st.mods_of(from), to: State { runner: to.clone(), mods: st.mods_of(to), ..Default::default() }, kinds, list };
    let line = |(id, m): (&String, &Mod)| {
        let it = item_of(list, id, m);
        let special = |r: &Runner| r.words().iter().any(|w| m.asset.to_lowercase().contains(w));
        let fetch = special(from) && !special(to);
        let needs = t.needs(id, m, &it).into_iter().map(|n| n.0).filter(|n| t.mine.contains_key(n) && !t.to.mods.contains_key(n)).collect();
        let (fit, why) = t.fit(id, m, &it, fetch).unwrap_or_else(|why| (Fit::Never, why));
        Line { id: id.clone(), name: format!("{} {}", m.name, m.tag).trim().into(), take: matches!(fit, Fit::Works | Fit::Likely), fit, why, fetch, needs }
    };
    let mut all: Vec<Line> = t.mine.iter().map(line).collect();
    // Without what it needs, a mod only takes up space there.
    for n in 0..all.len() {
        for (fit, but) in [(Fit::Doubt, "something speaks against that one"), (Fit::Never, "that one cannot go there")] {
            let lost = all[n].needs.iter().find_map(|id| all.iter().find(|l| l.id == *id && l.fit == fit)).map(|l| l.name.clone());
            if let Some(lost) = lost.filter(|_| all[n].can()) {
                (all[n].fit, all[n].why, all[n].take) = (fit, format!("It needs {lost}, and {but}."), false);
            }
        }
    }
    all.sort_by_key(|l| (l.id != VISE, l.name.to_lowercase()));
    pull(&mut all);
    all
}

/// Ticks what the ticked ones need.
pub fn pull(all: &mut [Line]) {
    while let Some(id) = all.iter().filter(|l| l.take).flat_map(|l| &l.needs).find(|id| all.iter().any(|l| l.id == **id && l.can() && !l.take)).cloned() {
        all.iter_mut().find(|l| l.id == id).unwrap().take = true;
    }
}

fn scripts(m: &Mod) -> bool {
    m.files.keys().any(|f| f.starts_with("plugins/") || f.starts_with("scripts/"))
}

impl Trip<'_> {
    /// The mods it does not work without, by id and name. VISE brings ViceHook along.
    fn needs(&self, id: &str, m: &Mod, it: &Item) -> Vec<(String, String)> {
        let vise = || (VISE.to_string(), "VISE".to_string());
        // An installed mod keeps the id it was installed under.
        let here = |i: &Item| self.mine.keys().chain(self.to.mods.keys()).find(|id| i.is(id)).cloned();
        let named = |card: &String| match self.list.iter().find(|i| i.card.as_ref().is_some_and(|c| c.id == *card)) {
            Some(i) if card != "vicehook" || here(i).is_some() => (here(i).unwrap_or(i.id.clone()), i.name.clone()),
            _ if card == "vicehook" || card == "vise" => vise(),
            _ => (card.clone(), card.clone()),
        };
        // Without a review its page tells. What no site lists may well be the runner.
        let told = if it.card.is_some() { vec![] } else { flow::needs(it, self.list) };
        let told = told.iter().filter_map(|(name, i)| i.map(|i| if name == "ViceHook" && here(i).is_none() { vise() } else { (here(i).unwrap_or(i.id.clone()), i.name.clone()) }));
        let mut all: Vec<_> = it.card.iter().flat_map(|c| &c.needs).map(named).chain(told).chain(scripts(m).then(vise)).collect();
        all.retain(|n| n.0 != id);
        all
    }

    /// An error is what makes it impossible.
    fn fit(&self, id: &str, m: &Mod, it: &Item, fetch: bool) -> Result<(Fit, String), String> {
        let (from, to, home, name) = (self.from, &self.to.runner, &self.from.kind.name, &self.to.runner.kind.name);
        if let Some(o) = self.to.mods.get(id) {
            let other = if o.tag.is_empty() { "your own file" } else { &o.tag };
            return Ok((Fit::There, if o.tag == m.tag { "Already there.".into() } else { format!("Already there, as {other}.") }));
        }
        let path = |r: &Runner, f: &str| r.at(f).to_string_lossy().to_lowercase();
        if m.files.keys().any(|f| path(from, f) == path(to, f)) {
            return Ok((Fit::There, "Both runners load the same folder.".into()));
        }
        if id == VISE {
            if !to.takes_vise() {
                return Err(format!("Its installer does not work with {name}."));
            }
        } else {
            if m.own_installer {
                return Err(format!("Its own installer has to add it to {name}."));
            }
            if m.files.keys().any(|f| placed(from, f).is_none()) {
                return Err(format!("Some of its files are missing in {home}. Reinstall it there first."));
            }
            if m.files.keys().any(|f| !to.takes(f)) {
                return Err(format!("{name} only loads its mods folder, and this one needs others."));
            }
            if scripts(m) && !to.takes_vise() {
                return Err(format!("It needs VISE, whose installer does not work with {name}."));
            }
            for f in m.files.keys() {
                allowed(to, f)?;
                if let Some((_, o)) = self.to.owner(f, id) {
                    return Err(format!("{} already uses {f} there.", o.name));
                }
                if !f.contains('/') && to.at(f).is_file() {
                    return Err(format!("{name} already has a file {f}."));
                }
            }
            if fetch && flow::by_hand(it, m) {
                return Err(format!("This file was made for {home}. Get the one for {name} from its page."));
            }
        }
        if let Some((_, o)) = self.to.mods.iter().find(|(o, _)| self.list.iter().any(|i| i.is(o) && against(it, i))) {
            return Ok((Fit::Doubt, format!("It does not work together with {}, which is there.", o.name)));
        }
        if let Some((_, n)) = self.needs(id, m, it).iter().find(|(n, _)| !self.mine.contains_key(n) && !self.to.mods.contains_key(n)) {
            return Ok((Fit::Doubt, format!("It needs {n}, which is on neither runner.")));
        }
        let base = to.family(self.kinds);
        let there = |k: &&Kind| !base.is_empty() && k.family == base && [&k.id, &k.name.to_lowercase()].iter().any(|n| it.works.get(*n) == Some(&true));
        let (fit, mut why) = match (to.works(it, self.kinds), self.kinds.iter().find(there)) {
            (Some(true), _) => (Fit::Works, format!("Reported to work on {name}.")),
            (Some(false), _) => (Fit::Doubt, format!("Reported not to work on {name}.")),
            (None, Some(k)) => (Fit::Likely, format!("Reported to work on {}, which has the same base as {name}.", k.name)),
            _ if !base.is_empty() && base == from.family(self.kinds) => (Fit::Likely, format!("No reports yet, but {name} and {home} have the same base.")),
            _ => (Fit::Unknown, format!("No reports for {name} yet, and nothing says that it has the same base as {home}.")),
        };
        if fetch {
            why += &format!(" The file for {name} is downloaded.");
        }
        Ok((fit, why))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        runner::{find, parse},
        sources::Card,
        tests::{fake, write},
    };

    #[test]
    fn every_mod_is_checked_against_the_other_runner() {
        let kinds = parse(&serde_json::json!({"builds": [
            {"id": "demo", "name": "Demo", "exe": ["demo.exe"], "mods_dirs": ["{exe}/mods"], "family": "one"},
            {"id": "kin", "name": "Kin", "exe": ["kin.exe"], "mods_dirs": ["{exe}/mods"], "family": "one"},
            {"id": "far", "name": "Far", "exe": ["far.exe"], "mods_dirs": ["{exe}/mods"], "family": "two"},
            {"id": "lean", "name": "Lean", "exe": ["lean.exe"], "mods_dirs": ["{exe}/mods"], "family": "one", "exe_files": false}]}));
        let mut f = fake("carry-check");
        let run = |d: &str| {
            let p = f.dir.join(d);
            write(&p, "x");
            find(&kinds, &p)
        };
        let (kin, far, lean, fork) = (run("k/kin.exe"), run("f/far.exe"), run("l/lean.exe"), run("o/demo.exe"));
        assert_eq!(Runner { kind: Kind { id: String::new(), ..fork.kind.clone() }, ..fork.clone() }.family(&kinds), "one", "an unlisted one goes by its program's name");
        let home = find(&kinds, &f.c.st.runner.exe);
        assert_eq!(home.kind.id, "demo");
        f.c.st.runner = home.clone();
        std::fs::remove_file(home.at("xinput1_4.dll")).unwrap();
        let mut add = |id: &str, files: &[&str], m: Mod| {
            let puts = f.puts(&files.iter().map(|x| (*x, "text")).collect::<Vec<_>>());
            f.c.install(id, Mod { name: id.into(), tag: "v1".into(), ..m }, &puts).unwrap();
        };
        for (id, file) in [("plain", "mods/plain.dll"), ("good", "mods/good.dll"), ("bad", "mods/bad.dll"), ("foe", "mods/foe.dll"), ("lost", "mods/lost.dll"), ("taken", "mods/taken.dll"), ("asks", "mods/asks.dll"), ("wants", "mods/wants.dll"), ("script", "scripts/s.luau"), ("same", "mods/same.dll"), ("page", "mods/page.dll"), ("hook", "mods/hook.dll")] {
            add(id, &[file], Mod::default());
        }
        add("made", &["mods/made.dll"], Mod { asset: "made-demo.zip".into(), repo: "a/made".into(), forge: "github".into(), ..Default::default() });
        add("only", &["mods/only.dll"], Mod { asset: "only-demo.zip".into(), ..Default::default() });
        add(VISE, &["vise_core.dll", "xinput1_4.dll"], Mod::default());
        std::fs::remove_file(home.at("mods/lost.dll")).unwrap();
        let item = |id: &str, works: &[(&str, bool)], card: Option<Card>| Item { id: id.into(), name: id.into(), works: works.iter().map(|w| (w.0.into(), w.1)).collect(), card, ..Default::default() };
        let card = |id: &str, needs: &[&str], conflicts: &[&str]| Some(Card { id: id.into(), needs: needs.iter().map(|s| s.to_string()).collect(), conflicts: conflicts.iter().map(|s| s.to_string()).collect(), ..Default::default() });
        let list = [
            item("good", &[("kin", true), ("far", true)], None), item("bad", &[("kin", false), ("far", true)], None), item("foe", &[], card("c-foe", &[], &[])), item("rival", &[], card("c-rival", &[], &["c-foe"])),
            item("asks", &[], card("c-asks", &["c-good2"], &[])), item("wants", &[], card("c-wants", &["vicehook", "c-foe"], &[])), Item { repo: "a/made".into(), forge: "github".into(), ..item("made", &[], None) },
            // What only their pages say.
            Item { needs: vec![(String::new(), "Some runner".into()), ("two".into(), "Two".into())], ..item("page", &[], None) }, item("two", &[], None),
            Item { needs: vec![(String::new(), "ViceHook 0.20.0".into())], ..item("hook", &[], None) }, item("github:0x000null/vicehook", &[], None),
        ];
        let there = [("rival", "mods/rival.dll"), ("squat", "mods/taken.dll"), ("same", "mods/same.dll")];
        let there = there.map(|(id, file)| (id.to_string(), Mod { name: id.into(), tag: "v2".into(), files: [(file.to_string(), String::new())].into(), ..Default::default() }));
        f.c.st.others.push(crate::core::Other { runner: kin.clone(), mods: there.into() });

        let see = |to: &Runner| check(&f.c.st, &home, to, &kinds, &list).into_iter().map(|l| (l.id.clone(), l)).collect::<BTreeMap<_, _>>();
        let k = see(&kin);
        let is = |id: &str, fit: Fit, take: bool, why: &str| assert!((k[id].fit, k[id].take) == (fit, take) && k[id].why.contains(why), "{id}: {:?} {} {}", k[id].fit, k[id].take, k[id].why);
        is("plain", Fit::Likely, true, "Kin and Demo have the same base");
        is("good", Fit::Works, true, "Reported to work on Kin");
        is("bad", Fit::Doubt, false, "Reported not to work on Kin");
        is("foe", Fit::Doubt, false, "together with rival");
        is("wants", Fit::Doubt, false, "It needs foe v1, and something speaks against that one");
        is("lost", Fit::Never, false, "missing in Demo");
        is("taken", Fit::Never, false, "squat already uses mods/taken.dll there");
        is("asks", Fit::Doubt, false, "needs c-good2, which is on neither");
        is("script", Fit::Likely, true, "same base");
        is("page", Fit::Doubt, false, "needs two, which is on neither");
        is("hook", Fit::Likely, true, "same base");
        is("same", Fit::There, false, "Already there, as v2");
        is("made", Fit::Likely, true, "The file for Kin is downloaded");
        is("only", Fit::Never, false, "made for Demo");
        is(VISE, Fit::Likely, true, "same base");
        assert!(k["made"].fetch && !k["plain"].fetch && !k["same"].can() && k["bad"].can());

        // Another base: nobody knows, so nothing is ticked. What a ticked mod needs is ticked with it.
        let mut far_ = check(&f.c.st, &home, &far, &kinds, &list);
        assert_eq!(far_[0].id, VISE);
        assert_eq!(far_.iter().filter(|l| l.take).map(|l| &*l.id).collect::<Vec<_>>(), ["bad", "good"]);
        far_.iter_mut().find(|l| l.id == "wants").unwrap().take = true;
        pull(&mut far_);
        assert_eq!(far_.iter().filter(|l| l.take).map(|l| &*l.id).collect::<Vec<_>>(), [VISE, "bad", "foe", "good", "wants"]);

        let l = see(&lean);
        assert!([VISE, "script", "wants"].iter().all(|id| l[*id].fit == Fit::Never) && l["plain"].fit == Fit::Likely);
        assert!(l["wants"].why.contains("that one cannot go there") && l["script"].why.contains("only loads its mods folder"));
        // The same folder under another program.
        write(&home.dir().join("kin.exe"), "x");
        assert!(see(&find(&kinds, &home.dir().join("kin.exe"))).values().all(|l| l.fit == Fit::There && !l.take));
    }
}
