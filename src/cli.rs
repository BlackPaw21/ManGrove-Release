//! The same actions without a window, for scripts and scheduled tasks.

use crate::{
    runner,
    core::{Core, Mod, Res, VISE, vise_files},
    flow::{self, Step, Want},
    net::Net,
    own,
    sources::{self, Item, Src},
};
use std::{collections::HashMap, path::PathBuf, sync::Mutex};

const HELP: &str = "mangrove [--home FOLDER] [--runner PROGRAM] COMMAND
  list                       installed mods, and files nobody manages
  check                      ask for new versions
  update                     install every update that needs no decision
  repair                     bring back every mod that lost files
  install OWNER/NAME | ID    install or update one mod from GitHub, or one that find lists
  on ID | off ID | remove ID
  undo                       take back the newest change
  find [WORDS]               search all sources
  runners                    look for runners on this PC
  adopt OWNER/NAME VERSION NAME FILE...   manage files that are already there
  version";

/// Every site to the end. The first time takes a few minutes, because some name a mod's version only on its own page.
pub fn all_items(net: &Net, home: &std::path::Path, off: &[String]) -> (Vec<Item>, Vec<String>) {
    let blocked = &sources::blocked(net, true);
    let got: Vec<_> = std::thread::scope(|s| {
        let t: Vec<_> = Src::ALL.into_iter().filter(|src| src.on(off)).map(|src| s.spawn(move || (src, sources::read(src, net, home, blocked, true, &mut |_| ())))).collect();
        t.into_iter().filter_map(|t| t.join().ok()).collect()
    });
    let (mut lists, mut out) = (HashMap::new(), vec![]);
    for (src, r) in got {
        match r {
            Ok(v) => {
                out.push(format!("{}: {} mods", src.name(), v.len()));
                lists.insert(src, v);
            }
            Err(e) => out.push(format!("{}: {e}", src.name())),
        }
    }
    (sources::merge(&lists), out)
}

/// The listed mod under the id it was installed with, or what we know about an installed one that no site lists.
pub fn item_of(list: &[Item], id: &str, m: &Mod) -> Item {
    let it = list.iter().find(|i| i.is(id)).cloned().unwrap_or_else(|| Item { name: m.name.clone(), author: m.author.clone(), page: m.page.clone(), ..Default::default() });
    // It keeps the id it was installed under, and the home it came from when the lists name none.
    let (forge, repo) = if it.card.is_none() && !it.home() { (m.forge.clone(), m.repo.clone()) } else { (it.forge, it.repo) };
    Item { id: id.into(), forge, repo, ..it }
}

/// The listed mod, or a bare entry for a repository no site lists.
pub fn item_for(list: &[Item], repo: &str) -> Item {
    let id = if repo.contains(':') { repo.to_string() } else { format!("github:{}", repo.to_lowercase()) };
    list.iter().find(|i| i.is(&id)).cloned().unwrap_or_else(|| Item {
        id,
        name: repo.rsplit('/').next().unwrap_or(repo).into(),
        author: repo.split('/').next().unwrap_or_default().into(),
        forge: "github".into(),
        repo: repo.into(),
        page: format!("https://github.com/{repo}"),
        ..Default::default()
    })
}

pub fn run(home: PathBuf, program: Option<PathBuf>, args: &[String]) -> Res<()> {
    let core = Mutex::new(Core::open(home.clone())?);
    let done = command(home, &core, program, args);
    // Whatever the command did, the staging folder has it too.
    let staged = core.lock().unwrap().stage(&|s| println!("{s}"));
    done.and(staged)
}

fn command(home: PathBuf, core: &Mutex<Core>, program: Option<PathBuf>, args: &[String]) -> Res<()> {
    let mut c = core.lock().unwrap();
    let net = Net::new(home.join("cache"));
    let off = c.st.off.clone();
    if program.is_some() || c.st.runner.exe.as_os_str().is_empty() {
        let kinds = runner::kinds(&net).unwrap_or_default();
        if let Some(r) = program.map(|p| runner::find(&kinds, &p)).or_else(|| runner::usual(&kinds)) {
            c.st.choose(r);
            c.save()?;
        }
    }
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let install = |c: &mut Core, list: &[Item], item: Item| -> Res<String> {
        let w = Want { item, ..Default::default() };
        match flow::prepare(&net, &home, &c.st, list, &w, &|_| ())? {
            Step::Ask { options, .. } => Err(format!("{} offers several versions, choose one in the window: {}", w.item.name, options.join(", "))),
            Step::Ready(r) => {
                let stars = list.iter().find(|i| i.is(&r.id)).map(|i| i.stars).filter(|n| *n > 0);
                for l in r.notes.iter().chain((!r.origin.is_empty()).then_some(&r.origin)).chain(&r.warnings).chain([&flow::risk(r.scanned, stars)]) {
                    println!("  {l}");
                }
                for (_, rel) in &r.puts {
                    println!("  + {rel}");
                }
                let id = r.id.clone();
                let said = flow::commit(c, *r)?;
                Ok(format!("{said} {}", flow::settle(c, list, Some(&id), false)?).trim().into())
            }
        }
    };
    match a[..] {
        ["list"] => {
            println!("{}: {}{}", c.st.runner.kind.name, c.st.runner.exe.display(), if c.running() { " (game running)" } else { "" });
            if c.halted() {
                println!("The runner loads nothing from its mods folder while all-off.txt lies in it.");
            }
            for (id, m) in &c.st.mods {
                let on = c.is_on(id).map_or("always on", |b| if b { "on" } else { "off" });
                println!("{id}  {} {}  {on}  {} files, {} missing, {} changed", m.name, m.tag, m.files.len(), c.missing(id).len(), c.changed(id).len());
            }
            c.strays().iter().for_each(|s| println!("unmanaged  {s}"));
        }
        ["check"] | ["update"] => {
            let list = all_items(&net, &home, &off).0;
            let (tags, errors) = flow::check(&net, &c.st, &list);
            c.st.latest.extend(tags);
            c.save()?;
            errors.iter().for_each(|e| println!("could not check {e}"));
            if let Ok(Some(t)) = own::newest(&net) {
                println!("Mangrove {t} is out: {}/releases/latest", own::PAGE);
            }
            let ids: Vec<String> = c.st.mods.keys().cloned().collect();
            for id in ids {
                let (m, new) = (c.st.mods[&id].clone(), flow::has_update(&c.st, &id));
                println!("{} {}{}", m.name, m.tag, new.as_ref().map_or(String::new(), |t| format!("  update: {t}")));
                if a[0] == "update" && new.is_some() && flow::by_itself(&id, &m) {
                    println!("  {}", install(&mut c, &list, item_of(&list, &id, &m)).unwrap_or_else(|e| e));
                }
            }
        }
        ["repair"] => {
            let list = all_items(&net, &home, &off).0;
            drop(c);
            println!("{}", flow::repair(&net, &home, core, &list, &|s| if s.starts_with("Fixing") { println!("{s}") })?);
        }
        ["install", repo] => {
            let (list, _) = all_items(&net, &home, &off);
            let item = item_for(&list, repo);
            let mine = c.st.mods.iter().find(|(id, _)| item.is(id)).map(|(id, m)| item_of(&list, id, m));
            println!("{}", install(&mut c, &list, mine.unwrap_or(item))?);
        }
        ["on", id] => c.set_on(id, true)?,
        ["off", id] => c.set_on(id, false)?,
        ["remove", id] => c.uninstall(id)?,
        ["runners"] => {
            for r in runner::search(&runner::kinds(&net)?, &runner::places()) {
                println!("{}  {}", r.kind.name, r.exe.display());
            }
        }
        ["undo"] => {
            let h = c.history();
            let u = h.first().ok_or("There is nothing to undo.")?;
            let more = c.undo(&u.dir)?;
            println!("Undone: {}.{more}", u.what);
        }
        ["find", ref words @ ..] => {
            let (list, said) = all_items(&net, &home, &off);
            said.iter().for_each(|s| println!("{s}"));
            println!("{} different mods", list.len());
            let w = words.join(" ").to_lowercase();
            for i in list.iter().filter(|i| !w.is_empty() && format!("{} {} {}", i.name, i.author, i.summary).to_lowercase().contains(&w)) {
                let from: Vec<_> = i.from.iter().map(|f| f.0.name()).collect();
                println!("{}  {} {}  [{}]  {}{}", i.id, i.name, i.tag, i.kind, from.join(", "), if i.card.is_some() { "  reviewed" } else { "" });
            }
        }
        // For the tests that check the whole list: `tools\mangrove-tests\sites.py`.
        #[cfg(debug_assertions)]
        ["dump"] => println!("{}", serde_json::to_string(&all_items(&net, &home, &off).0).unwrap_or_default()),
        ["adopt", repo, tag, name, ref files @ ..] => {
            let id = if repo == "-" { format!("local:{}", name.to_lowercase()) } else { format!("github:{}", repo.to_lowercase()) };
            let real = repo != "-";
            let mut m = Mod { name: name.into(), tag: tag.into(), own_installer: id == VISE || id == flow::CAR_LOGOS, ..Default::default() };
            if real {
                (m.forge, m.repo, m.page) = ("github".into(), repo.into(), format!("https://github.com/{repo}"));
                m.author = repo.split('/').next().unwrap_or_default().into();
            }
            let files: Vec<String> = if id == VISE { vise_files(&c.st.runner.dir())?.into_keys().collect() } else { files.iter().map(|s| s.to_string()).collect() };
            c.adopt(&id, m, &files)?;
            if id == VISE {
                let sums = vise_files(&c.st.runner.dir())?;
                c.st.mods.get_mut(VISE).unwrap().files = sums;
                c.save()?;
            }
            println!("{name} is managed now, with {} files.", c.st.mods[&id].files.len());
        }
        _ => println!("{HELP}"),
    }
    Ok(())
}
