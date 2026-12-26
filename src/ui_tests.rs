//! Presses every button of the real window, without a screen. The internet is a small server on
//! this computer, and the runner is a throwaway one.

use super::*;
use crate::tests::{Fake, fake, write};
use egui_kittest::{
    Harness, Node,
    kittest::{NodeT, Queryable},
};
use sha2::Digest;
use std::{
    cell::RefCell,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
};

thread_local! {
    static OPENED: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
    static CHOICE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}
pub fn open(what: impl AsRef<std::ffi::OsStr>) {
    OPENED.with_borrow_mut(|o| o.push(what.as_ref().to_string_lossy().into_owned()));
}
pub fn choose(_: Option<(&str, &[&str])>) -> Option<PathBuf> {
    CHOICE.take()
}
#[derive(Debug)]
struct Dropped(PathBuf);
impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn opened() -> String {
    OPENED.take().join(" ")
}

#[derive(Clone, Default)]
struct Answer {
    code: u16,
    head: String,
    body: Vec<u8>,
    /// Bytes that are promised but never come.
    cut: usize,
    slow: bool,
}

/// All sites the manager talks to. Addresses are kept without `https://`.
#[derive(Clone, Default)]
struct Web {
    base: String,
    pages: Arc<Mutex<HashMap<String, Answer>>>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Web {
    fn new() -> Web {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let w = Web { base: format!("http://{}/", l.local_addr().unwrap()), ..Default::default() };
        let me = w.clone();
        thread::spawn(move || {
            for s in l.incoming().flatten() {
                let me = me.clone();
                thread::spawn(move || {
                    let mut s = s;
                    let mut r = BufReader::new(s.try_clone().unwrap());
                    let mut first = String::new();
                    let _ = r.read_line(&mut first);
                    let mut line = String::new();
                    while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                        line.clear();
                    }
                    let at = first.split(' ').nth(1).unwrap_or("/")[1..].to_string();
                    let page = |at: &str| me.pages.lock().unwrap().get(at).cloned();
                    // The registry is signed as it is now, unless a test puts a signature of its own there.
                    let sign = || {
                        let list = page(at.strip_suffix(".sig")?)?;
                        let pair = ed25519_compact::KeyPair::from_seed([7; 32].into());
                        Some(Answer { code: 200, body: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, *pair.sk.sign(list.body, None)).into(), ..Default::default() })
                    };
                    let a = page(&at).or_else(sign).unwrap_or(Answer { code: 404, ..Default::default() });
                    me.seen.lock().unwrap().push(at);
                    let _ = write!(s, "HTTP/1.1 {} X\r\nConnection: close\r\nContent-Length: {}\r\n{}\r\n", a.code, a.body.len() + a.cut, a.head);
                    for part in a.body.chunks(if a.slow { 1000 } else { 1 << 16 }) {
                        if s.write_all(part).is_err() {
                            break;
                        }
                        if a.slow {
                            thread::sleep(Duration::from_millis(20));
                        }
                    }
                });
            }
        });
        w
    }
    fn put(&self, at: &str, body: impl Into<Vec<u8>>) {
        self.pages.lock().unwrap().insert(at.into(), Answer { code: 200, body: body.into(), ..Default::default() });
    }
    fn change(&self, at: &str, f: impl Fn(&mut Answer)) {
        f(self.pages.lock().unwrap().get_mut(at).unwrap_or_else(|| panic!("no page {at}")));
    }
    /// A GitHub release with these files. Returns the first one's SHA-256.
    fn release(&self, repo: &str, tag: &str, files: &[(&str, Vec<u8>)]) -> String {
        let sums: Vec<String> = files.iter().map(|f| core::hex(&sha2::Sha256::digest(&f.1))).collect();
        let assets: Vec<_> = files
            .iter()
            .zip(&sums)
            .map(|((name, body), sum)| {
                let at = format!("github.com/{repo}/releases/download/{tag}/{name}");
                self.put(&at, body.clone());
                serde_json::json!({"name": name, "browser_download_url": format!("https://{at}"), "digest": format!("sha256:{sum}")})
            })
            .collect();
        self.put(&format!("api.github.com/repos/{repo}/releases/latest"), serde_json::json!({"tag_name": tag, "assets": assets}).to_string());
        self.pages.lock().unwrap().insert(
            format!("github.com/{repo}/releases/latest"),
            Answer { code: 302, head: format!("Location: https://github.com/{repo}/releases/tag/{tag}\r\n"), ..Default::default() },
        );
        sums[0].clone()
    }
    /// aVIary reviewed this version of a mod.
    fn review(&self, repo: &str, file: &str, version: &str) {
        self.change("raw.githubusercontent.com/CrumbleCode/aVIary-registry/published/index.json", |a| {
            let mut v: serde_json::Value = serde_json::from_slice(&a.body).unwrap();
            let url = format!("https://github.com/{repo}/releases/download/v{version}/{file}");
            v["mods"].as_array_mut().unwrap().push(serde_json::json!({"id": "hud", "name": "Clean HUD", "author": "bob", "category": ["menus"], "summary": {"en": "A smaller speedometer"},
                "versions": [{"version": version, "released": "2026-12-20", "install": [{"from": file, "to": "{exe}/mods/"}],
                    "asset": {"url": url, "sha256": core::hex(&sha2::Sha256::digest(b"hud 2"))}}]}));
            a.body = v.to_string().into();
        });
    }
    /// What the five sources answer.
    fn lists(&self) {
        let nitro = self.release("ann/nitro", "v1.0", &[("nitro-1.0.zip", zip(&[("nitro/nitro.asi", "nitro 1"), ("nitro/nitro.ini", "power=1")]))]);
        self.release("bob/hud", "v2.0", &[("hud.dll", b"hud 2".to_vec())]);
        self.release("cat/two", "v1", &[("Day.zip", zip(&[("mods/two.dll", "day")])), ("Night.zip", zip(&[("mods/two.dll", "night")]))]);
        self.release("dan/speeds", "v1", &[("speeds.zip", zip(&[("fast/s.asi", "fast"), ("slow/s.asi", "slow")]))]);
        let index = serde_json::json!({"builds": [
            {"id": "demo", "name": "Demo", "family": "one", "exe": ["demo.exe"], "mods_dirs": ["{exe}/mods"], "play": {"path": "{exe}/demo-launcher.exe"}, "detect": {"repo": "ann/demo"}},
            {"id": "lean", "name": "Lean", "family": "one", "exe": ["lean.exe"], "mods_dirs": ["{exe}/mods"], "exe_files": false},
            {"id": "twin", "name": "Twin", "exe": ["demo.exe"], "mods_dirs": ["{exe}/mods"], "detect": {"repo": "zoe/twin"}}
        ], "mods": [{
            "id": "nitro", "name": "Nitro", "author": "Ann", "category": ["vehicles"], "stars": 50, "summary": {"en": "Boost for every car"},
            "requires": ["vise"], "claims": {"hotkeys": ["F9"]}, "how_to_use": {"en": "Hold the horn."},
            "versions": [{"version": "1.0", "released": "2026-12-20", "install": [{"from": "nitro/**", "to": "{exe}/plugins/"}], "keep_on_update": ["{exe}/plugins/nitro.ini"],
                "asset": {"url": "https://github.com/ann/nitro/releases/download/v1.0/nitro-1.0.zip", "sha256": nitro}}]
        }]});
        self.put("raw.githubusercontent.com/CrumbleCode/aVIary-registry/published/index.json", index.to_string());
        self.put("raw.githubusercontent.com/CrumbleCode/aVIary-registry/main/denylist.json", r#"[{"repo":"Ivy/bad","reason":"malware pattern"}]"#);
        let entry = |repo: &str, name: &str, category: &str, about: &str| serde_json::json!({"id": name, "name": name, "repo": repo, "category": category, "summary": about, "gh": {"stars": 9}});
        let said = |mut e: serde_json::Value, runner: &str, yes: u32| {
            e["works"] = serde_json::json!([{"build": runner, "name": runner, "yes": yes, "n": 2}]);
            e
        };
        let list = serde_json::json!({"mods": [
            said(entry("bob/hud", "Clean HUD", "menus", "A smaller speedometer"), "demo", 2), entry("cat/two", "Two Skies", "graphics", "Day or night"), said(entry("dan/speeds", "Speeds", "hooks", "Fast or slow"), "lean", 0),
            entry("eve/start", "Starter", "launchers", "Starts the game"), entry("fay/beach", "Beach", "other", "18+ beach"), entry("gus/plus", "Free GTA+", "other", "Unlocks it"), entry("ivy/bad", "Turned Down", "other", "Blocked by name"),
        ]});
        self.put("portwatch-vi.xyz/data/mods.json", list.to_string());
        for q in ["topic:gta6-mods", "topic:vicehook", "topic:vise+gta"] {
            let found = serde_json::json!({"items": [{"full_name": "hal/rain", "name": "gta6-rain", "description": "Weather for GTA 6", "topics": [], "owner": {"login": "hal"}, "html_url": "https://github.com/hal/rain", "stargazers_count": 3, "pushed_at": "2026-12-24"}]});
            self.put(&format!("api.github.com/search/repositories?q={q}&per_page=100"), found.to_string());
        }
        self.put("gta6-mods.io/hub-sitemap.xml", "<url><loc>https://gta6-mods.io/mods/radio</loc><lastmod>1</lastmod></url>");
        self.put("gta6-mods.io/mods/radio", r#"<script type="application/ld+json">{"@graph":[{"@type":"SoftwareApplication","name":"Night Radio","description":"More music","author":{"name":"Ida"},"dateModified":"2026-12-01"}]}</script>"#);
        self.put(
            "gta6-mods.fr/wp-json/wp/v2/mods?per_page=100&_embed=author,wp:featuredmedia&_fields=slug,date_gmt,modified_gmt,title,class_list,_links,_embedded&page=1",
            r#"[{"slug":"boat","title":{"rendered":"Boat Trip"},"class_list":["vehicul"],"modified_gmt":"2026-11-01"}]"#,
        );
    }
}

fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, text) in files {
        z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(text.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

struct Win {
    h: Harness<'static, App>,
    web: Web,
    f: Fake,
}

/// The window on a fresh folder, after its first look at the sources.
fn window(name: &str, setup: impl FnOnce(&mut Fake, &Web)) -> Win {
    let web = Web::new();
    web.lists();
    let mut w = window_on(name, web, setup);
    w.idle();
    w
}

fn window_on(name: &str, web: Web, setup: impl FnOnce(&mut Fake, &Web)) -> Win {
    let mut f = fake(&format!("ui-{name}"));
    f.c.st.launcher = r"C:\Windows\System32\hostname.exe".into();
    setup(&mut f, &web);
    f.c.save().unwrap();
    let mut other = Core::open(f.dir.join("elsewhere")).unwrap();
    other.st = f.c.st.clone();
    let core = std::mem::replace(&mut f.c, other);
    let net = Net::faked(core.home.join("cache"), &web.base);
    let places = vec![(f.dir.join("pc"), 3)];
    let h = Harness::builder().with_size([1240.0, 800.0]).build_eframe(move |cc| App::with(&cc.egui_ctx, core, net, places));
    Win { h, web, f }
}

impl Win {
    fn app(&mut self) -> &mut App {
        self.h.state_mut()
    }
    /// Runs until no job is left and the window has settled.
    fn idle(&mut self) {
        self.until("the job to end", |a| a.busy.is_none() && a.unsaved.is_none() && a.brought.is_empty() && !a.searching && a.offer.is_none());
        self.h.run_ok();
    }
    fn until(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let start = Instant::now();
        loop {
            self.h.step();
            if done(self.h.state()) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "waited too long for {what}; busy: {:?}, note: {:?}", self.h.state().busy, self.h.state().note);
            thread::sleep(Duration::from_millis(5));
        }
    }
    fn find(&self, role: Role, label: &str) -> Option<Node<'_>> {
        self.h.query_all_by_role(role).find(|n| n.accesskit_node().label().as_deref() == Some(label) || n.accesskit_node().value().as_deref() == Some(label))
    }
    fn press(&mut self, role: Role, label: &str) {
        let n = self.find(role, label).unwrap_or_else(|| panic!("no {role:?} {label:?} in {:?}", self.names()));
        assert!(!n.accesskit_node().is_disabled(), "{label} is disabled");
        n.scroll_to_me();
        self.h.run_ok();
        self.find(role, label).unwrap().click();
        self.h.run_ok();
        self.idle();
    }
    fn click(&mut self, label: &str) {
        self.press(Role::Button, label);
    }
    /// Two buttons say Install while the dialog is open. The one in the dialog is the last.
    fn agree(&mut self) {
        self.h.query_all_by_role(Role::Button).filter(|n| n.accesskit_node().label().as_deref() == Some("Install")).last().unwrap().click();
        self.h.run_ok();
        self.idle();
    }
    fn go(&mut self, page: &str) {
        self.press(Role::Tab, page);
    }
    fn can(&self, label: &str) -> bool {
        self.find(Role::Button, label).is_some_and(|n| !n.accesskit_node().is_disabled())
    }
    fn names(&self) -> Vec<String> {
        self.h.root().children_recursive().filter_map(|n| n.accesskit_node().label().or(n.accesskit_node().value())).filter(|l| !l.is_empty()).collect()
    }
    /// Whether these words are on the screen.
    fn says(&self, words: &str) -> bool {
        self.names().iter().any(|n| n.contains(words))
    }
    #[track_caller]
    fn told(&mut self, words: &str, bad: bool) {
        let n = self.app().note.take();
        assert!(n.as_ref().is_some_and(|n| n.0.contains(words) && n.1 == bad), "wanted {words:?}, got {n:?}");
        self.h.run_ok();
    }
    #[track_caller]
    fn silent(&mut self) {
        assert_eq!(self.app().note, None);
    }
    fn drop_file(&mut self, p: &Path) {
        self.h.input_mut().dropped_files.push(Arc::new(Dropped(p.to_path_buf())));
        self.h.step();
    }
    fn is_on(&mut self, id: &str) -> Option<bool> {
        self.app().view.rows.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("{id} is not installed")).on
    }
    /// What a new start would read.
    fn on_disk(&self) -> State {
        core::read_json(&self.f.dir.join("home/state.json")).unwrap()
    }
}

/// Three mods by hand: one with an update, one plain, one held back.
fn three(f: &mut Fake, web: &Web) {
    web.release("bob/hud", "v2.0", &[("hud.dll", b"hud 2".to_vec())]);
    for (id, repo, file, tag) in [("github:bob/hud", "bob/hud", "mods/hud.dll", "v1.0"), ("local:lamp", "", "mods/lamp.dll", ""), ("github:cat/two", "cat/two", "mods/two.dll", "v0.5")] {
        let p = f.puts(&[(file, "old")]);
        let forge = if repo.is_empty() { "" } else { "github" };
        f.c.install(id, Mod { name: id.rsplit(['/', ':']).next().unwrap().into(), tag: tag.into(), repo: repo.into(), forge: forge.into(), ..Default::default() }, &p).unwrap();
    }
    f.c.st.mods.get_mut("github:cat/two").unwrap().hold = true;
    f.c.st.ask_before_updates = true;
}

#[test]
fn the_menu_and_the_start() {
    let mut w = window("menu", |_, _| ());
    // Nothing installed: it opens on Browse, and My mods leads there too.
    assert!(w.says("Clean HUD") && w.says("No mods yet"));
    w.go("My mods");
    w.click("Browse mods");
    assert!(w.says("Clean HUD"));
    w.go("My mods");
    w.click("Browse vehicles");
    assert!(w.app().page == Page::Browse && w.app().kind == Some("Vehicles") && w.says("Nitro") && !w.says("Clean HUD"));
    w.app().kind = None;
    w.go("Undo and saves");
    assert!(w.says("Installs, updates and removals show up here."));
    w.go("Settings");
    assert!(w.says("PortWatch") && w.says("4 mods") && w.says("Where the mods come from"));
    w.go("My mods");
    assert!(w.says("mods/old.dll"));
}

#[test]
fn switches() {
    let mut w = window("switches", three);
    let all = |on: usize| format!("All mods, {on} of 3 on");
    w.press(Role::Switch, "lamp");
    assert_eq!(w.is_on("local:lamp"), Some(false));
    assert_eq!((w.f.at("mods/lamp.dll"), w.f.at("mods/disabled/lamp.dll")), (None, Some("old".into())));
    // Some are on, so the first press completes them, and the next one switches all off.
    w.press(Role::Switch, &all(2));
    w.told("All mods are on.", false);
    assert_eq!(w.is_on("local:lamp"), Some(true));
    w.press(Role::Switch, &all(3));
    w.told("All mods are off.", false);
    assert!(["mods/hud.dll", "mods/lamp.dll", "mods/two.dll"].iter().all(|f| w.f.at(f).is_none()));
    assert!(w.says("0 of 3 mods on."));
    w.press(Role::Switch, &all(0));
    w.told("All mods are on.", false);
    w.press(Role::Switch, "lamp");
    w.press(Role::Switch, "lamp");
    assert_eq!(w.is_on("local:lamp"), Some(true));
    w.silent();
}

#[test]
fn details_stay_open() {
    let mut w = window("details", three);
    // Nothing picked yet: the first mod is shown, not an empty side.
    assert!(w.says("Installed: v1.0 with 1 file.") && w.can("Update to v2.0"));
    let line = w.find(Role::Label, "Installed: v1.0 with 1 file.").unwrap().rect();
    // The words start below the picture, whose height follows from the panel's width.
    assert!(line.top() > 171.0 && line.left() > 890.0, "{line:?}");
    let still = w.app().area;
    assert!(still.width() > 600.0);
    w.click("Details of lamp, Your own file");
    assert!(w.says("Installed: 1 file of your own."));
    // A second click and Esc change nothing.
    w.click("Details of lamp, Your own file");
    w.h.key_press(Key::Escape);
    w.h.run_ok();
    assert!(w.says("Installed: 1 file of your own.") && !w.can("Close"));
    assert_eq!(w.app().area, still);
    // A message, a job and another page leave everything where it was.
    w.app().note = Some(("Switched.".into(), false));
    w.h.run_ok();
    assert!(w.can("Close"));
    assert_eq!(w.app().area, still);
    w.app().note = None;
    w.app().busy = Some("Downloading hud".into());
    w.h.step();
    w.h.step();
    assert_eq!(w.app().area, still);
    w.app().busy = None;
    w.go("Browse");
    assert!(w.says("Installed: 1 file of your own."));
    assert_eq!(w.app().area, still);
    // A mod that is not installed has no place on My mods, but Browse remembers it.
    w.click("Speeds, Loaders");
    w.go("My mods");
    assert!(w.says("Installed: v1.0 with 1 file."));
    w.go("Browse");
    assert!(!w.says("Installed: "));
    // Removing the mod on show brings up another one.
    w.go("My mods");
    w.click("Details of lamp, Your own file");
    w.click("Remove");
    w.told("Removed lamp.", false);
    assert!(w.says("Installed: v1.0 with 1 file."));
    assert_eq!(w.app().area, still);
}

/// `n` mods of the user's own, called m00, m01 and so on.
fn many(f: &mut Fake, n: usize) {
    for i in 0..n {
        let p = f.puts(&[(&format!("mods/m{i:02}.dll"), "x")]);
        f.c.install(&format!("local:m{i:02}"), Mod { name: format!("m{i:02}"), ..Default::default() }, &p).unwrap();
    }
}

#[test]
fn the_cover_shows_every_mod() {
    // Up to 18 fit the first window at once. The smallest window scrolls sooner.
    for (n, size, fits) in [(1, [1240.0, 800.0], true), (3, [980.0, 640.0], true), (18, [1240.0, 800.0], true), (15, [980.0, 640.0], false), (40, [1240.0, 800.0], false), (40, [2560.0, 1400.0], true)] {
        let mut w = window(&format!("many{n}-{}", size[0]), |f, _| {
            std::fs::remove_file(f.c.st.runner.at("mods/old.dll")).unwrap();
            many(f, n);
        });
        w.h.set_size(size.into());
        w.h.run_ok();
        let panels: Vec<Rect> = w.h.query_all_by_role(Role::Button).filter(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Details of "))).map(|n| n.rect()).collect();
        assert_eq!(panels.len(), n, "at {size:?}");
        assert!(panels.iter().all(|r| r.height() > 80.0 && r.width() > 110.0), "{n} mods at {size:?}: {panels:?}");
        let low = panels.iter().map(|r| r.bottom()).fold(0.0, f32::max);
        assert_eq!(low < size[1] - 46.0, fits, "{n} mods at {size:?} end at {low}");
        w.click("List");
        assert_eq!(w.names().iter().filter(|l| l.starts_with("Details of ")).count(), n);
        w.click("Cover");
        assert!(w.can("List"));
    }
}

#[test]
fn the_full_list_and_its_options() {
    let mut w = window("list", three);
    w.click("List");
    let shown = |w: &Win| w.names().iter().filter_map(|l| Some(l.strip_prefix("Details of ")?.split(',').next()?.to_string())).collect::<Vec<_>>();
    assert_eq!(shown(&w), ["hud", "lamp", "two"]);
    assert!(w.on_disk().list, "the next start shows the list again");
    w.press(Role::Switch, "lamp");
    assert_eq!(w.is_on("local:lamp"), Some(false));
    for (chip, want) in [("On, 2 mods", &["hud", "two"][..]), ("Off, 1 mod", &["lamp"]), ("Updates, 1 mod", &["hud"]), ("Problems, 0 mods", &[]), ("All, 3 mods", &["hud", "lamp", "two"])] {
        w.click(chip);
        assert_eq!(shown(&w), want, "{chip}");
    }
    w.click("Problems, 0 mods");
    assert!(w.says("No problems."));
    w.click("All, 3 mods");
    w.press(Role::ComboBox, "Order");
    w.click("Last changed");
    assert_eq!(shown(&w)[0], "two");
    w.app().find = "LAM".into();
    w.h.run_ok();
    assert_eq!(shown(&w), ["lamp"]);
    w.app().find = "zzz".into();
    w.h.run_ok();
    assert!(w.says("No installed mod has that name."));
    w.app().find.clear();
    w.h.run_ok();
    w.click("Details of lamp, Off");
    assert!(w.says("Installed: 1 file of your own."));
    // The update button of the row leads to the same summary as the panel's.
    let n = w.h.query_all_by_role(Role::Button).filter(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Update"))).count();
    assert!(n >= 1);
    w.click("Cover");
    assert!(!w.on_disk().list && w.can("List"));
}

#[test]
fn updates() {
    let mut w = window("updates", three);
    assert!(w.says("1 update ready."), "the held one does not count");
    assert!(w.find(Role::Button, "Update to v1").is_none());
    // Looked at, and not installed.
    for how in ["Cancel", "Escape"] {
        w.click("Update to v2.0");
        assert!(w.says("Install Clean HUD v2.0") && w.says("mods/hud.dll"));
        if how == "Cancel" { w.click(how) } else { w.h.key_press(Key::Escape) }
        w.h.run_ok();
        assert!(!w.says("Install Clean HUD v2.0"));
        assert_eq!(w.f.at("mods/hud.dll").unwrap(), "old");
        assert!(!w.f.dir.join("home/tmp").exists(), "the download is cleared away");
    }
    w.click("Update to v2.0");
    w.click("Install");
    w.told("Clean HUD v2.0 is installed.", false);
    assert_eq!((w.f.at("mods/hud.dll").unwrap(), w.f.at("mods/two.dll").unwrap()), ("hud 2".into(), "old".into()));
    assert!(w.find(Role::Button, "Update all").is_none());
    w.click("Check for updates");
    w.told("Everything is up to date.", false);
    // Undone, it stays undone.
    w.go("Undo and saves");
    w.click("Undo");
    w.told("Keep this version", false);
    assert_eq!(w.f.at("mods/hud.dll").unwrap(), "old");
    assert!(w.on_disk().mods["github:bob/hud"].hold);
}

#[test]
fn update_all() {
    let mut w = window("update-all", three);
    w.click("Update all");
    w.told("Clean HUD v2.0 is installed.", false);
    assert_eq!((w.f.at("mods/hud.dll").unwrap(), w.f.at("mods/two.dll").unwrap()), ("hud 2".into(), "old".into()));
}

#[test]
fn updates_by_itself_at_the_start() {
    let mut w = window("auto", |f, web| {
        three(f, web);
        f.c.st.ask_before_updates = false;
        web.review("bob/hud", "hud.dll", "2.0");
    });
    w.told("Clean HUD v2.0 is installed.", false);
    assert_eq!((w.f.at("mods/hud.dll").unwrap(), w.f.at("mods/two.dll").unwrap()), ("hud 2".into(), "old".into()));
    assert_eq!(w.app().view.history[0].what, "Updated Clean HUD from v1.0 to v2.0");
}

#[test]
fn what_nobody_reviewed_waits_for_the_button() {
    for (name, reviewed) in [("unreviewed", None), ("older-review", Some("1.5"))] {
        let mut w = window(name, |f, web| {
            three(f, web);
            f.c.st.ask_before_updates = false;
            if let Some(v) = reviewed {
                web.review("bob/hud", "hud.dll", v);
            }
        });
        assert_eq!(w.f.at("mods/hud.dll").unwrap(), "old", "{reviewed:?}");
        w.click("Check for updates");
        w.told("Clean HUD v2.0 is installed.", false);
        assert_eq!(w.f.at("mods/hud.dll").unwrap(), "hud 2");
    }
}

/// The five lists all need aVIary's blocklist, at the same moment. Whoever gets no answer would show what it blocks.
#[test]
fn many_can_ask_for_one_page_at_once() {
    let web = Web::new();
    web.put("example.com/list", "x".repeat(200_000));
    let f = fake("at-once");
    for round in 0..15 {
        let net = Net::faked(f.dir.join(format!("cache-{round}")), &web.base);
        let all: Vec<_> = (0..8).map(|n| (net.clone(), n % 2 * 7200)).map(|(net, ttl)| thread::spawn(move || net.get("https://example.com/list", ttl).map(|b| b.len()))).collect();
        for t in all {
            assert_eq!(t.join().unwrap(), Ok(200_000));
        }
    }
}

#[test]
fn a_list_without_its_signature_is_not_used() {
    let (at, bad) = ("raw.githubusercontent.com/CrumbleCode/aVIary-registry/published/index.json", "bm90IGEgc2lnbmF0dXJl");
    let mut w = window("signed", |_, _| ());
    w.go("Browse");
    assert!(w.app().items.iter().any(|i| i.name == "Nitro"));
    // Somebody else's list: the last good one stays in use.
    let net = Net::faked(w.f.dir.join("sig-cache"), &w.web.base);
    assert!(crate::sources::registry(&net).is_ok());
    w.web.change(at, |a| a.body = br#"{"mods":[]}"#.to_vec());
    w.web.put(&format!("{at}.sig"), bad);
    for f in std::fs::read_dir(w.f.dir.join("sig-cache")).unwrap().flatten().filter(|f| f.path().extension().is_some()) {
        std::fs::remove_file(f.path()).unwrap();
    }
    assert!(String::from_utf8(crate::sources::registry(&net).unwrap()).unwrap().contains("Nitro"));
    let fresh = Net::faked(w.f.dir.join("sig-cache-2"), &w.web.base);
    assert!(crate::sources::registry(&fresh).unwrap_err().contains("signature"));
}

#[test]
fn check_for_updates_installs_them() {
    let mut w = window("check", three);
    // Whoever wants to be asked is only told.
    w.click("Check for updates");
    w.told("1 update ready.", false);
    assert_eq!(w.f.at("mods/hud.dll").unwrap(), "old");

    w.app().w.core().st.ask_before_updates = false;
    w.click("Check for updates");
    w.told("Clean HUD v2.0 is installed.", false);
    assert_eq!((w.f.at("mods/hud.dll").unwrap(), w.f.at("mods/two.dll").unwrap()), ("hud 2".into(), "old".into()));
    w.click("Check for updates");
    w.told("Everything is up to date.", false);
}

#[test]
fn a_mod_from_another_forge_never_updates_from_github() {
    let mut w = window("forge", |f, web| {
        three(f, web);
        f.c.st.ask_before_updates = false;
        let m = f.c.st.mods.get_mut("github:bob/hud").unwrap();
        m.hold = true;
        // The same owner and name on GitHub is somebody else.
        web.release("ned/fog", "v9", &[("fog.dll", b"stranger".to_vec())]);
        let body = b"fog 2".to_vec();
        web.put("codeberg.org/ned/fog/releases/download/v2/fog.dll", body);
        web.put(
            "codeberg.org/api/v1/repos/ned/fog/releases?limit=5&draft=false&pre-release=false",
            r#"[{"tag_name":"v2","assets":[{"name":"fog.dll","browser_download_url":"https://codeberg.org/ned/fog/releases/download/v2/fog.dll"}]}]"#,
        );
        let p = f.puts(&[("mods/fog.dll", "fog 1")]);
        f.c.install("codeberg:ned/fog", Mod { name: "Fog".into(), tag: "v1".into(), forge: "codeberg".into(), repo: "ned/fog".into(), ..Default::default() }, &p).unwrap();
    });
    w.click("Check for updates");
    w.told("Fog v2 is installed.", false);
    assert_eq!(w.f.at("mods/fog.dll").unwrap(), "fog 2");
}

#[test]
fn browsing() {
    let mut w = window("browse", |_, _| ());
    let card = |w: &Win, name: &str| w.names().iter().any(|n| n.starts_with(&format!("{name}, ")));
    assert!(["Nitro", "Clean HUD", "Two Skies", "Speeds", "gta6 rain", "Night Radio", "Boat Trip"].iter().all(|n| card(&w, n)), "{:?}", w.names());
    assert!(!["Starter", "Beach", "Turned Down"].iter().any(|n| card(&w, n)) && !w.says("GTA+"), "launchers, 18+, unlockers and what aVIary turned down stay out");

    // Ctrl+F puts the cursor into the search box.
    w.h.key_press_modifiers(egui::Modifiers::COMMAND, Key::F);
    w.h.run_ok();
    w.h.event(egui::Event::Text("speedometer".into()));
    w.h.run_ok();
    assert!(card(&w, "Clean HUD") && !card(&w, "Nitro"));
    w.app().search = "no such thing".into();
    w.app().stale = true;
    w.h.run_ok();
    assert!(w.says("No mod matches."));
    w.app().search.clear();
    w.app().stale = true;
    w.h.run_ok();

    let chip = |w: &Win, k: &str| w.names().into_iter().find(|n| n.starts_with(&format!("{k}, ")) && (n.ends_with(" mods") || n.ends_with(" mod"))).unwrap();
    for (k, there, gone) in [("Vehicles", "Boat Trip", "Two Skies"), ("Graphics", "Two Skies", "Nitro"), ("Everything", "Nitro", "Starter")] {
        let c = chip(&w, k);
        w.click(&c);
        assert!(card(&w, there) && !card(&w, gone), "{k}");
    }
    for k in KINDS {
        let c = chip(&w, k);
        w.click(&c);
    }
    let c = chip(&w, "Everything");
    w.click(&c);
    w.click("Reviewed");
    assert!(card(&w, "Nitro") && !card(&w, "Clean HUD"));
    w.click("Reviewed");
    w.click("One click");
    assert!(card(&w, "Nitro") && !card(&w, "Night Radio"));
    w.click("One click");

    let names = |w: &mut Win| { let a = w.app(); a.shown.iter().map(|n| a.items[*n].name.clone()).collect::<Vec<_>>() };
    assert_eq!(names(&mut w)[0], "Nitro");
    for (was, now, first) in [("Most popular", "Newest", "gta6 rain"), ("Newest", "By name", "Boat Trip"), ("By name", "Most popular", "Nitro")] {
        w.press(Role::ComboBox, was);
        w.click(now);
        assert_eq!(names(&mut w)[0], first, "{now}");
    }
    let mut was = "All sites";
    for (site, n) in [("aVIary", 1), ("PortWatch", 3), ("GitHub", 2), ("GTA6-Mods.io", 1), ("GTA6-Mods.fr", 1), ("All sites", 8)] {
        w.press(Role::ComboBox, was);
        w.click(site);
        assert_eq!(names(&mut w).len(), n, "{site}");
        was = site;
    }
    // Our own trainer says how to use it, though no reviewer wrote a card for it.
    w.click("Flamingo, Menus");
    assert!(w.says("How to use it") && w.says("F12") && w.says("Needs VISE"));
    w.press(Role::Link, "Created by @BlackPaw21");
    assert_eq!(opened(), "https://github.com/BlackPaw21");
    for (name, url) in ELSEWHERE {
        w.click("More sites");
        w.click(name);
        assert_eq!(opened(), url);
        w.h.key_press(Key::Escape);
        w.h.run_ok();
    }
}

/// The kinds need too much room for a small window as chips, so they are a list there.
#[test]
fn browsing_in_a_small_window() {
    let mut w = window("small", |_, _| ());
    w.h.set_size([980.0, 640.0].into());
    w.go("Browse");
    let first = w.find(Role::Button, "Nitro, Vehicles").unwrap().rect();
    assert!(first.bottom() < 560.0, "the first mods fit on the page: {first:?}");
    w.press(Role::ComboBox, "Kind of mod");
    w.click("Vehicles (2)");
    assert!(w.can("Nitro, Vehicles") && !w.can("Clean HUD, Menus"));
}

#[test]
fn installing_from_the_catalogue() {
    let mut w = window("install", |_, _| ());
    w.click("Nitro, Vehicles");
    assert!(w.says("Hold the horn.") && w.says("F9") && w.says("Needs:") && w.says("vise"));
    w.press(Role::Link, "aVIary");
    assert_eq!(opened(), "https://aviary.at/mods/nitro/");
    w.press(Role::Link, "Source and releases");
    assert_eq!(opened(), "https://github.com/ann/nitro");
    w.click("Install");
    assert!(w.says("Reviewed by aVIary") && w.says("matches its published SHA-256") && w.says("It needs VISE"));
    assert!(w.says("at your own responsibility") && w.says("not scanned for viruses") && w.says("how many stars"));
    assert!(w.says("plugins/nitro.asi") && w.says("plugins/nitro.ini"));
    w.agree();
    w.told("Nitro v1.0 is installed.", false);
    assert_eq!(w.f.at("plugins/nitro.asi").unwrap(), "nitro 1");
    assert_eq!(w.app().view.saves.len(), 1, "the saves are copied first");

    // Everything on an installed mod's panel.
    write(&w.f.c.st.runner.at("plugins/nitro.ini"), "power=9");
    w.click("Check files");
    w.told("Changed since install: plugins/nitro.ini.", false);
    std::fs::remove_file(w.f.c.st.runner.at("plugins/nitro.asi")).unwrap();
    w.click("Check files");
    w.told("Missing: plugins/nitro.asi. Reinstall Nitro to repair it.", false);
    w.click("Reinstall");
    w.click("Install");
    w.told("Kept your settings in nitro.ini", false);
    assert_eq!((w.f.at("plugins/nitro.asi").unwrap(), w.f.at("plugins/nitro.ini").unwrap()), ("nitro 1".into(), "power=9".into()));
    w.press(Role::Switch, "Keep this version, skip its updates");
    assert!(w.on_disk().mods["github:ann/nitro"].hold);
    w.press(Role::Switch, "Keep this version, skip its updates");
    assert!(!w.on_disk().mods["github:ann/nitro"].hold);
    w.click("Remove");
    w.told("Removed Nitro.", false);
    assert_eq!((w.f.at("plugins/nitro.asi"), w.f.at("plugins/nitro.ini")), (None, None));

    // Mods without files to fetch open their page.
    w.click("Night Radio, Audio");
    w.click("Open its page");
    assert_eq!(opened(), "https://gta6-mods.io/mods/radio");
}

#[test]
fn choosing_between_files_and_folders() {
    let mut w = window("ask", |_, _| ());
    w.click("Two Skies, Graphics");
    w.click("Install");
    assert!(w.says("Which Two Skies?") && w.can("Day.zip"));
    w.press(Role::Link, "Open its page");
    assert_eq!(opened(), "https://github.com/cat/two");
    w.click("Cancel");
    assert!(!w.says("Which Two Skies?"));
    w.click("Install");
    w.click("Night.zip");
    w.h.query_all_by_role(Role::Button).filter(|n| n.accesskit_node().label().as_deref() == Some("Install")).last().unwrap().click();
    w.h.run_ok();
    w.idle();
    w.told("Two Skies v1 is installed.", false);
    assert_eq!(w.f.at("mods/two.dll").unwrap(), "night");

    w.click("Speeds, Loaders");
    w.click("Install");
    assert!(w.says("several versions of the same files"));
    w.click("slow");
    w.h.query_all_by_role(Role::Button).filter(|n| n.accesskit_node().label().as_deref() == Some("Install")).last().unwrap().click();
    w.h.run_ok();
    w.idle();
    assert_eq!(w.f.at("plugins/s.asi").unwrap(), "slow");
}

#[test]
fn files_the_user_brings() {
    let mut w = window("bring", |_, _| ());
    let own = |w: &Win, name: &str, body: &[u8]| { let p = w.f.dir.join(name); std::fs::write(&p, body).unwrap(); p };
    let lamp = own(&w, "lamp.dll", b"lamp");
    w.go("My mods");
    // The dialog closed without a choice, then with one.
    w.click("Add a file");
    w.silent();
    CHOICE.set(Some(lamp.clone()));
    w.click("Add a file");
    assert!(w.says("Install lamp") && w.says("You brought this file yourself"));
    w.click("Install");
    w.told("lamp is installed.", false);
    assert_eq!(w.f.at("mods/lamp.dll").unwrap(), "lamp");

    // Two at once: one after the other. While something hovers, the window says what will happen.
    let (a, b) = (own(&w, "a.zip", &zip(&[("mods/a.dll", "a")])), own(&w, "b.luau", b"b"));
    w.h.input_mut().hovered_files.push(Default::default());
    w.h.step();
    w.h.input_mut().hovered_files.clear();
    for f in [a, b] {
        w.h.input_mut().dropped_files.push(Arc::new(Dropped(f)));
    }
    w.h.step();
    w.until("the first file", |x| x.ready.is_some());
    w.h.run_ok();
    w.click("Install");
    w.until("the second file", |x| x.ready.is_some());
    w.h.run_ok();
    w.click("Install");
    assert_eq!((w.f.at("mods/a.dll"), w.f.at("scripts/b.luau")), (Some("a".into()), Some("b".into())));

    // What cannot be a mod is refused in words that help.
    let bad = [
        (own(&w, "notes.txt", b"hi"), "is not something Mangrove can open"),
        (own(&w, "broken.zip", b"PK no"), "This zip file is damaged"),
        (own(&w, "empty.zip", &zip(&[("readme.md", "hi")])), "nothing in this download"),
        (own(&w, "evil.zip", &zip(&[("../../evil.dll", "x")])), "unsafe entry"),
        (own(&w, "LocalMember.zip", &zip(&[("mods/m.dll", "x")])), "has to be paid for"),
        (w.f.dir.join("demo"), "That is a folder."),
        (w.f.dir.join("gone.zip"), "gone.zip"),
    ];
    for (p, why) in bad {
        w.app().note = None;
        w.drop_file(&p);
        w.idle();
        if w.says("Install empty") {
            w.click("Install");
        }
        w.told(why, true);
    }
}

#[test]
fn undo_and_saves() {
    let mut w = window("undo", three);
    w.go("Undo and saves");
    w.click("Copy saves now");
    w.told("Your saves are copied.", false);
    w.click("Copy saves now");
    w.told("already matches", false);
    write(&w.f.c.st.runner.at("data/T1/saves/a/s1"), "save two");
    w.click("Restore");
    w.click("Cancel");
    assert_eq!(w.f.at("data/T1/saves/a/s1").unwrap(), "save two");
    w.click("Restore");
    w.h.query_all_by_role(Role::Button).filter(|n| n.accesskit_node().label().as_deref() == Some("Restore")).last().unwrap().click();
    w.h.run_ok();
    w.idle();
    w.told("Your saves are restored.", false);
    assert_eq!(w.f.at("data/T1/saves/a/s1").unwrap(), "save one");
    assert_eq!(w.app().view.saves.len(), 2);
    w.click("Open");
    assert!(opened().contains("saves"));
    w.click("Undo");
    w.told("Undone: Installed two v0.5.", false);
    assert_eq!(w.f.at("mods/two.dll"), None);
}

#[test]
fn settings() {
    let mut w = window("settings", |_, _| ());
    w.go("Settings");
    // A cancelled dialog changes nothing.
    w.click("Add a runner");
    w.silent();
    let first = w.on_disk().runner;
    assert_eq!(first.kind.id, "demo", "the registry named it");
    write(&w.f.dir.join("second/lean.exe"), "x");
    CHOICE.set(Some(w.f.dir.join("second/lean.exe")));
    w.click("Add a runner");
    let s = w.on_disk();
    assert_eq!((&*s.runner.kind.id, s.runner.exe.clone(), s.others.len()), ("lean", w.f.dir.join("second/lean.exe"), 1));
    // Nitro is a plugin, which this runner ignores. Players say that Speeds does not work on it.
    w.go("Browse");
    assert!(!w.says("Nitro, Vehicles") && !w.says("Speeds, Loaders") && w.says("Clean HUD, Menus"));
    w.go("Settings");
    w.press(Role::ComboBox, "Lean");
    w.click("Demo");
    assert!(w.on_disk().runner == first);
    w.press(Role::ComboBox, "Demo by ann");
    w.click("Twin by zoe");
    assert_eq!((&*w.on_disk().runner.kind.id, w.on_disk().others.len()), ("twin", 1), "the same program under another name");
    let other = "One that Mangrove does not know";
    w.press(Role::ComboBox, "Twin by zoe");
    w.click(other);
    assert_eq!((&*w.on_disk().runner.kind.id, &*w.on_disk().runner.kind.name, w.on_disk().others.len()), ("", "demo", 1), "one that nobody lists");
    // The next start keeps that answer. Without one it names the runner from the registry.
    let odd = w.on_disk().runner;
    for (told, id) in [(true, ""), (false, "demo")] {
        let next = window(&format!("settings-next-{told}"), |f, _| f.c.st.runner = Runner { told, ..odd.clone() });
        assert_eq!(next.on_disk().runner.kind.id, id);
    }
    w.press(Role::ComboBox, other);
    w.click("Demo by ann");
    assert!(w.on_disk().runner == Runner { told: true, ..first }, "every answer can be taken back");
    // A program that one listed runner has is that runner, but whoever chose it can still take that back.
    w.press(Role::ComboBox, "Demo");
    w.click("Lean");
    assert!(!w.says("Yours is:"));
    let lean = w.on_disk().runner;
    let odd = Runner::unlisted(&lean.exe);
    w.app().change_runner(odd);
    w.idle();
    w.press(Role::ComboBox, other);
    w.click("Lean");
    assert!(w.on_disk().runner == Runner { told: true, ..lean } && w.says("Yours is:"));
    w.press(Role::ComboBox, "Lean");
    w.click("Demo");
    w.go("Browse");
    assert!(w.says("Nitro, Vehicles") && w.says("Speeds, Loaders"));
    w.click("Works on Demo");
    assert!(w.says("Clean HUD, Menus") && !w.says("Nitro, Vehicles"));
    w.click("Works on Demo");
    w.go("Settings");
    CHOICE.set(Some(r"C:\Windows\System32\whoami.exe".into()));
    w.h.query_all_by_role(Role::Button).filter(|n| n.accesskit_node().label().as_deref() == Some("Choose")).last().unwrap().click();
    w.h.run_ok();
    w.idle();
    assert!(w.on_disk().launcher.ends_with("whoami.exe"));

    for name in ["Install updates by itself", "Check every download with Microsoft Defender", "Daylight colours"] {
        w.press(Role::Switch, name);
    }
    let s = w.on_disk();
    assert_eq!((s.ask_before_updates, s.scan, s.day), (true, true, true));
    w.click("Open the runner's folder");
    assert!(opened().ends_with("demo"));
    w.click("Open Mangrove's data");
    assert!(opened().ends_with("home"));

    // A job is running: the switch still counts, at once and on disk.
    let gate = w.app().w.core.clone();
    let gate = gate.lock().unwrap();
    w.app().busy = Some("Working".into());
    w.app().page = Page::Settings;
    w.h.run_steps(2);
    w.find(Role::Switch, "Daylight colours").unwrap().click();
    w.h.run_steps(3);
    assert!(!w.app().view.st.day && w.on_disk().day);
    drop(gate);
    w.h.run_steps(2);
    assert!(!w.on_disk().day && !w.app().view.st.day);
}

#[test]
fn mangrove_updates_itself() {
    let repo = own::PAGE.trim_start_matches("https://github.com/");
    let new = |web: &Web, tag: &str, says: &str| web.release(repo, tag, &[("Mangrove-windows-x64.zip", zip(&[("Mangrove.exe", says), ("LICENSE.txt", "MIT"), ("data/state.json", "{}")]))]);
    let mut w = window("own", |f, _| write(&f.dir.join("home/Mangrove.exe"), "old one"));
    let (exe, old) = (w.f.dir.join("home/Mangrove.exe"), w.f.dir.join("home/Mangrove.old"));
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();

    // No release, or none that is newer: nothing is offered.
    assert!(!w.says("Update Mangrove"));
    w.go("Settings");
    w.click("Check for a new version");
    w.told("There is no published Mangrove release yet.", true);
    new(&w.web, own::VERSION, own::VERSION);
    w.click("Check for a new version");
    w.told("This is the newest Mangrove.", false);
    w.press(Role::Link, "What is new");
    assert!(opened().ends_with("/BlackPaw21/ManGrove-Release/releases"));

    // Whatever is wrong with the new one, the old one stays.
    new(&w.web, "v9.0", "a broken program");
    w.click("Check for a new version");
    w.told("Mangrove v9.0 is out.", false);
    w.click("Update to v9.0");
    w.told("does not start on this computer", true);
    let zip_at = format!("github.com/{repo}/releases/download/v9.0/Mangrove-windows-x64.zip");
    new(&w.web, "v9.0", "v9.0");
    w.app().w.net = Net::faked(w.f.dir.join("home/cache2"), &w.web.base);
    w.web.change(&zip_at, |a| a.body[40] ^= 1);
    w.click("Update Mangrove");
    w.told("does not match its published checksum", true);
    w.web.change(&format!("api.github.com/repos/{repo}/releases/latest"), |a| a.body = String::from_utf8_lossy(&a.body).replace("sha256:", "md5:").into_bytes());
    w.app().w.net = Net::faked(w.f.dir.join("home/cache3"), &w.web.base);
    w.click("Update Mangrove");
    w.told("no published checksum", true);
    assert!(read(&exe) == "old one" && !old.exists() && !w.app().restart);

    // The start finds it, and one press puts it in place. Records stay as they are.
    let before = read(&w.f.dir.join("home/state.json"));
    new(&w.web, "v9.0", "v9.0");
    w.app().w.net = Net::faked(w.f.dir.join("home/cache4"), &w.web.base);
    w.app().own = None;
    w.app().start();
    w.idle();
    w.go("My mods");
    w.click("Update Mangrove");
    w.told("starts again", false);
    assert!(w.app().restart && read(&exe) == "v9.0" && read(&old) == "old one" && read(&w.f.dir.join("home/LICENSE.txt")) == "MIT");
    assert_eq!(read(&w.f.dir.join("home/state.json")), before);
    own::tidy(&w.f.dir.join("home"));
    assert!(!old.exists() && exe.exists());
}

#[test]
fn play_and_a_running_game() {
    let mut w = window("play", three);
    let play = |w: &mut Win, words: &str, bad: bool| {
        w.find(Role::Button, "Play").unwrap().click();
        w.until("an answer", |a| a.note.is_some());
        w.h.run_ok();
        w.told(words, bad);
    };
    play(&mut w, "Opened hostname.", false);
    let set = |w: &mut Win, to: &str| {
        w.app().view.st.launcher = to.into();
        w.app().unsaved = Some(w.app().view.st.clone());
        w.idle();
    };
    set(&mut w, "");
    play(&mut w, "Choose the launcher that Play opens in Settings first.", true);
    write(&w.f.c.st.runner.at("demo-launcher.exe"), "no program");
    play(&mut w, "The launcher did not start.", true);

    // Play does not wait for a job, and its failure is not hidden behind what the job says.
    w.app().busy = Some("Looking for updates".into());
    w.h.step();
    assert!(w.says("Looking for updates"));
    w.find(Role::Button, "Play").unwrap().click();
    w.until("an answer", |a| a.note.is_some());
    w.h.run_steps(2);
    assert!(w.says("The launcher did not start.") && !w.says("Looking for updates"));
    w.app().w.send(Msg::Done(Ok("Everything is up to date.".into())));
    w.idle();
    w.told("The launcher did not start.", true);

    let exe = w.f.c.st.runner.at("demo.exe");
    std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
    let mut game = Command::new(&exe).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
    let look = |w: &mut Win| { w.app().looked -= Duration::from_secs(9); w.h.run_ok(); };
    look(&mut w);
    let said = w.says("The game is running. Close it to change mods.");
    let locked = !w.can("Update to v2.0") && w.find(Role::Button, "Play").is_none() && w.find(Role::Switch, "lamp").unwrap().accesskit_node().is_disabled() && w.find(Role::Switch, "All mods, 3 of 3 on").unwrap().accesskit_node().is_disabled();
    w.click("Check for updates");
    let told = w.app().note.take();
    let _ = game.kill();
    let _ = game.wait();
    assert!(said && locked);
    assert_eq!(told, Some(("1 update ready. Close the game first, then check again.".into(), false)));
    look(&mut w);
    assert!(w.can("Play") && w.can("Update to v2.0"));
}

#[test]
fn taking_over_files_that_are_already_there() {
    let mut w = window("manage", |f, _| write(&f.c.st.runner.at("mods/disabled/off.dll"), "x"));
    w.go("My mods");
    w.click("Manage");
    w.told("is managed now.", false);
    w.app().pick = None;
    w.h.run_ok();
    w.click("Manage");
    assert!(!w.says("Not managed yet"));
    assert_eq!((w.is_on("local:old"), w.is_on("local:off")), (Some(true), Some(false)));
}

#[test]
fn the_runner_switched_its_mods_folder_off() {
    let mut w = window("halted", |f, _| write(&f.c.st.runner.at("mods/all-off.txt"), "off"));
    w.go("My mods");
    assert!(w.says("Demo has its own mods folder switched off, so nothing in it loads."));
    w.click("Switch it on");
    w.told("The mods folder is on again.", false);
    assert!(!w.says("so nothing in it loads") && w.f.at("mods/all-off.txt").is_none());
}

#[test]
fn without_a_runner() {
    let mut w = window("nowhere", |f, _| f.c.st.runner = Default::default());
    assert!(w.says("Mangrove needs to know your runner.") && !w.can("Play"));
    w.click("Speeds, Loaders");
    assert!(!w.can("Install"));
    CHOICE.set(Some(w.f.dir.join("demo/demo.exe")));
    w.click("Choose your runner");
    assert!(w.can("Play") && w.can("Install"));
    assert_eq!(w.on_disk().runner.dir(), w.f.dir.join("demo"));
}

#[test]
fn no_internet() {
    let web = Web::new();
    let mut w = window_on("offline", web, |_, _| ());
    w.idle();
    w.go("Browse");
    assert!(w.says("The mod lists could not be read.") && w.says("No answer from aVIary, PortWatch, GitHub and 2 more."), "{:?}", w.names());
    w.go("Settings");
    assert!(w.says("PortWatch") && w.says("no answer ("));
    w.go("Browse");
    w.web.lists();
    w.click("Try again");
    assert!(w.says("Clean HUD") && !w.says("No answer from"));
}

#[test]
fn downloads_that_go_wrong() {
    let mut w = window("bad", three);
    let file = "github.com/bob/hud/releases/download/v2.0/hud.dll";
    let fails = |w: &mut Win, why: &str, spoil: &dyn Fn(&mut Answer)| {
        w.web.change(file, spoil);
        w.click("Update to v2.0");
        w.told(why, true);
        assert_eq!(w.f.at("mods/hud.dll").unwrap(), "old", "{why}");
        assert!(core::walk(&w.f.dir.join("home/tmp")).is_empty(), "{why}: nothing stays behind");
        w.web.put(file, b"hud 2".to_vec());
    };
    fails(&mut w, "answered 500", &|a| a.code = 500);
    fails(&mut w, "does not match its published checksum", &|a| a.body = b"evil!".to_vec());
    fails(&mut w, "Download", &|a| a.cut = 1000);

    // A long download can be stopped.
    w.web.change(file, |a| (a.slow, a.body) = (true, vec![7; 2_000_000]));
    w.find(Role::Button, "Update to v2.0").unwrap().click();
    w.until("the download", |a| a.busy.as_ref().is_some_and(|b| b.contains('%')));
    w.h.step();
    let start = Instant::now();
    w.find(Role::Button, "Stop").unwrap().click();
    w.h.run_steps(2);
    w.idle();
    assert!(start.elapsed() < Duration::from_secs(2));
    w.told("Stopped. Nothing was changed.", false);

    // GitHub's hourly limit is used up: the release page answers instead.
    w.web.release("bob/hud", "v2.0", &[("hud.dll", b"hud 2".to_vec())]);
    let _ = std::fs::remove_dir_all(w.f.dir.join("home/cache"));
    std::fs::create_dir_all(w.f.dir.join("home/cache")).unwrap();
    w.web.change("api.github.com/repos/bob/hud/releases/latest", |a| a.code = 403);
    let sum = core::hex(&sha2::Sha256::digest(b"hud 2"));
    w.web.put("github.com/bob/hud/releases/expanded_assets/v2.0", format!(r#"<a href="/bob/hud/releases/download/v2.0/hud.dll">hud.dll</a> sha256:{sum}"#));
    w.click("Update to v2.0");
    assert!(w.says("matches its published SHA-256"));
    w.click("Install");
    assert_eq!(w.f.at("mods/hud.dll").unwrap(), "hud 2");
}

#[test]
fn an_update_by_itself_takes_no_older_and_no_other_file() {
    // The release page knows v2.0, the list of files still shows v1.0.
    let mut w = window("lag", |f, web| {
        three(f, web);
        f.c.st.ask_before_updates = false;
        web.release("bob/hud", "v1.0", &[("hud.dll", b"hud 1 again".to_vec())]);
        web.change("github.com/bob/hud/releases/latest", |a| a.head = "Location: https://github.com/bob/hud/releases/tag/v2.0\r\n".into());
    });
    w.click("Check for updates");
    w.told("cannot be read yet", true);
    assert_eq!(w.f.at("mods/hud.dll").unwrap(), "old");

    let mut w = window("variant", |f, web| {
        three(f, web);
        f.c.st.ask_before_updates = false;
        f.c.st.mods.get_mut("github:bob/hud").unwrap().asset = "Hud-night-1.0.dll".into();
    });
    w.click("Check for updates");
    w.told("now offers hud.dll instead of Hud-night-1.0.dll", true);
    assert_eq!(w.f.at("mods/hud.dll").unwrap(), "old");
}

#[test]
fn nothing_leaves_the_window() {
    let mut w = window("size", three);
    w.app().own = Some("v9.0".into());
    for day in [false, true] {
        w.app().view.st.day = day;
        for (size, open, found) in [([980.0, 640.0], false, false), ([980.0, 640.0], true, true), ([1240.0, 800.0], true, true), ([2560.0, 1400.0], true, true)] {
            w.h.set_size(size.into());
            for page in ["My mods", "Browse", "Undo and saves", "Settings"] {
                w.app().pick = open.then(|| "github:bob/hud".into());
                w.app().view.found = found;
                w.go(page);
                let (screen, area) = (Rect::from_min_size(pos2(0.0, 0.0), size.into()), w.app().area);
                let mut cards: Vec<Rect> = vec![];
                for n in w.h.root().children_recursive() {
                    let a = n.accesskit_node();
                    let Some(b) = a.bounding_box() else { continue };
                    let r = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
                    let named = a.label().or(a.value()).unwrap_or_default();
                    // The menu, the page and the details beside it each keep to their own columns.
                    if r.is_positive() && !named.is_empty() && a.role() != Role::Window {
                        let end = if r.left() < area.left() - 1.0 { area.left() } else if r.left() < area.right() { area.right() } else { screen.right() };
                        assert!(r.right() <= end + 1.0, "{named:?} on {page} at {size:?} ends at {} and not before {end}", r.right());
                    }
                    if [Role::Button, Role::Switch, Role::Tab, Role::Link, Role::ComboBox, Role::TextInput].contains(&a.role()) && r.is_positive() && !named.is_empty() {
                        assert!(r.left() >= -1.0 && r.right() <= screen.right() + 1.0, "{named:?} on {page} at {size:?}: {r:?}");
                        if page == "Browse" && r.height() > 100.0 {
                            assert!(cards.iter().all(|c| !c.shrink(1.0).intersects(r)), "{named:?} lies over another card at {size:?}");
                            cards.push(r);
                        }
                    }
                }
            }
        }
    }
}

/// The row at the top of a page holds its title and its buttons side by side, whatever the window's width.
#[test]
fn the_top_row_has_room() {
    let mut w = window("top", three);
    for wide in (980..1340).step_by(12) {
        w.h.set_size([wide as f32, 700.0].into());
        for page in ["My mods", "Browse"] {
            w.go(page);
            let area = w.app().area;
            let mut row: Vec<(String, Rect)> = vec![];
            for n in w.h.root().children_recursive() {
                let a = n.accesskit_node();
                let (Some(name), Some(b)) = (a.label().or(a.value()), a.bounding_box()) else { continue };
                let r = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
                if [Role::Button, Role::Switch, Role::TextInput, Role::Label].contains(&a.role()) && area.expand(1.0).contains_rect(r) && r.top() < area.top() + 20.0 {
                    if let Some(o) = row.iter().find(|o| o.1.shrink(1.0).intersects(r)) {
                        panic!("{name:?} lies over {:?} at {wide}", o.0);
                    }
                    row.push((name, r));
                }
            }
            assert!(row.len() >= if page == "Browse" { 3 } else { 6 }, "{row:?}");
        }
    }
}

/// Zooming in stops where the pages would no longer fit.
#[test]
fn zoom_has_a_limit() {
    // 1240 by 800 points at first, seen at twice and then at 1.1 times the size.
    assert_eq!(zoom(vec2(620.0, 400.0), 2.0), 1.25);
    assert_eq!(zoom(vec2(1240.0, 800.0) / 1.1, 1.1), 1.1);
    assert_eq!((zoom(LEAST, 1.0), zoom(vec2(500.0, 300.0), 1.0), zoom(LEAST * 2.0, 0.5)), (1.0, 1.0, 0.5));
}

/// Switching a filter on must not move the ones beside it.
#[test]
fn filters_keep_their_place() {
    let mut w = window("place", three);
    let at = |w: &Win, name: &str| w.find(Role::Button, name).unwrap().rect();
    w.go("Browse");
    let still = at(&w, "Works on Demo");
    w.click("Reviewed");
    w.click("One click");
    assert_eq!(at(&w, "Works on Demo"), still);
    w.go("My mods");
    let (cover, add) = (at(&w, "Cover"), at(&w, "Add a file"));
    w.click("List");
    assert_eq!((at(&w, "Cover"), at(&w, "Add a file")), (cover, add));
    let still = at(&w, "Problems, 0 mods");
    w.click("Updates, 1 mod");
    assert_eq!(at(&w, "Problems, 0 mods"), still);
    let play = at(&w, "Play");
    w.app().running = true;
    w.h.step();
    assert_eq!(at(&w, "Playing"), play);
}

/// A mod's needs lead to the mod that is meant.
#[test]
fn needs_are_links() {
    let mut w = window("needs", |_, web| {
        web.change("raw.githubusercontent.com/CrumbleCode/aVIary-registry/published/index.json", |a| a.body = String::from_utf8(a.body.clone()).unwrap().replace(r#""requires":["vise"]"#, r#""requires":["nitro"]"#).into());
    });
    w.go("Browse");
    w.click("Nitro, Vehicles");
    w.press(Role::Link, "Nitro");
    assert!(w.app().page == Page::Browse && w.app().pick.is_some());
}

/// Tab, Space and Enter are enough, and every control can be reached.
#[test]
fn without_a_mouse() {
    let mut w = window("keys", three);
    let mut reached: Vec<String> = vec![];
    for _ in 0..60 {
        w.h.key_press(Key::Tab);
        w.h.run_ok();
        let on = w.h.root().children_recursive().find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label());
        reached.extend(on);
    }
    for name in ["My mods", "Browse", "Undo and saves", "Settings", "Play", "Update all", "All mods, 3 of 3 on", "Add a file", "Check for updates", "Details of hud, v1.0", "hud", "Update to v2.0", "lamp", "Manage", "List"] {
        assert!(reached.iter().any(|r| r == name), "{name:?} cannot be reached: {reached:?}");
    }
    let to = |w: &mut Win, role: Role, label: &str, key: Key| {
        w.find(role, label).unwrap().focus();
        w.h.run_ok();
        w.h.key_press(key);
        w.h.run_ok();
        w.idle();
    };
    to(&mut w, Role::Switch, "lamp", Key::Space);
    assert_eq!(w.is_on("local:lamp"), Some(false));
    to(&mut w, Role::Button, "Details of hud, v1.0", Key::Enter);
    assert!(w.says("Installed: v1.0 with 1 file."));
    to(&mut w, Role::Tab, "Browse", Key::Enter);
    assert!(w.find(Role::TextInput, "Search all sites").is_some());
    // A list opens, closes on the choice and gives the focus back.
    to(&mut w, Role::ComboBox, "Order", Key::Space);
    assert!(w.can("Newest"));
    to(&mut w, Role::Button, "Newest", Key::Enter);
    assert!(!w.can("Newest") && w.app().sort == Sort::Newest);
    assert!(w.find(Role::ComboBox, "Order").unwrap().is_focused());
    to(&mut w, Role::Button, "More sites", Key::Enter);
    to(&mut w, Role::Button, ELSEWHERE[0].0, Key::Enter);
    assert!(opened() == ELSEWHERE[0].1 && !w.can(ELSEWHERE[0].0));
    to(&mut w, Role::Button, "Two Skies, Graphics", Key::Enter);
    assert!(w.says("Installed: v0.5"));
    to(&mut w, Role::Tab, "Settings", Key::Space);
    to(&mut w, Role::Switch, "Daylight colours", Key::Space);
    assert!(w.on_disk().day);
}

#[test]
fn only_web_pages_are_opened() {
    for bad in ["http://a.b", "file:///c:/x.exe", "https://a.b/\" & calc", "https://a.b/x y", "C:\\x.exe", "https://a.b\\c", ""] {
        open_page(bad);
        assert_eq!(opened(), "", "{bad}");
    }
    open_page("https://a.b/,/root,x.exe");
    assert_eq!(opened(), "https://a.b/%2C/root%2Cx.exe");
}

/// A program that the search takes for one. `demo.exe` and `lean.exe` are runners in the registry.
fn runner_at(dir: &Path, rel: &str) {
    write(&dir.join("pc").join(rel), "MZ");
}

#[test]
fn a_new_runner_is_found_and_takes_the_mods_along() {
    let mut w = window("found", |f, web| {
        three(f, web);
        write(&f.c.st.runner.at("mods/hud.dll"), "old");
        f.c.set_on("local:lamp", false).unwrap();
        runner_at(&f.dir, "games/new/lean.exe");
        runner_at(&f.dir, "games/new backup/lean.exe");
        write(&f.dir.join("pc/fake/lean.exe"), "no program");
    });
    let lean = w.f.dir.join("pc/games/new");
    // Mangrove found it by itself, lists it, and asks before it copies anything.
    assert!(w.says("New runner: Lean") && w.on_disk().others.len() == 1, "{:?}", w.names());
    assert!(w.on_disk().runner.kind.id == "demo" && !lean.join("mods").exists());
    assert!(["hud v1.0", "lamp", "two v0.5"].iter().all(|n| w.find(Role::CheckBox, n).is_some()), "every mod is in the list: {:?}", w.names());
    assert!(w.can("Copy 3 mods"));
    w.press(Role::CheckBox, "two v0.5");
    w.click("Copy 2 mods");
    w.told("Copied 2 mods to Lean.", false);
    let s = w.on_disk();
    assert_eq!((&*s.runner.kind.id, s.mods.len(), s.others.len(), s.others[0].mods.len()), ("lean", 2, 1, 3));
    assert!(lean.join("mods/hud.dll").is_file() && lean.join("mods/disabled/lamp.dll").is_file() && !lean.join("mods/two.dll").exists());
    assert!(w.is_on("local:lamp") == Some(false) && w.says("1 of 2 mods on"));
    // The rest follows from Settings, where the ones that are there already cannot be chosen.
    w.go("Settings");
    w.click("Copy mods");
    assert!(w.says("Copy mods to another runner") && w.says("Copy 1 mod") && !w.says("Do not list this runner"));
    assert!(w.find(Role::CheckBox, "hud v1.0").unwrap().accesskit_node().is_disabled());
    w.click("Not now");
    assert!(w.app().carry.is_none() && w.on_disk().mods.len() == 2);
    // With everything there, it suggests the way back, where nothing is left to copy.
    w.click("Copy mods");
    w.click("Copy 1 mod");
    w.go("Settings");
    w.click("Copy mods");
    assert!(w.find(Role::ComboBox, "Lean").is_some() && !w.can("Copy 0 mods") && w.says("Copy 0 mods"));
}

#[test]
fn a_runner_that_nobody_wants_stays_away() {
    let mut w = window("ignored", |f, web| {
        three(f, web);
        runner_at(&f.dir, "new/lean.exe");
    });
    w.press(Role::Link, "Do not list this runner");
    let s = w.on_disk();
    assert!(s.others.is_empty() && s.ignored == [w.f.dir.join("pc/new/lean.exe")] && w.app().carry.is_none());
    w.go("Settings");
    w.click("Find runners");
    w.told("There is no other runner on this PC.", false);
    // A second one turns up later. "Not now" keeps it in the list and does not ask twice.
    runner_at(&w.f.dir, "more/demo.exe");
    w.click("Find runners");
    assert!(w.says("New runner: Demo") && w.on_disk().others.len() == 1);
    w.click("Not now");
    w.app().note = None;
    w.click("Find runners");
    w.told("There is no other runner on this PC.", false);
    // Added by hand, the unwanted one is back, and is asked about like a new one.
    // The search may still be running then.
    CHOICE.set(Some(w.f.dir.join("pc/new/lean.exe")));
    w.app().searching = true;
    w.find(Role::Button, "Add a runner").unwrap().click();
    w.h.run_steps(5);
    w.app().searching = false;
    w.idle();
    assert!(w.says("New runner: Lean") && w.on_disk().runner.kind.id == "lean" && w.on_disk().mods.is_empty());
    w.click("Copy 3 mods");
    assert_eq!(w.on_disk().mods.len(), 3);
}

#[test]
fn runners_without_mods_are_only_mentioned() {
    let mut w = window("mentioned", |f, _| runner_at(&f.dir, "new/lean.exe"));
    assert!(w.app().carry.is_none());
    w.told("Found Lean. You can change between runners in Settings.", false);
    w.go("Settings");
    assert!(!w.can("Copy mods"));
}

#[test]
fn a_rival_is_switched_off() {
    let web = Web::new();
    web.lists();
    let at = "raw.githubusercontent.com/CrumbleCode/aVIary-registry/published/index.json";
    let sum = web.release("ann/nitro", "v1.0", &[("nitro.dll", b"nitro".to_vec())]);
    let one = |id: &str, name: &str, foes: &[&str], file: &str| serde_json::json!({"id": id, "name": name, "category": ["vehicles"], "conflicts": foes, "claims": {"hotkeys": ["F9"]},
        "versions": [{"version": "1.0", "install": [{"from": file, "to": format!("{{exe}}/mods/{file}")}], "asset": {"url": format!("https://github.com/ann/nitro/releases/download/v1.0/{file}"), "sha256": sum}}]});
    let index = serde_json::json!({"builds": [{"id": "demo", "name": "Demo", "exe": ["demo.exe"], "mods_dirs": ["{exe}/mods"]}],
        "mods": [one("nitro", "Nitro", &["turbo"], "nitro.dll"), one("turbo", "Turbo", &[], "turbo.dll"), one("horn", "Horn", &[], "nitro.dll")]});
    web.put(at, index.to_string());
    let mut w = window_on("rival", web, |f, _| {
        let p = f.puts(&[("mods/turbo.dll", "x")]);
        f.c.install("aviary:turbo", Mod { name: "Turbo".into(), tag: "1.0".into(), ..Default::default() }, &p).unwrap();
    });
    w.idle();
    let (nitro, horn) = ("aviary:nitro".to_string(), "aviary:horn".to_string());
    // Both use F9 and exclude each other: the dialog says so before, and the new one wins.
    w.go("Browse");
    w.click("Nitro, Vehicles");
    w.click("Install");
    assert!(w.says("does not work together with Turbo. Turbo is switched off."), "{:?}", w.names());
    w.agree();
    w.told("Switched off Turbo, because it does not work together with Nitro.", false);
    assert_eq!((w.is_on(&nitro), w.is_on("aviary:turbo")), (Some(true), Some(false)));
    // The switch works the other way round too, and only while Settings allows it.
    w.go("My mods");
    w.press(Role::Switch, "Turbo");
    assert_eq!((w.is_on(&nitro), w.is_on("aviary:turbo")), (Some(false), Some(true)));
    w.told("Switched off Nitro, because it does not work together with Turbo.", false);
    w.go("Settings");
    w.press(Role::Switch, "Resolve conflicts by itself");
    assert!(w.on_disk().leave_conflicts);
    w.go("My mods");
    w.press(Role::Switch, "Nitro");
    assert_eq!((w.is_on(&nitro), w.is_on("aviary:turbo")), (Some(true), Some(true)));
    // A mod with the same file: refused as before, or it takes the place of the other one.
    w.go("Browse");
    w.click("Horn, Vehicles");
    w.click("Install");
    w.agree();
    w.told("nitro.dll", true);
    assert!(!w.on_disk().mods.contains_key(&horn) && w.is_on(&nitro) == Some(true));
    w.go("Settings");
    w.press(Role::Switch, "Resolve conflicts by itself");
    w.go("Browse");
    w.click("Horn, Vehicles");
    w.click("Install");
    assert!(w.says("Nitro is removed first."), "{:?}", w.names());
    w.agree();
    w.told("Removed Nitro for it.", false);
    assert!(w.is_on(&horn) == Some(true) && !w.on_disk().mods.contains_key(&nitro));
}

#[test]
fn saves_change_runners() {
    let mut w = window("trip", |f, _| {
        write(&f.dir.join("pc/lean/lean.exe"), "x");
        f.c.st.others.push(crate::core::Other { runner: crate::runner::find(&[], &f.dir.join("pc/lean/lean.exe")), ..Default::default() });
    });
    let lean = w.f.dir.join("pc/lean/data/T1/saves/a/s1");
    w.go("Undo and saves");
    w.click("Copy to another runner");
    assert!(w.says("Copy your game saves") && w.says("Start the game once with lean first") && !w.can("Copy saves"));
    w.click("Cancel");
    // After its first start there is a folder, which is empty.
    std::fs::create_dir_all(lean.parent().unwrap()).unwrap();
    w.click("Copy to another runner");
    assert!(w.says("lean: no saves yet.") && w.says("Demo: last saved"), "{:?}", w.names());
    w.click("Copy saves");
    w.told("Your saves are in lean now.", false);
    assert_eq!(std::fs::read_to_string(&lean).unwrap(), "save one");
    // Played on there: the newer ones are suggested for the way back.
    std::fs::write(&lean, "played on").unwrap();
    std::fs::File::options().write(true).open(&lean).unwrap().set_modified(std::time::SystemTime::now() + Duration::from_secs(60)).unwrap();
    w.click("Copy to another runner");
    assert!(w.says("The saves in Demo are replaced.") && !w.says("newer than these"));
    w.press(Role::ComboBox, "lean");
    w.click("Cancel");
    w.click("Copy to another runner");
    w.click("Copy saves");
    w.told("Your saves are in Demo now.", false);
    assert_eq!((w.f.at("data/T1/saves/a/s1").unwrap(), w.app().view.saves.len()), ("played on".into(), 1));
}

#[test]
fn saves_go_along_with_the_mods() {
    let mut w = window("along", |f, web| {
        three(f, web);
        runner_at(&f.dir, "new/lean.exe");
        std::fs::create_dir_all(f.dir.join("pc/new/data/T1/saves")).unwrap();
    });
    // There are none in the new one yet, so they are ticked.
    assert!(w.says("New runner: Lean") && w.can("Copy 3 mods and the saves"), "{:?}", w.names());
    w.press(Role::CheckBox, "Copy the game saves too");
    assert!(w.can("Copy 3 mods"));
    w.press(Role::CheckBox, "Copy the game saves too");
    w.click("Copy 3 mods and the saves");
    w.told("Copied 3 mods and your saves to Lean.", false);
    assert_eq!(w.f.at("data/T1/saves/a/s1").unwrap(), "save one");
    assert_eq!(std::fs::read_to_string(w.f.dir.join("pc/new/data/T1/saves/a/s1")).unwrap(), "save one");
    // Now both have some, so nothing is replaced unasked.
    w.go("Settings");
    w.click("Copy mods");
    assert!(w.says("Copy 0 mods") && w.says("which are copied first"), "{:?}", w.names());
    w.press(Role::CheckBox, "Copy the game saves too");
    w.click("Copy the saves");
    w.told("Copied your saves to Demo.", false);
}
