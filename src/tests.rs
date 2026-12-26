use crate::{core::*, net, plan::*};
use std::{fs, io::Write, os::windows::fs::OpenOptionsExt, path::PathBuf};

pub struct Fake {
    pub dir: PathBuf,
    pub c: Core,
}
impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub fn fake(name: &str) -> Fake {
    let dir = std::env::temp_dir().join(format!("mangrove-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let v = dir.join("demo");
    for (f, t) in [("demo.exe", "x"), ("xinput1_4.dll", "own"), ("mods/old.dll", "stray"), ("data/T1/saves/a/s1", "save one"), ("data/T1/settings.ini", "s")] {
        write(&v.join(f), t);
    }
    let mut c = Core::open(dir.join("home")).unwrap();
    c.st.runner = crate::runner::find(&[], &v.join("demo.exe"));
    c.save().unwrap();
    Fake { dir, c }
}
pub fn write(p: &std::path::Path, t: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, t).unwrap();
}
impl Fake {
    pub fn puts(&self, files: &[(&str, &str)]) -> Vec<(PathBuf, String)> {
        let n = self.dir.join(format!("stage{}", fs::read_dir(&self.dir).unwrap().count()));
        files.iter().map(|(rel, t)| { write(&n.join(rel), t); (n.join(rel), rel.to_string()) }).collect()
    }
    pub fn at(&self, rel: &str) -> Option<String> {
        fs::read_to_string(self.c.st.runner.at(rel)).ok()
    }
    /// Mangrove closed and opened again. Only one can be open.
    fn reopen(&mut self) {
        let home = self.c.home.clone();
        self.c = Core::open(self.dir.join("elsewhere")).unwrap();
        self.c = Core::open(home).unwrap();
    }
    /// Another program has this file open, as virus scanners and helper programs do.
    fn hold(&self, rel: &str) -> fs::File {
        fs::OpenOptions::new().read(true).share_mode(1).open(self.c.st.runner.at(rel)).unwrap()
    }
    fn tree(&self) -> Vec<(String, String)> {
        walk(&self.c.st.runner.dir()).into_iter().map(|f| (f.clone(), self.at(&f).unwrap())).collect()
    }
}
pub fn m(tag: &str) -> Mod {
    Mod { name: "Fast".into(), tag: tag.into(), ..Default::default() }
}

#[test]
fn install_update_switch_undo_remove() {
    let mut f = fake("life");
    let clean_tree = f.tree();
    let one = f.puts(&[("plugins/fast.asi", "v1"), ("plugins/fast.ini", "speed=1"), ("plugins/fast/a.png", "pic")]);
    f.c.install("x", m("v1"), &one).unwrap();
    assert_eq!(f.c.is_on("x"), Some(true));
    let v1 = f.tree();

    // Off moves only what loads, the way VISE does it.
    f.c.set_on("x", false).unwrap();
    assert_eq!((f.at("plugins/fast.asi"), f.at("plugins/.disabled/fast.asi")), (None, Some("v1".into())));
    assert_eq!((f.c.is_on("x"), f.c.missing("x").len()), (Some(false), 0));

    // An update keeps it off, keeps edited settings, and drops files the new version no longer has.
    write(&f.c.st.runner.at("plugins/fast.ini"), "speed=9");
    let edited = f.tree();
    let two = f.puts(&[("plugins/fast.asi", "v2"), ("plugins/fast.ini", "speed=1 more"), ("scripts/fast.luau", "new")]);
    let notes = f.c.install("x", m("v2"), &two).unwrap();
    assert!(notes[0].contains("fast.ini"), "{notes:?}");
    assert_eq!(f.at("plugins/.disabled/fast.asi").unwrap(), "v2");
    assert_eq!(f.at("scripts/.disabled/fast.luau").unwrap(), "new");
    assert_eq!((f.at("plugins/fast.ini").unwrap(), f.at("plugins/fast/a.png")), ("speed=9".into(), None));
    assert_eq!(f.c.is_on("x"), Some(false));

    // Undo also works after the mod was switched the other way.
    f.c.set_on("x", true).unwrap();
    let h = f.c.history();
    assert_eq!(h[0].what, "Updated Fast from v1 to v2");
    assert!(f.c.undo(&h[1].dir).is_err(), "only the newest change can be undone");
    f.c.undo(&h[0].dir).unwrap();
    assert_eq!(f.tree(), edited);
    assert_eq!(f.c.st.mods["x"].tag, "v1");

    write(&f.c.st.runner.at("plugins/fast.ini"), "speed=1");
    f.c.set_on("x", true).unwrap();
    f.c.uninstall("x").unwrap();
    assert_eq!(f.tree(), clean_tree);
    let h = f.c.history();
    f.c.undo(&h[0].dir).unwrap();
    assert_eq!(f.tree(), v1);
}

#[test]
fn refuses_what_is_not_ours() {
    let mut f = fake("refuse");
    let before = f.tree();
    for bad in ["demo.exe", "data/T1/saves/a/s1", "Data/x", "xinput1_4.dll", "../x.dll", "mods/../demo.exe", "mods/a:b.dll", "mods/x.dll.", "/mods/x.dll"] {
        let src = f.dir.join("src.bin");
        write(&src, "evil");
        assert!(f.c.install("x", m("1"), &[(src, bad.into())]).is_err(), "{bad}");
    }
    let p = f.puts(&[("mods/one.dll", "1")]);
    f.c.install("a", m("1"), &p).unwrap();
    let clash = f.puts(&[("mods/ONE.dll", "2"), ("mods/two.dll", "2")]);
    assert!(f.c.install("b", m("1"), &clash).unwrap_err().contains("already uses"));
    f.c.uninstall("a").unwrap();
    assert_eq!(f.tree(), before);
    assert_eq!(f.c.strays(), ["mods/old.dll"]);
}

#[test]
fn a_failed_or_interrupted_change_is_put_back() {
    let mut f = fake("crash");
    let p = f.puts(&[("mods/a.dll", "1"), ("mods/z.dll", "1")]);
    f.c.install("x", m("1"), &p).unwrap();
    let before = f.tree();

    // A folder where a file should go makes the second write fail.
    fs::create_dir_all(f.c.st.runner.at("mods/b.dll/x")).unwrap();
    let p = f.puts(&[("mods/a.dll", "2"), ("mods/b.dll", "2")]);
    let e = f.c.install("x", m("2"), &p).unwrap_err();
    assert!(e.contains("Nothing was changed"), "{e}");
    fs::remove_dir_all(f.c.st.runner.at("mods/b.dll")).unwrap();
    assert_eq!((f.tree(), f.c.st.mods["x"].tag.as_str()), (before.clone(), "1"));

    // Power cut in the middle: the record exists but says it is not done.
    let p = f.puts(&[("mods/a.dll", "3"), ("mods/new.dll", "3")]);
    f.c.install("x", m("3"), &p).unwrap();
    let rec = f.c.history()[0].dir.join("undo.json");
    let t = fs::read_to_string(&rec).unwrap().replace("\"done\": true", "\"done\": false");
    fs::write(&rec, t).unwrap();
    write(&f.c.st.runner.at("mods/new.dll.mangrove-new"), "half a file");
    f.reopen();
    assert_eq!((f.tree(), f.c.st.mods["x"].tag.as_str()), (before.clone(), "1"));

    // The folder of a finished rollback could not be cleared: that must not stop the next start.
    let left = f.c.home.join("undo/1-0-x/files/mods");
    fs::create_dir_all(&left).unwrap();
    f.reopen();
    assert!(!left.exists());
    assert_eq!(f.tree(), before);
}

#[test]
fn a_locked_file_leaves_nothing_half_done() {
    let mut f = fake("locked");
    let p = f.puts(&[("mods/a.dll", "1"), ("mods/b.dll", "1")]);
    f.c.install("x", m("1"), &p).unwrap();
    let before = f.tree();
    let two = f.puts(&[("mods/a.dll", "2"), ("mods/b.dll", "2")]);

    // The second file is in use, so the first goes back, and the locked one needs no writing.
    let held = f.hold("mods/b.dll");
    let e = f.c.install("x", m("2"), &two).unwrap_err();
    assert!(e.contains("Nothing was changed"), "{e}");
    assert_eq!((f.tree(), f.c.st.mods["x"].tag.as_str()), (before.clone(), "1"));
    drop(held);
    f.c.install("x", m("2"), &two).unwrap();
    f.reopen();
    assert_eq!((f.at("mods/a.dll").unwrap(), f.at("mods/b.dll").unwrap()), ("2".into(), "2".into()), "an old rollback must not undo a later install");

    // An undo that is stopped halfway is finished before the next change.
    let dir = f.c.history()[0].dir.clone();
    let held = f.hold("mods/b.dll");
    assert!(f.c.undo(&dir).unwrap_err().contains("before the next change"));
    drop(held);
    f.reopen();
    assert_eq!((f.tree(), f.c.st.mods["x"].tag.as_str()), (before, "1"));
}

#[test]
fn read_only_files_are_no_obstacle() {
    let mut f = fake("readonly");
    let p = f.puts(&[("mods/a.dll", "1")]);
    let lock = |p: &std::path::Path| {
        let mut m = fs::metadata(p).unwrap().permissions();
        m.set_readonly(true);
        fs::set_permissions(p, m).unwrap();
    };
    lock(&p[0].0);
    f.c.install("x", m("1"), &p).unwrap();
    lock(&f.c.st.runner.at("mods/a.dll"));
    let two = f.puts(&[("mods/a.dll", "2")]);
    f.c.install("x", m("2"), &two).unwrap();
    lock(&f.c.st.runner.at("mods/a.dll"));
    let dir = f.c.history()[0].dir.clone();
    f.c.undo(&dir).unwrap();
    assert_eq!(f.at("mods/a.dll").unwrap(), "1");
    lock(&f.c.st.runner.at("mods/a.dll"));
    f.c.uninstall("x").unwrap();
    assert_eq!(f.at("mods/a.dll"), None);
}

#[test]
fn undo_respects_other_mods_and_the_users_choice() {
    let mut f = fake("undo");
    let (one, two) = (f.puts(&[("mods/a.dll", "1")]), f.puts(&[("mods/a.dll", "2")]));
    f.c.install("x", m("v1"), &one).unwrap();
    f.c.uninstall("x").unwrap();
    f.c.install("fork", m("v1"), &two).unwrap();
    let removal = f.c.history().into_iter().find(|u| u.id == "x").unwrap().dir;
    assert!(f.c.undo(&removal).unwrap_err().contains("Remove it first"));
    assert_eq!(f.at("mods/a.dll").unwrap(), "2");
    f.c.uninstall("fork").unwrap();
    f.c.undo(&removal).unwrap();
    assert_eq!(f.at("mods/a.dll").unwrap(), "1");

    // Undoing an update keeps the old version, or the next start would install the update again.
    f.c.install("x", m("v2"), &two).unwrap();
    let dir = f.c.history()[0].dir.clone();
    assert!(f.c.undo(&dir).unwrap().contains("Keep this version"));
    assert!(f.c.st.mods["x"].hold);
}

#[test]
fn copies_that_somebody_switched_off_are_kept_for_undo() {
    let mut f = fake("twins");
    write(&f.c.st.runner.at("mods/disabled/a.dll"), "theirs");
    let before = f.tree();
    let p = f.puts(&[("mods/a.dll", "1")]);
    let notes = f.c.install("x", m("1"), &p).unwrap();
    assert!(notes[0].contains("switched-off"), "{notes:?}");
    assert_eq!((f.c.is_on("x"), f.at("mods/a.dll"), f.at("mods/disabled/a.dll")), (Some(true), Some("1".into()), None));
    f.c.set_on("x", false).unwrap();
    let dir = f.c.history()[0].dir.clone();
    f.c.undo(&dir).unwrap();
    assert_eq!(f.tree(), before);
}

#[test]
fn a_runner_with_switches_of_its_own() {
    let mut f = fake("switches");
    let p = f.puts(&[("mods/a.dll", "1"), ("mods/a.ini", "i")]);
    f.c.install("x", m("1"), &p).unwrap();
    let (live, off) = (f.c.st.runner.at("mods/a.dll"), f.c.st.runner.at("mods/disabled/a.dll"));
    // Its launcher switches the mod off. That is off, not missing, and an update leaves one copy that is still off.
    fs::create_dir_all(off.parent().unwrap()).unwrap();
    fs::rename(&live, &off).unwrap();
    assert_eq!((f.c.is_on("x"), f.c.missing("x").len(), f.c.strays()), (Some(false), 0, vec!["mods/old.dll".to_string()]));
    let p = f.puts(&[("mods/a.dll", "2"), ("mods/a.ini", "i")]);
    f.c.install("x", m("2"), &p).unwrap();
    assert_eq!((f.at("mods/a.dll"), f.at("mods/disabled/a.dll")), (None, Some("2".into())));
    f.c.set_on("x", true).unwrap();
    assert_eq!((f.at("mods/a.dll"), off.exists()), (Some("2".into()), false));
    // The switch for all of them.
    let all = f.c.st.runner.at("mods/all-off.txt");
    assert!(!f.c.halted());
    write(&all, "off");
    assert!(f.c.halted());
    f.c.resume().unwrap();
    assert!(!f.c.halted());
    write(&all, "off");
    f.c.set_all(true).unwrap();
    assert!(!f.c.halted() && f.c.is_on("x") == Some(true));
}

#[test]
fn only_one_mangrove_at_a_time() {
    let f = fake("twice");
    assert!(Core::open(f.c.home.clone()).err().unwrap().contains("already open"));
}

#[test]
fn a_vise_install_can_be_taken_back() {
    use crate::flow::{Ready, commit};
    let mut f = fake("vise & co (אב) 100%");
    write(&f.c.st.runner.at("plugins/vise-menu.asi"), "older, unmanaged");
    let before = f.tree();
    let bundle = |name: &str, end: &str| {
        let b = f.dir.join(name);
        for (rel, t) in [("xinput1_4.dll", "vise"), ("vise_core.dll", "vise"), ("plugins/vise-menu.asi", "vise"), ("plugins/new.asi", "vise")] {
            write(&b.join(rel), t);
        }
        // Copies like the real installer, and leaves its list.
        write(&b.join("list.json"), r#"{"installed_files":["xinput1_4.dll","vise_core.dll","plugins\\vise-menu.asi","plugins/new.asi"]}"#);
        write(
            &b.join("Install-VISE.cmd"),
            &format!("@echo off\r\nif not \"%~1\"==\"--install\" exit /b 9\r\ncopy /y \"%~dp0*.dll\" \"%~2\" >nul\r\ncopy /y \"%~dp0plugins\\*\" \"%~2\\plugins\" >nul\r\necho x >\"%~2\\plugins\\unlisted.json\"\r\ncopy /y \"%~dp0list.json\" \"%~2\\.vise-install-manifest.json\" >nul\r\nexit /b {end}\r\n"),
        );
        b
    };
    let (good, bad) = (bundle("good", "0"), bundle("bad", "3"));

    // The installer copies its files and then fails: all of it goes back.
    let e = commit(&mut f.c, Ready::vise(m("0.9"), bad)).unwrap_err();
    assert!(e.contains("still running") && e.contains("Nothing was changed"), "{e}");
    assert_eq!(f.tree(), before);

    commit(&mut f.c, Ready::vise(m("0.9"), good.clone())).unwrap();
    assert_eq!((f.at("xinput1_4.dll").unwrap(), f.c.st.mods[VISE].files.len()), ("vise".into(), 4));
    let after = f.tree();
    // An update while it is off leaves it off.
    f.c.set_on(VISE, false).unwrap();
    commit(&mut f.c, Ready::vise(m("0.10"), good)).unwrap();
    assert_eq!(f.c.is_on(VISE), Some(false));
    f.c.set_on(VISE, true).unwrap();
    f.c.uninstall(VISE).unwrap();
    assert_eq!((f.at("vise_core.dll"), f.at(".vise-install-manifest.json")), (None, None));
    for _ in 0..3 {
        let dir = f.c.history()[0].dir.clone();
        f.c.undo(&dir).unwrap();
        if f.c.history().len() == 1 {
            assert_eq!(f.tree(), after);
        }
    }
    assert_eq!(f.tree(), before, "what was there before VISE came is back");
}

#[test]
fn managing_two_files_of_one_name_keeps_both() {
    let mut f = fake("adopt");
    write(&f.c.st.runner.at("scripts/old.luau"), "stray too");
    assert_eq!(f.c.strays(), ["mods/old.dll", "scripts/old.luau"]);
    f.c.adopt("local:old", m(""), &["mods/old.dll".into()]).unwrap();
    f.c.adopt("local:old", m(""), &["scripts/old.luau".into()]).unwrap();
    assert_eq!((f.c.strays().len(), f.c.st.mods["local:old"].files.len()), (0, 2));
}

#[test]
fn vise_own_menu_stays_off_while_flamingo_is_installed() {
    use crate::flow::settle;
    const LIVE: &str = "plugins/vise-menu.asi";
    const OFF: &str = "plugins/.disabled/vise-menu.asi";
    let mut f = fake("menu");
    // Where it lies: on, off.
    let menu = |f: &Fake| (f.at(LIVE), f.at(OFF));
    let (v1, v2) = (Some("1".to_string()), Some("2".to_string()));
    let vise = |f: &mut Fake, tag: &str| {
        // As the real one does: a plugin that is switched off is updated where it lies, and listed as if it were on.
        f.c.install_vise(m(tag), vec!["vise_core.dll".into(), LIVE.into()], |dir| {
            write(&dir.join("vise_core.dll"), tag);
            write(&dir.join("plugins/vise-luau.asi"), tag);
            write(&dir.join(if dir.join(OFF).is_file() { OFF } else { LIVE }), tag);
            write(&dir.join(".vise-install-manifest.json"), r#"{"installed_files":["vise_core.dll","plugins\\vise-luau.asi","plugins\\vise-menu.asi"]}"#);
            Ok(())
        })
        .unwrap()
    };
    let flamingo = |f: &mut Fake, tag: &str| {
        let p = f.puts(&[("scripts/flamingo.luau", tag)]);
        f.c.install(FLAMINGO, m(tag), &p).unwrap();
        settle(&mut f.c, &[], None, false).unwrap()
    };

    // Without Flamingo it is nobody's business, not even when somebody switched it off by hand.
    vise(&mut f, "1");
    assert_eq!((settle(&mut f.c, &[], None, false).unwrap(), menu(&f)), (String::new(), (v1.clone(), None)));
    fs::create_dir_all(f.c.st.runner.at("plugins/.disabled")).unwrap();
    fs::rename(f.c.st.runner.at(LIVE), f.c.st.runner.at(OFF)).unwrap();
    let p = f.puts(&[("mods/a.dll", "a")]);
    f.c.install("a", m("1"), &p).unwrap();
    f.c.uninstall("a").unwrap();
    assert_eq!((settle(&mut f.c, &[], None, false).unwrap(), menu(&f)), (String::new(), (None, v1.clone())));
    fs::rename(f.c.st.runner.at(OFF), f.c.st.runner.at(LIVE)).unwrap();

    // Flamingo comes: said once, also for those who settle conflicts themselves. VISE stays on and complete.
    f.c.st.leave_conflicts = true;
    assert!(flamingo(&mut f, "1").contains("VISE's own menu"));
    assert_eq!((flamingo(&mut f, "2"), menu(&f)), (String::new(), (None, v1.clone())));
    assert_eq!((f.c.is_on(VISE), f.c.missing(VISE).len(), f.c.changed(VISE).len()), (Some(true), 0, 0));
    assert!(!f.c.strays().iter().any(|s| s.contains("vise")));

    // An update and the switches leave it off, and the update can be taken back.
    vise(&mut f, "2");
    assert_eq!((menu(&f), f.c.st.mods[VISE].files.len()), ((None, v2.clone()), 3));
    let undo = |f: &mut Fake, id: &str| {
        let dir = f.c.history().into_iter().find(|u| u.id == id).unwrap().dir;
        f.c.undo(&dir).unwrap();
    };
    undo(&mut f, VISE);
    assert_eq!(menu(&f), (None, v1.clone()));
    for on in [false, true] {
        f.c.set_on(VISE, on).unwrap();
        assert_eq!((menu(&f), f.c.is_on(VISE)), ((None, v1.clone()), Some(on)));
        f.c.set_all(on).unwrap();
        assert_eq!(menu(&f), (None, v1.clone()));
    }

    // Flamingo goes: the menu is back. Undo brings Flamingo, and the menu goes again.
    f.c.uninstall(FLAMINGO).unwrap();
    assert_eq!(menu(&f), (v1.clone(), None));
    undo(&mut f, FLAMINGO);
    assert_eq!(menu(&f), (None, v1.clone()));
    // While VISE is off as a whole, its menu does not come back alone.
    f.c.set_on(VISE, false).unwrap();
    f.c.uninstall(FLAMINGO).unwrap();
    assert_eq!((menu(&f), f.c.is_on(VISE)), ((None, v1.clone()), Some(false)));
    f.c.set_on(VISE, true).unwrap();
    assert_eq!(menu(&f), (v1, None));

    // VISE comes after Flamingo, and goes without leaving anything.
    f.c.uninstall(VISE).unwrap();
    flamingo(&mut f, "1");
    vise(&mut f, "2");
    assert!(settle(&mut f.c, &[], None, false).unwrap().contains("VISE's own menu"));
    assert_eq!(menu(&f), (None, v2));
    f.c.uninstall(VISE).unwrap();
    assert_eq!(menu(&f), (None, None));
}

#[test]
fn all_on_and_all_off() {
    let mut f = fake("all");
    for id in ["a", "b", "c"] {
        let p = f.puts(&[(&format!("mods/{id}.dll"), id)]);
        f.c.install(id, m("1"), &p).unwrap();
    }
    let on = |f: &Fake| ["a", "b", "c"].map(|id| f.c.is_on(id).unwrap());
    f.c.set_on("b", false).unwrap();
    f.c.set_all(true).unwrap();
    assert_eq!(on(&f), [true; 3]);
    f.c.set_all(false).unwrap();
    assert_eq!(on(&f), [false; 3]);
    // One that is stuck is named, and the others are switched all the same.
    let held = f.hold("mods/disabled/a.dll");
    assert!(f.c.set_all(true).unwrap_err().starts_with("Fast was not switched"));
    drop(held);
    assert_eq!(on(&f), [false, true, true]);
}

#[test]
fn saves() {
    let mut f = fake("saves");
    assert!(f.c.copy_saves().unwrap());
    assert!(!f.c.copy_saves().unwrap(), "an unchanged save needs no second copy");
    write(&f.c.st.runner.at("data/T1/saves/a/s1"), "save two");
    write(&f.c.st.runner.at("data/T1/saves/a/s2"), "extra");
    let first = f.c.save_copies()[0].dir.clone();
    f.c.restore_saves(&first).unwrap();
    assert_eq!((f.at("data/T1/saves/a/s1").unwrap(), f.at("data/T1/saves/a/s2")), ("save one".into(), None));
    assert_eq!(f.at("data/T1/settings.ini").unwrap(), "s");
    assert_eq!(f.c.save_copies().len(), 2, "the replaced saves were copied first");
    write(&first.join("T1/saves/a/s1"), "damaged");
    assert!(f.c.restore_saves(&first).is_err());

    // Power cut between the two renames: the saves wait under another name.
    let t = f.c.st.runner.at("data/T1");
    fs::rename(t.join("saves"), t.join("saves.mangrove-old")).unwrap();
    f.reopen();
    assert_eq!(f.at("data/T1/saves/a/s1").unwrap(), "save one");
    assert!(!t.join("saves.mangrove-old").exists());
}

#[test]
fn removing_a_mod_leaves_no_empty_folders() {
    let mut f = fake("folders");
    let p = f.puts(&[("mods/deep/a/b.txt", "1"), ("mods/deep/c.dll", "1"), ("mods/deep/own/x.txt", "1")]);
    f.c.install("x", m("1"), &p).unwrap();
    write(&f.c.st.runner.at("mods/deep/own/mine.txt"), "the user's");
    f.c.uninstall("x").unwrap();
    let there = |p: &str| f.c.st.runner.at(p).exists();
    assert!(!there("mods/deep/a") && there("mods/deep/own/mine.txt") && there("mods"));
    // A folder with nothing of the user's goes too, and undo brings everything back.
    let dir = f.c.history()[0].dir.clone();
    f.c.undo(&dir).unwrap();
    assert_eq!(f.at("mods/deep/a/b.txt").unwrap(), "1");
    fs::remove_file(f.c.st.runner.at("mods/deep/own/mine.txt")).unwrap();
    f.c.uninstall("x").unwrap();
    assert!(!f.c.st.runner.at("mods/deep").exists() && f.c.st.runner.at("mods").exists());
}

#[test]
fn a_running_game_blocks_changes() {
    let mut f = fake("running");
    let exe = f.c.st.runner.at("demo.exe");
    fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
    assert!(!f.c.running());
    let mut p = std::process::Command::new(&exe).args(["-n", "20", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
    let puts = f.puts(&[("mods/a.dll", "1")]);
    let r = f.c.install("a", m("1"), &puts);
    let _ = p.kill();
    let _ = p.wait();
    assert!(r.unwrap_err().contains("Close the game"));
}

#[test]
fn versions() {
    for (a, b) in [("v1.10", "v1.9"), ("1.0.0", "v1.0.0-beta2"), ("v0.4.4", "0.4.2"), ("v2", "1.9.9"), ("release-1.3", "release-1.2")] {
        assert!(newer(a, b) && !newer(b, a), "{a} {b}");
    }
    for (a, b) in [("v1.0", "1.0.0"), ("nightly", "nightly"), ("", "1"), ("frozen-rivals-v2.0", "merge-da-bags-v1.0")] {
        assert!(!newer(a, b), "{a} {b}");
    }
}

fn v(l: &[&str]) -> Vec<String> {
    l.iter().map(|s| s.to_string()).collect()
}
fn rels(p: &Plan) -> Vec<&str> {
    p.puts.iter().map(|x| x.1.as_str()).collect()
}

#[test]
fn places_files() {
    let p = guess(&v(&["ES-1.3/README.md", "ES-1.3/bin/plugins/ES.asi", "ES-1.3/bin/plugins/ES/logo.png", "ES-1.3/bin/plugins/ES/conv.exe", "ES-1.3/bin/scripts/i.luau", "ES-1.3/Setup.exe", "ES-1.3/source/plugins/x.asi"]), None, &[]);
    assert_eq!(rels(&p), ["plugins/ES.asi", "plugins/ES/logo.png", "scripts/i.luau"]);
    assert_eq!(p.programs, ["conv.exe", "Setup.exe"]);
    assert_eq!(rels(&guess(&v(&["NativeQuit.asi", "NativeQuit.ini", "LICENSE", "other.ini"]), None, &[])), ["plugins/NativeQuit.asi", "plugins/NativeQuit.ini"]);
    assert_eq!(rels(&guess(&v(&["x3GPS.dll", "LICENSE", "xinput1_4.dll"]), None, &[])), ["mods/x3GPS.dll"]);
    let two = v(&["Demo/mods/a.dll", "Other/mods/a.dll", "common/mods/c.dll"]);
    assert_eq!(rels(&guess(&two, None, &["demo".into()])), ["mods/a.dll", "mods/c.dll"]);
    let two = v(&["fast/a.asi", "slow/a.asi"]);
    assert_eq!(guess(&two, None, &[]).choices, ["fast", "slow"]);
    assert_eq!(guess(&two, Some("slow"), &[]).puts, [("slow/a.asi".into(), "plugins/a.asi".into())]);
    let r = |from: &str, to: &str| Rule { from: from.into(), to: to.into() };
    let p = by_rules(&v(&["M/plugins/a.asi", "M/plugins/d/b.png", "M/x.dll"]), &[r("M/plugins/**", "{exe}/plugins/"), r("M/*.dll", "{mods}/"), r("M/plugins/a.asi", "{exe}/plugins/")]).unwrap();
    assert_eq!(rels(&p), ["plugins/a.asi", "plugins/d/b.png", "mods/x.dll"]);
    assert!(by_rules(&v(&["a"]), &[r("b", "{mods}/")]).is_err() && by_rules(&v(&["a"]), &[r("a", "{game}/")]).is_err());
}

#[test]
fn picks_the_release_file() {
    assert_eq!(pick(&["Mod-1.3.zip", "Mod-1.3-debug.zip", "SHA256SUMS"], "", &[]), ["Mod-1.3.zip"]);
    assert_eq!(pick(&["A-1.3.zip", "B-1.3.zip"], "B-1.2.zip", &[]), ["B-1.3.zip"]);
    assert_eq!(pick(&["A.zip", "B.zip", "Setup.exe"], "", &[]), ["A.zip", "B.zip"]);
    assert_eq!(pick(&["G_PC-XBOX.zip", "G_PS5.zip"], "", &[]), ["G_PC-XBOX.zip"]);
    assert_eq!(pick(&["v-windows-arm64.zip", "v-windows-x64.zip"], "", &[]), ["v-windows-x64.zip"]);
    let p = guess(&v(&["r/bank/fxmanifest.lua", "r/bank/client.lua", "r/shop/resource.toml", "r/shop/server.luau"]), None, &[]);
    assert!(p.puts.is_empty() && p.choices.is_empty());
    assert_eq!(pick(&["o-all-platforms.zip", "o-windows-x86_64.zip"], "", &[]), ["o-windows-x86_64.zip"]);
    assert_eq!(pick(&["A.zip", "a.dll"], "B-1.zip", &[]), ["A.zip", "a.dll"], "another variant is no replacement");
}

#[test]
fn zips_cannot_reach_outside() {
    let f = fake("zip");
    let make = |name: &str, entry: &str| {
        let p = f.dir.join(name);
        let mut z = zip::ZipWriter::new(fs::File::create(&p).unwrap());
        z.start_file(entry, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"hi").unwrap();
        z.finish().unwrap();
        p
    };
    assert_eq!(net::unpack(&make("good.zip", "m/plugins/a.asi"), &f.dir.join("g")).unwrap(), ["m/plugins/a.asi"]);
    assert_eq!(net::unpack(&make("dot.zip", "./mods/a.dll"), &f.dir.join("d")).unwrap(), ["mods/a.dll"]);
    for (i, bad) in ["../a.asi", "a/../../b", "C:/x", "a\\..\\..\\b"].iter().enumerate() {
        assert!(net::unpack(&make(&format!("bad{i}.zip"), bad), &f.dir.join(format!("b{i}"))).is_err(), "{bad}");
    }
    assert!(!f.dir.join("a.asi").exists() && !f.dir.join("b").exists());
}

/// Needs the internet: `cargo test -- --ignored`.
#[test]
#[ignore]
fn a_wrong_checksum_is_refused_and_deleted() {
    let f = fake("sum");
    let n = net::Net::new(f.dir.join("cache"));
    let mut a = n.release("github", "Alexr03/x3GPS").unwrap().assets.into_iter().find(|a| a.name.ends_with(".zip")).unwrap();
    let to = f.dir.join("x.zip");
    let sha = n.download(&a, &to, &|_, _| ()).unwrap();
    assert_eq!(Some(sha), a.sha);
    a.sha = Some("0".repeat(64));
    assert!(n.download(&a, &to, &|_, _| ()).unwrap_err().contains("does not match"));
    assert!(!to.exists());
    a.url = a.url.replace("https:", "http:");
    assert!(n.download(&a, &to, &|_, _| ()).is_err(), "plain http");
}

#[test]
fn cover_panels_stay_apart_and_on_the_board() {
    use eframe::egui::{Rect, pos2, vec2};
    let board = Rect::from_min_size(pos2(10.0, 20.0), vec2(900.0, 520.0));
    for (row, k) in [(0, 3), (1, 2), (2, 1)] {
        let q = crate::look::cut(board, row, 3, k);
        assert_eq!(q.len(), k);
        assert!(q.iter().flatten().all(|v| board.contains(*v)));
        for w in q.windows(2) {
            assert!(w[0][1].x < w[1][0].x && w[0][2].x < w[1][3].x);
        }
        for (a, b) in q.iter().zip(crate::look::cut(board, row + 1, 3, k)).filter(|_| row < 2) {
            assert!(a[3].y < b[0].y && a[2].y < b[1].y);
        }
    }
}

#[test]
fn every_runner_has_its_own_mods() {
    let mut f = fake("runners");
    let go = |f: &mut Fake, id: &str, tag: &str, file: (&str, &str)| {
        let puts = f.puts(&[file]);
        f.c.install(id, m(tag), &puts)
    };
    let demo = f.c.st.runner.clone();
    assert!(f.c.copy_saves().unwrap() && f.c.save_copies().len() == 1);
    go(&mut f, "a", "1", ("mods/a.dll", "demo's")).unwrap();
    write(&f.dir.join("lean/lean.exe"), "x");
    let mut lean = crate::runner::find(&[], &f.dir.join("lean/lean.exe"));
    (lean.kind.mods_only, lean.mods) = (true, f.dir.join("elsewhere/mods"));
    f.c.st.choose(lean.clone());
    assert!(f.c.st.mods.is_empty() && f.c.history().is_empty() && f.c.save_copies().is_empty(), "nothing of the other runner shows");
    go(&mut f, "a", "2", ("mods/a.dll", "lean's")).unwrap();
    assert_eq!(std::fs::read_to_string(f.dir.join("elsewhere/mods/a.dll")).unwrap(), "lean's");
    assert!(go(&mut f, "b", "1", ("plugins/b.asi", "x")).unwrap_err().contains("only loads mods from its mods folder"));
    // A change that was cut off is taken back in the folder where it happened, whichever runner is chosen.
    let record = f.c.history()[0].dir.join("undo.json");
    let text = std::fs::read_to_string(&record).unwrap().replace("\"done\": true", "\"done\": false").replace("\"done\":true", "\"done\":false");
    std::fs::write(&record, text).unwrap();
    f.c.st.choose(demo.clone());
    f.c.recover().unwrap();
    assert!(!f.dir.join("elsewhere/mods/a.dll").exists() && f.at("mods/a.dll").as_deref() == Some("demo's"));
    assert!(f.c.st.runner == demo && f.c.st.mods["a"].tag == "1" && f.c.history().len() == 1);
    f.c.st.choose(lean);
    assert!(f.c.st.mods.is_empty());
}

#[test]
fn a_mod_goes_along_to_another_runner() {
    let mut f = fake("carry");
    let demo = f.c.st.runner.clone();
    let puts = f.puts(&[("mods/a.dll", "code"), ("mods/a.ini", "speed=1"), ("mods/a/pic.png", "pic")]);
    f.c.install("a", m("1"), &puts).unwrap();
    fs::write(demo.at("mods/a.ini"), "speed=9").unwrap();
    f.c.st.mods.get_mut("a").unwrap().hold = true;
    f.c.set_on("a", false).unwrap();
    let there = f.c.st.mods["a"].clone();
    write(&f.dir.join("lean/lean.exe"), "x");
    f.c.st.choose(crate::runner::find(&[], &f.dir.join("lean/lean.exe")));
    f.c.carry("a", &there, &demo).unwrap();
    // The settings of the user, off as it was, at its version, and still known to be changed.
    assert_eq!((f.at("mods/a.ini").unwrap(), f.at("mods/disabled/a.dll").unwrap(), f.at("mods/a/pic.png").unwrap()), ("speed=9".into(), "code".into(), "pic".into()));
    assert!(f.at("mods/a.dll").is_none() && f.c.is_on("a") == Some(false) && f.c.st.mods["a"].hold && f.c.changed("a") == ["mods/a.ini"]);
    assert_eq!(fs::read_to_string(demo.at("mods/a.ini")).unwrap(), "speed=9", "the first runner keeps its own");
    let h = f.c.history();
    f.c.undo(&h[0].dir).unwrap();
    assert!(f.c.st.mods.is_empty() && f.tree() == [("lean.exe".to_string(), "x".to_string())]);
    // One file is gone, so nothing is copied.
    fs::remove_file(demo.at("mods/a/pic.png")).unwrap();
    assert!(f.c.carry("a", &there, &demo).unwrap_err().contains("mods/a/pic.png is missing") && f.c.st.mods.is_empty());
}

#[test]
fn a_key_is_changed_only_where_that_is_clear() {
    let mut f = fake("rekey");
    let mut go = |id: &str, ini: &str| {
        let (dll, set) = (format!("mods/{id}.dll"), format!("mods/{id}.ini"));
        let puts = f.puts(&[(&dll, "x"), (&set, ini)]);
        f.c.install(id, m("1"), &puts).unwrap();
        let r = f.c.rekey(id, "F4", "F9").unwrap();
        (r, f.at(&set).unwrap())
    };
    for (id, was, is) in [
        ("name", "[Keys]\r\n; MenuKey = F4\r\nMenuKey = f4 ; opens it\r\nspeed=4\r\n", "[Keys]\r\n; MenuKey = F4\r\nMenuKey = F9 ; opens it\r\nspeed=4\r\n"),
        ("dec", "key_menu=115\nwidth_menu=115\n", "key_menu=120\nwidth_menu=115\n"),
        ("hex", "ToggleKey=0x73", "ToggleKey=0x78"),
        ("quote", "open = \"F4\"\n", "open = \"F9\"\n"),
    ] {
        assert_eq!(go(id, was), (true, is.to_string()), "{id}");
    }
    for (id, was) in [("two", "MenuKey=F4\nAimKey=F4\n"), ("none", "MenuKey=F5\n"), ("other", "model=F4\nmenu_size=115\n"), ("both", "MenuKey=Ctrl+F4\n")] {
        assert_eq!(go(id, was), (false, was.to_string()), "{id}");
    }
    assert_eq!(f.c.st.mods["name"].keys["F4"], "F9");
    // Changed again, it still belongs to the key that the author chose. An update keeps both.
    assert!(f.c.rekey("name", "F9", "F8").unwrap());
    assert_eq!(f.c.st.mods["name"].keys, [("F4".to_string(), "F8".to_string())].into());
    let puts = f.puts(&[("mods/name.dll", "2"), ("mods/name.ini", "MenuKey = F4")]);
    f.c.install("name", m("2"), &puts).unwrap();
    assert!(f.at("mods/name.ini").unwrap().contains("MenuKey = F8 ;") && f.c.st.mods["name"].keys.len() == 1);
    // Undo brings the old key back, in the file and in what is shown.
    let h = f.c.history();
    let one = h.iter().find(|u| u.id == "dec").unwrap();
    assert_eq!(one.what, "Changed a key of Fast from F4 to F9");
    f.c.undo(&one.dir).unwrap();
    assert!(f.at("mods/dec.ini").unwrap().starts_with("key_menu=115") && f.c.st.mods["dec"].keys.is_empty());
    // Written by the mod itself on its first start, so it is not among its files.
    let puts = f.puts(&[("mods/late.asi", "x")]);
    f.c.install("late", m("1"), &puts).unwrap();
    write(&f.c.st.runner.at("mods/late.ini"), "Key=F4");
    assert!(f.c.rekey("late", "F4", "F9").unwrap() && f.at("mods/late.ini").unwrap() == "Key=F9");
    assert_eq!((code("F1"), code("f24"), code("pageup"), code("E"), code("F25")), (Some(0x70), Some(0x87), Some(0x21), None, None));
}

#[test]
fn conflicts_are_settled() {
    use crate::{flow::{keys, settle}, sources::{Card, Item}};
    let mut f = fake("settle");
    let item = |id: &str, needs: &[&str], foes: &[&str], keys: &[&str]| {
        let all = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Item { id: id.into(), name: id.into(), card: Some(Card { id: id.into(), needs: all(needs), conflicts: all(foes), keys: all(keys), ..Default::default() }), ..Default::default() }
    };
    let list = [item("a", &[], &["b"], &["F4", "E"]), item("b", &[], &[], &[]), item("c", &[], &["d"], &["F4", "E"]), item("d", &[], &[], &["F3"]), item("e", &["d"], &[], &[])];
    for (n, id) in ["a", "b", "c", "d", "e"].iter().enumerate() {
        let (dll, ini) = (format!("mods/{id}.dll"), format!("mods/{id}.ini"));
        let puts = f.puts(&[(&dll, "x"), (&ini, if *id == "c" { "MenuKey=F4" } else { "" })]);
        f.c.install(id, Mod { name: id.to_uppercase(), ..Default::default() }, &puts).unwrap();
        f.c.st.mods.get_mut(*id).unwrap().at = 100 - n as u64;
    }
    let on = |f: &Fake| ["a", "b", "c", "d", "e"].iter().filter(|id| f.c.is_on(id) == Some(true)).copied().collect::<String>();
    // Only a warning for whoever wants that.
    f.c.st.leave_conflicts = true;
    assert!(settle(&mut f.c, &list, None, true).unwrap().is_empty() && on(&f) == "abcde");
    f.c.st.leave_conflicts = false;
    // The newer one stays, except where a third one needs the other. The key goes to a free one, and E is left alone.
    let said = settle(&mut f.c, &list, None, false).unwrap();
    assert_eq!(said, "Switched off B, because it does not work together with A. Switched off C, because it does not work together with D.");
    assert_eq!(on(&f), "ade");
    assert!(settle(&mut f.c, &list, None, false).unwrap().is_empty(), "nothing is left");
    // Whatever somebody switches on wins, and is remembered.
    f.c.set_on("b", true).unwrap();
    assert_eq!(settle(&mut f.c, &list, Some("b"), false).unwrap(), "Switched off A, because it does not work together with B.");
    f.c.set_all(true).unwrap();
    let said = settle(&mut f.c, &list, None, true).unwrap();
    assert!(said.starts_with("Switched off A, because it does not work together with B.") && on(&f) == "bde", "{said}");
    // Somebody undid it another way, so it stays that way.
    f.c.set_on("a", true).unwrap();
    assert!(settle(&mut f.c, &list, None, false).unwrap().is_empty() && on(&f) == "abde");
    // Two mods on one key. F3 is taken by D.
    f.c.set_on("c", true).unwrap();
    let said = settle(&mut f.c, &list, Some("c"), false).unwrap();
    assert_eq!(said, "Switched off D, because it does not work together with C. A and C both used F4. C now uses F1.");
    assert_eq!((f.at("mods/c.ini").unwrap(), keys(&list[2], &f.c.st.mods["c"])), ("MenuKey=F1".into(), vec!["F1".to_string(), "E".into()]));
    let h = f.c.history();
    f.c.undo(&h[0].dir).unwrap();
    assert!(settle(&mut f.c, &list, None, false).unwrap().is_empty() && f.at("mods/c.ini").unwrap() == "MenuKey=F4", "an undo stays");
    // Neither says where its key is.
    let more = [list[0].clone(), item("e", &[], &[], &["F4"])];
    let said = settle(&mut f.c, &more, None, false).unwrap();
    assert!(said.contains("E and A both use F4. Mangrove cannot change that"), "{said}");
    assert!(settle(&mut f.c, &more, None, false).unwrap().is_empty(), "said once");
}

#[test]
fn a_mod_with_the_same_files_makes_room_or_stays() {
    let mut f = fake("room");
    let puts = f.puts(&[("mods/one.dll", "old"), ("mods/one.ini", "mine")]);
    f.c.install("old", m("1"), &puts).unwrap();
    let ready = |puts| crate::flow::Ready::over("old", Mod { name: "New".into(), ..Default::default() }, puts);
    // One file of the new mod cannot be placed, so the old one is back as it was.
    let puts = f.puts(&[("mods/one.dll", "new"), ("mods/two.dll", "new")]);
    write(&f.c.st.runner.at("mods/two.dll"), "somebody else's");
    let held = f.hold("mods/two.dll");
    let e = crate::flow::commit(&mut f.c, ready(puts.clone())).unwrap_err();
    drop(held);
    assert!(e.contains("two.dll"), "{e}");
    assert_eq!((f.at("mods/one.dll").unwrap(), f.at("mods/one.ini").unwrap(), f.c.is_on("old")), ("old".into(), "mine".into(), Some(true)));
    assert!(!f.c.st.mods.contains_key("new"));
    // With room for it the old one goes, and undoing both brings it back.
    fs::remove_file(f.c.st.runner.at("mods/two.dll")).unwrap();
    let said = crate::flow::commit(&mut f.c, ready(puts)).unwrap();
    assert!(said.contains("Removed Fast for it."), "{said}");
    assert!(f.at("mods/one.dll").unwrap() == "new" && !f.c.st.mods.contains_key("old"));
    for _ in 0..2 {
        let last = f.c.history()[0].dir.clone();
        f.c.undo(&last).unwrap();
    }
    assert_eq!((f.at("mods/one.dll").unwrap(), f.at("mods/two.dll"), f.c.is_on("old")), ("old".into(), None, Some(true)));
}

#[test]
fn saves_go_to_another_runner() {
    use crate::core::{Other, last_saved, saves_fit};
    let mut f = fake("trip");
    let demo = f.c.st.runner.clone();
    fs::remove_dir_all(demo.at("data/T1/saves/a")).unwrap();
    write(&demo.at("data/T1/saves/me/game/s1"), "demo");
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(5000);
    fs::File::options().write(true).open(demo.at("data/T1/saves/me/game/s1")).unwrap().set_modified(long_ago).unwrap();
    write(&f.dir.join("lean/lean.exe"), "x");
    let lean = crate::runner::find(&[], &f.dir.join("lean/lean.exe"));
    f.c.st.others.push(Other { runner: lean.clone(), ..Default::default() });
    let there = |rel: &str| fs::read_to_string(lean.at(rel)).ok();

    // Nobody knows yet where it keeps its saves.
    assert!(f.c.take_saves(&demo, &lean).unwrap_err().contains("Start the game once with lean first"));
    assert!(f.c.take_saves(&lean, &demo).unwrap_err().contains("lean has no saves yet"));
    // Another game or another player: the game would not find them.
    write(&lean.at("data/T2/saves/me/game/s1"), "x");
    assert!(saves_fit(&demo, &lean).unwrap_err().contains("another name"));
    fs::rename(lean.at("data/T2"), lean.at("data/T1")).unwrap();
    fs::rename(lean.at("data/T1/saves/me"), lean.at("data/T1/saves/you")).unwrap();
    assert!(saves_fit(&demo, &lean).unwrap_err().contains("another name"));
    fs::remove_dir_all(lean.at("data/T1/saves/you")).unwrap();
    assert_eq!(saves_fit(&demo, &lean), Ok(false), "a folder with nothing in it says little");

    // Its first start made an empty folder. The saves arrive with their time, and stay where they were.
    fs::create_dir_all(lean.at("data/T1/saves/me/game")).unwrap();
    assert_eq!(saves_fit(&demo, &lean), Ok(true));
    f.c.take_saves(&demo, &lean).unwrap();
    assert_eq!((there("data/T1/saves/me/game/s1").unwrap(), f.at("data/T1/saves/me/game/s1").unwrap()), ("demo".into(), "demo".into()));
    assert!(last_saved(&lean).is_some() && last_saved(&lean) == last_saved(&demo));
    assert!(f.c.st.runner.same(&demo), "the chosen runner stays");

    // Saves that are replaced are copied first, and belong to that runner.
    write(&lean.at("data/T1/saves/me/game/s1"), "lean");
    write(&lean.at("data/T1/saves/me/game/s2"), "more");
    let held = fs::OpenOptions::new().read(true).share_mode(1).open(&lean.exe).unwrap();
    assert!(f.c.take_saves(&demo, &lean).unwrap_err().contains("Close the game first") && there("data/T1/saves/me/game/s2").is_some());
    drop(held);
    f.c.take_saves(&demo, &lean).unwrap();
    assert_eq!((there("data/T1/saves/me/game/s1").unwrap(), there("data/T1/saves/me/game/s2")), ("demo".into(), None));
    f.c.st.choose(lean.clone());
    let kept = f.c.save_copies();
    assert_eq!(kept.len(), 1);
    f.c.restore_saves(&kept[0].dir).unwrap();
    assert_eq!((there("data/T1/saves/me/game/s1").unwrap(), there("data/T1/saves/me/game/s2").unwrap()), ("lean".into(), "more".into()));

    // Power cut in between, on a runner that is not the chosen one.
    f.c.st.choose(demo.clone());
    f.c.save().unwrap();
    fs::rename(lean.at("data/T1/saves"), lean.at("data/T1/saves.mangrove-old")).unwrap();
    f.reopen();
    assert_eq!(there("data/T1/saves/me/game/s1").unwrap(), "lean");
}
