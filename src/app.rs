//! The window. Drawing happens here; everything slow runs on worker threads and answers by message.

use crate::{
    carry::{self, Fit, Line},
    cli::item_of,
    core::{self, Core, Mod, Res, SaveCopy, State, Undo, VISE, Why, now},
    flow::{self, Ready, Step, Want},
    look::{self, Glyph, PLUM, Pal, Quad, act, body, bold, button, chip, choice, mark, pal, section, setting, switch, title},
    net::{FRESH, Net},
    own,
    plan::{TYPES, same_file},
    runner::{self, Kind, Runner},
    sources::{self, Held, Item, KINDS, Src},
};
use eframe::egui::{
    self, Align, Color32, ColorImage, Context, CursorIcon, Frame, Key, Label, Layout, Margin, Modal, Panel, Rect, RichText, Role, ScrollArea, Sense, Stroke, TextureHandle, TextureOptions, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicUsize, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

const THUMB: (u32, u32) = (480, 270);
/// The smallest window in which every page has its place.
pub const LEAST: egui::Vec2 = vec2(980.0, 640.0);
/// A page wider than this has room for words on its buttons and for all kinds of mods at once.
const ROOMY: f32 = 616.0;
/// Shades for the scenes of mods without a picture, so that neighbours differ.
const TINTS: [Color32; 5] = [Color32::WHITE, Color32::from_rgb(255, 205, 222), Color32::from_rgb(196, 226, 255), Color32::from_rgb(255, 226, 184), Color32::from_rgb(214, 200, 255)];
/// Marks a picture wanted in the cover's sunset colours.
const POSTER: &str = "poster ";
/// Over the picture of a mod that is off.
const NIGHT: Color32 = Color32::from_rgb(78, 70, 132);
/// How long Mangrove watches for a file that a browser fetches.
const PATIENCE: Duration = Duration::from_secs(30 * 60);
/// The time between two looks for it.
const STEP: Duration = Duration::from_millis(if cfg!(test) { 40 } else { 2000 });

struct Row {
    id: String,
    m: Mod,
    on: Option<bool>,
    missing: usize,
    update: Option<String>,
    needs_vise: bool,
}

impl Row {
    /// The update to offer, unless the user keeps this version.
    fn waiting(&self) -> Option<&String> {
        self.update.as_ref().filter(|_| !self.m.hold)
    }
    fn broken(&self) -> bool {
        self.missing > 0 || self.needs_vise && self.on != Some(false)
    }
    /// Its state in a few words, and whether that is a problem.
    fn say(&self) -> (String, bool) {
        let tag = &self.m.tag;
        let and = if tag.is_empty() { String::new() } else { format!(", {tag}") };
        match (&*self.m.author, &**tag) {
            _ if self.missing > 0 => (format!("{} missing{and}", plural(self.missing as u64, "file")), true),
            _ if self.on == Some(false) => (format!("Off{and}"), false),
            _ if self.needs_vise => ("Cannot load, because VISE is off or missing".into(), true),
            _ if self.m.hold => (format!("Kept at {tag}"), false),
            ("", "") => ("Your own file".into(), false),
            ("", _) => (tag.clone(), false),
            (by, "") => (format!("by {by}"), false),
            (by, _) => (format!("{tag} by {by}"), false),
        }
    }
}

/// Which installed mods the list shows.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    All,
    On,
    Off,
    Updates,
    Problems,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Part::All => "All",
            Part::On => "On",
            Part::Off => "Off",
            Part::Updates => "Updates",
            Part::Problems => "Problems",
        }
    }
    fn has(self, r: &Row) -> bool {
        match self {
            Part::All => true,
            Part::On => r.on != Some(false),
            Part::Off => r.on == Some(false),
            Part::Updates => r.waiting().is_some(),
            Part::Problems => r.broken(),
        }
    }
}

/// How the cover divides a page `wide` by `high` for `n` mods: rows and their height.
/// The largest pictures that show all of them at once. With too many for that, the page scrolls.
fn grid(n: usize, wide: f32, high: f32) -> (usize, f32) {
    const LEAST: egui::Vec2 = vec2(168.0, 108.0);
    const MOST: f32 = 250.0;
    let most = ((wide / LEAST.x) as usize).clamp(1, n);
    let size = |cols: usize| (wide / cols as f32).min((high / n.div_ceil(cols) as f32).min(MOST) * 1.6);
    let fits = (1..=most).filter(|c| high / n.div_ceil(*c) as f32 >= LEAST.y).max_by(|a, b| size(*a).total_cmp(&size(*b)));
    let rows = n.div_ceil(fits.unwrap_or(most));
    (rows, if fits.is_some() { (high / rows as f32).min(MOST) } else { 140.0 })
}

/// What the disk looked like after the last change.
#[derive(Default)]
struct View {
    st: State,
    rows: Vec<Arc<Row>>,
    strays: Vec<String>,
    history: Vec<Undo>,
    saves: Vec<SaveCopy>,
    found: bool,
    halted: bool,
}

fn view(c: &Core) -> View {
    let rows = c.st.mods.iter().map(|(id, m)| Row {
        id: id.clone(),
        m: m.clone(),
        on: c.is_on(id),
        missing: c.missing(id).len(),
        update: flow::has_update(&c.st, id),
        needs_vise: c.needs_vise(id) && !c.vise_on(),
    });
    let mut rows: Vec<Arc<Row>> = rows.map(Arc::new).collect();
    // VISE first, because most others hang on it.
    rows.sort_by_key(|r| (r.id != VISE, r.m.name.to_lowercase()));
    View { rows, strays: c.strays(), history: c.history(), saves: c.save_copies(), found: c.st.runner.found(), halted: c.halted(), st: c.st.clone() }
}

enum Msg {
    Busy(String),
    Done(Res<String>),
    /// What came of something that is not a job, and whether it went wrong.
    Note(String, bool),
    View(Box<View>),
    /// The lists as they were at the last look.
    Before(HashMap<Src, Vec<Item>>),
    /// What a site lists, and whether that is all of it.
    Source(Src, Res<Vec<Item>>, bool),
    /// A mod with what its own page adds.
    Opened(Src, Box<Item>),
    /// A browser fetched the file of this mod.
    Brought(Box<Want>),
    Kinds(Vec<Kind>),
    /// Runners that were not listed before, and whether somebody asked for them.
    Found(Vec<Runner>, bool),
    /// A newer Mangrove than this one.
    Own(String),
    /// Its page on GitHub is gone.
    Gone,
    /// It is in place.
    Restart,
    Ready(Box<Ready>),
    Ask(Box<Want>, bool, Vec<String>),
    Thumb(String, Option<ColorImage>),
    /// Asked for but scrolled away before its turn.
    Skipped(String),
}

#[derive(Clone)]
struct Worker {
    core: Arc<Mutex<Core>>,
    net: Net,
    home: PathBuf,
    tx: Sender<Msg>,
    ctx: Context,
}

impl Worker {
    /// Still usable after a job crashed: `job` has put the folder in order by then.
    fn core(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        self.ctx.request_repaint();
    }
    fn show(&self, c: &Core) {
        self.send(Msg::View(Box::new(view(c))));
    }
    /// Asks these sites for what is new, each on a thread of its own, so that a slow one holds up nothing. What is known from
    /// before comes first. `asked` when somebody pressed a button for it. `start` also looks up the runners. The answer gets
    /// every list as it comes, and whether it is whole.
    fn look(&self, which: Vec<Src>, asked: bool, first: bool, start: bool) -> Receiver<(Src, Vec<Item>, bool)> {
        let (tx, rx) = channel();
        let w = self.clone();
        thread::spawn(move || {
            if first {
                let blocked = sources::blocked(&w.net, false);
                let known = which.iter().map(|s| (*s, sources::before(*s, &w.net, &w.home, &blocked))).filter(|x| !x.1.is_empty());
                w.send(Msg::Before(known.collect()));
            }
            let blocked = Arc::new(sources::blocked(&w.net, true));
            for src in which {
                let (w, tx, blocked) = (w.clone(), tx.clone(), blocked.clone());
                thread::spawn(move || {
                    let mut early = |v: Vec<Item>| {
                        let _ = tx.send((src, v.clone(), false));
                        w.send(Msg::Source(src, Ok(v), false));
                    };
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sources::read(src, &w.net, &w.home, &blocked, asked, &mut early)));
                    let r = r.unwrap_or_else(|_| Err("Something went wrong inside Mangrove while it read this site.".into()));
                    if start
                        && src == Src::Aviary
                        && let Ok(k) = runner::kinds(&w.net)
                    {
                        w.send(Msg::Kinds(k));
                    }
                    let _ = tx.send((src, r.clone().unwrap_or_default(), true));
                    w.send(Msg::Source(src, r, true));
                });
            }
        });
        rx
    }
    /// Reads the page of a mod whose list says too little about it.
    fn open(&self, src: Src, m: Item) {
        let w = self.clone();
        thread::spawn(move || {
            let page = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sources::own_page(src, &w.net, &m.page)));
            if let Ok(Ok(Some(page))) = page
                && let Some(m) = sources::opened(src, m, &page, &sources::blocked(&w.net, false))
            {
                w.send(Msg::Opened(src, Box::new(m)));
            }
        });
    }
    /// Waits until a browser has put the file of a mod into `dir`. `turn` counts up with every wait and ends the one before.
    fn watch(&self, dir: PathBuf, mut want: Want, turn: Arc<AtomicUsize>) {
        let (w, mine) = (self.clone(), turn.fetch_add(1, Relaxed) + 1);
        let before = files(&dir);
        thread::spawn(move || {
            // The page may offer a newer file than when Mangrove last read it.
            if let Some(h) = &mut want.from
                && let Some(src) = Src::of(&h.page)
                && let Ok(Ok(Some(p))) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sources::own_page(src, &w.net, &h.page)))
                && !p.tag.is_empty()
            {
                *h = flow::page_of(&Item { from: vec![(src, h.page.clone(), p.tag)], held: p.held, ..Default::default() }, None);
            }
            let (end, mut last, mut other) = (Instant::now() + PATIENCE, HashMap::new(), HashSet::new());
            while Instant::now() < end && turn.load(Relaxed) == mine {
                thread::sleep(STEP);
                let now = files(&dir);
                // It is whole when it has not grown since the last look.
                for (f, x) in now.iter().filter(|(f, x)| before.get(*f) != Some(*x) && last.get(*f) == Some(*x)) {
                    if !other.insert((f.clone(), *x)) {
                        continue;
                    }
                    let title = &want.item.name;
                    if want.from.as_ref().is_none_or(|h| described(f, h, title)) {
                        return w.send(Msg::Brought(Box::new(Want { local: Some(f.clone()), ..want })));
                    }
                    if want.from.as_ref().is_some_and(silent) {
                        w.send(Msg::Note(format!("{} is new in your Downloads folder. If that is {title}, drop it on this window.", f.file_name().unwrap_or_default().to_string_lossy()), false));
                    }
                }
                last = now;
            }
        });
    }
    /// Downloads and checks without holding on to the folder, then installs or asks.
    fn install(&self, list: &[Item], w: Want) -> Res<String> {
        let st = self.core().st.clone();
        match flow::prepare(&self.net, &self.home, &st, list, &w, &|s| self.send(Msg::Busy(s)))? {
            Step::Ask { folder, options } => {
                if !w.quiet {
                    self.send(Msg::Ask(Box::new(w), folder, options));
                    return Ok(String::new());
                }
                Err(format!("{} offers several versions. Update it by hand.", w.item.name))
            }
            Step::Ready(r) if w.quiet => {
                let warnings = r.warnings.join(" ");
                Ok(format!("{} {warnings}", flow::commit(&mut self.core(), *r)?).trim().into())
            }
            Step::Ready(r) => {
                self.send(Msg::Ready(r));
                Ok(String::new())
            }
        }
    }
    fn check(&self, list: &[Item]) -> Vec<String> {
        self.send(Msg::Busy("Looking for updates".into()));
        let st = self.core().st.clone();
        let (tags, errors) = flow::check(&self.net, &st, list);
        // Without an answer there is nothing to offer, and the mods matter more here.
        match own::newest(&self.net) {
            Ok(Some(tag)) => self.send(Msg::Own(tag)),
            Err(e) if e == own::GONE => self.send(Msg::Gone),
            _ => {}
        }
        let mut c = self.core();
        c.st.latest.extend(tags);
        let _ = c.save();
        self.show(&c);
        errors
    }
    /// Looks for updates and installs them, unless the user wants to be asked. `asked` as in `update_all`.
    fn look_and_update(&self, list: &[Item], asked: bool) -> Res<String> {
        let done = self.update(list, asked);
        // The lists can say something new about mods that are already here.
        let more = flow::settle(&mut self.core(), list, None, false).unwrap_or_else(|e| e);
        let add = |s: String| format!("{s} {more}").trim().to_string();
        done.map(add).map_err(add)
    }
    fn update(&self, list: &[Item], asked: bool) -> Res<String> {
        let errors = self.check(list);
        let c = self.core();
        let n = c.st.mods.iter().filter(|(id, m)| !m.hold && flow::has_update(&c.st, id).is_some()).count() as u64;
        let (ask, running) = (c.st.ask_before_updates, c.running());
        drop(c);
        let done = match n {
            0 if asked && errors.is_empty() => Ok("Everything is up to date.".into()),
            0 => Ok(String::new()),
            _ if !ask && !running => self.update_all(list, asked),
            _ if !asked => Ok(String::new()),
            _ if running => Ok(format!("{} ready. Close the game first, then check again.", plural(n, "update"))),
            _ => Ok(format!("{} ready.", plural(n, "update"))),
        };
        if errors.is_empty() {
            return done;
        }
        let (Ok(said) | Err(said)) = done;
        Err(format!("{said} Could not check {}", flow::some(&errors)).trim().into())
    }
    /// Copies mods from one runner to another, which is the chosen one from then on.
    fn take_along(&self, list: &[Item], from: &Runner, to: &Runner, mods: &[(String, bool)], saves: bool) -> Res<String> {
        let mine = {
            let mut c = self.core();
            let (mine, was) = (c.st.mods_of(from), c.st.runner.clone());
            c.st.choose(to.clone());
            if let Err(e) = c.ready().and_then(|_| c.copy_saves()) {
                c.st.choose(was);
                return Err(e);
            }
            c.save()?;
            self.show(&c);
            mine
        };
        let (mut n, mut failed) = (0, vec![]);
        for (id, fetch) in mods {
            let Some(m) = mine.get(id) else { continue };
            self.send(Msg::Busy(format!("Copying {}", m.name)));
            // VISE has an installer of its own, which also sets up the other runner.
            let r = if *fetch || id == VISE {
                let mut item = item_of(list, id, m);
                // From where the one on the other runner came, whatever the list says now.
                if !m.repo.is_empty() {
                    (item.forge, item.repo) = (m.forge.clone(), m.repo.clone());
                }
                self.install(list, Want { item, quiet: true, ..Default::default() }).and_then(|_| self.core().like(id, m, core::on(from, m) != Some(false)))
            } else {
                self.core().carry(id, m, from)
            };
            match r {
                Ok(()) => n += 1,
                Err(e) => failed.push(format!("{}: {e}", m.name)),
            }
            if self.net.stop.load(Relaxed) {
                break;
            }
        }
        let more = flow::settle(&mut self.core(), list, None, false).unwrap_or_else(|e| e);
        let mut what = if mods.is_empty() { vec![] } else { vec![plural(n, "mod")] };
        if saves && !self.net.stop.load(Relaxed) {
            self.send(Msg::Busy("Copying saves".into()));
            match self.core().take_saves(from, to) {
                Ok(()) => what.push("your saves".into()),
                Err(e) => failed.push(format!("The saves: {e}")),
            }
            self.show(&self.core());
        }
        let said = format!("Copied {} to {}. {more}", if what.is_empty() { "nothing".into() } else { what.join(" and ") }, to.kind.name).trim().to_string();
        if failed.is_empty() { Ok(said) } else { Err(format!("{said} Not copied: {}", failed.join(" "))) }
    }
    /// `asked` means somebody pressed the button, so VISE and mods of unknown version are updated too.
    fn update_all(&self, list: &[Item], asked: bool) -> Res<String> {
        let st = self.core().st.clone();
        let (mut said, mut failed) = (vec![], vec![]);
        for (id, m) in st.mods.iter().filter(|(id, m)| !m.hold && flow::has_update(&st, id).is_some()) {
            let item = item_of(list, id, m);
            if flow::by_hand(&item, m) {
                if asked {
                    let why = if *id == flow::CAR_LOGOS { "has its own installer" } else { "only comes from its page" };
                    said.push(format!("{} {why}, so update it from its panel.", m.name));
                }
                continue;
            }
            if !asked && !(flow::by_itself(id, m) && flow::reviewed(&st, list, id)) {
                continue;
            }
            match self.install(list, Want { item, quiet: true, ..Default::default() }) {
                Ok(s) => said.push(s),
                Err(e) => failed.push(format!("{}: {e}", m.name)),
            }
        }
        if failed.is_empty() { Ok(said.join(" ")) } else { Err([said, failed].concat().join(" ")) }
    }
}

/// The question which mods to copy to another runner.
struct Carry {
    from: Runner,
    to: Runner,
    /// `to` was just found or added.
    new: bool,
    lines: Vec<Line>,
    /// Whether the game saves go too, and what there is to say about them.
    saves: bool,
    trip: Trip,
}

/// What is known before saves go from one runner to another.
#[derive(Clone)]
struct Trip {
    from: Runner,
    to: Runner,
    /// When the game last saved on each.
    at: [Option<u64>; 2],
    /// Why it cannot be done.
    no: Option<String>,
    doubt: Option<String>,
}

impl Trip {
    fn new(from: Runner, to: Runner, kinds: &[Kind]) -> Trip {
        let at = [core::last_saved(&from), core::last_saved(&to)];
        let alike = |a: &str, b: &str| !a.is_empty() && a == b;
        let fit = core::saves_fit(&from, &to);
        let doubt = if at[1] > at[0] {
            Some(format!("The saves in {} are newer than these.", to.kind.name))
        } else if fit == Ok(false) && !alike(from.family(kinds), to.family(kinds)) {
            Some(format!("Nothing says that {} has the same base as {}, so the game may not read these saves there.", to.kind.name, from.kind.name))
        } else {
            None
        };
        Trip { no: fit.err(), at, doubt, from, to }
    }

    /// Two lists to choose from. Answers with the runners that somebody chose.
    fn choose(&self, ui: &mut Ui, st: &State, from: impl Fn(&(&Runner, usize)) -> bool) -> Option<(Runner, Runner)> {
        let mut other = None;
        ui.horizontal_wrapped(|ui| {
            for (word, hint, now, stays, first) in [("From", "Where they are now", &self.from, &self.to, true), ("to", "Where they go", &self.to, &self.from, false)] {
                ui.label(word);
                look::pick(ui, hint, 150.0, &st.called(now), |ui| {
                    for (r, _) in st.runners().map(|r| (r.0, r.1.len())).filter(|r| !r.0.same(stays) && (!first || from(r))) {
                        if choice(ui, r.same(now), &st.called(r)).on_hover_text(r.exe.display().to_string()).clicked() {
                            other = Some(if first { (r.clone(), stays.clone()) } else { (stays.clone(), r.clone()) });
                        }
                    }
                });
            }
        });
        other
    }
}

enum Thumb {
    Wait,
    Ready(TextureHandle, u64),
    None,
}

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Mods,
    Browse,
    History,
    Settings,
}

#[derive(PartialEq, Clone, Copy)]
enum Sort {
    Popular,
    Newest,
    Updated,
    Name,
}

impl Sort {
    const ALL: [Sort; 4] = [Sort::Popular, Sort::Newest, Sort::Updated, Sort::Name];
    fn name(self) -> &'static str {
        match self {
            Sort::Popular => "Most popular",
            Sort::Newest => "Newest",
            Sort::Updated => "Just updated",
            Sort::Name => "By name",
        }
    }
}

/// The files in a folder that can be mods, with what changes while one is written.
fn files(dir: &Path) -> HashMap<PathBuf, (u64, Option<SystemTime>)> {
    let mod_type = |e: &std::fs::DirEntry| TYPES.contains(&&*core::ext(&e.file_name().to_string_lossy()));
    let one = |e: std::fs::DirEntry| e.metadata().ok().filter(|m| m.is_file() && m.len() > 0).map(|m| (e.path(), (m.len(), m.modified().ok())));
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter(mod_type).filter_map(one).collect()
}

/// The second download of "a.zip" is "a (1).zip". Other numbers in a name can be its version.
fn first_name(n: &str) -> String {
    let (n, x) = n.rsplit_once('.').unwrap_or((n, ""));
    let again = n.strip_suffix(')').and_then(|n| n.rsplit_once('(')).filter(|x| !x.1.is_empty() && x.1.chars().all(|c| c.is_ascii_digit()));
    format!("{}.{x}", again.map_or(n, |x| x.0).trim_end()).to_lowercase()
}

/// Whether a mod's page says nothing about its file.
fn silent(h: &Held) -> bool {
    h.file.name.is_empty() && h.file.sha.is_none()
}

/// Whether this is the file that a mod's page describes, by its name or its checksum. Where the page says neither, it has to
/// be called like the mod.
fn described(f: &Path, h: &Held, title: &str) -> bool {
    let name = f.file_name().unwrap_or_default().to_string_lossy();
    silent(h) && sources::named_like(&name, title)
        || !h.file.name.is_empty() && first_name(&name) == first_name(&h.file.name)
        || h.file.sha.as_ref().is_some_and(|s| core::hash(f).is_ok_and(|x| x.eq_ignore_ascii_case(s)))
}

pub struct App {
    w: Worker,
    rx: Receiver<Msg>,
    view: View,
    page: Page,
    lists: HashMap<Src, Vec<Item>>,
    source_errors: HashMap<Src, String>,
    items: Arc<Vec<Item>>,
    /// Where a mod is in `items`, by every id it goes by.
    at: HashMap<String, usize>,
    /// The sites that are being asked, and when somebody last asked.
    reading: HashSet<Src>,
    asked: Option<Instant>,
    /// The ids and the sites before the last look, how many mods came since, and the ids of all that came since the start.
    known: HashSet<String>,
    had: HashSet<Src>,
    fresh: usize,
    came: HashSet<String>,
    /// What somebody opened, with what its own page adds, and the pages that were asked for.
    opened: HashMap<String, Item>,
    pages: HashSet<String>,
    /// The page of the last frame.
    was: Page,
    /// Somebody looks at cards further down or has the mouse on one, and whether more has come since.
    scrolled: bool,
    late: bool,
    /// Where browsers put their files, and the number of the running wait for one.
    downloads: PathBuf,
    turn: Arc<AtomicUsize>,
    /// Files that a browser fetched and that wait for their turn.
    fetched: Vec<Want>,
    /// Positions in `items` that pass the filters.
    shown: Vec<usize>,
    counts: HashMap<String, usize>,
    stale: bool,
    search: String,
    kind: Option<&'static str>,
    only: Option<Src>,
    reviewed: bool,
    direct: bool,
    /// Only mods that somebody says work on the chosen runner.
    works: bool,
    kinds: Vec<Kind>,
    sort: Sort,
    pick: Option<String>,
    /// The mod the panel shows in this frame.
    open: Option<String>,
    /// The page beside the menu and the panel.
    #[cfg(test)]
    area: Rect,
    part: Part,
    recent: bool,
    find: String,
    busy: Option<String>,
    pub note: Option<(String, bool)>,
    /// The note tells of a failure that came while a job runs, so it goes before what the job says.
    urgent: bool,
    /// The version Mangrove itself can be updated to.
    own: Option<String>,
    /// Its page on GitHub is gone.
    gone: bool,
    restart: bool,
    ready: Option<Box<Ready>>,
    ask: Option<(Box<Want>, bool, Vec<String>)>,
    restore: Option<PathBuf>,
    carry: Option<Carry>,
    /// Game saves on their way to another runner.
    trip: Option<Trip>,
    /// A new runner to ask about, once nothing else is going on.
    offer: Option<Runner>,
    places: Vec<(PathBuf, usize)>,
    searching: bool,
    /// Settings changed here that are not on disk yet, because a job has the folder.
    unsaved: Option<State>,
    /// Dropped files that wait for their turn.
    brought: Vec<PathBuf>,
    thumbs: HashMap<String, Thumb>,
    /// Our own pictures, loaded when first shown.
    scenes: HashMap<String, TextureHandle>,
    queue: Arc<(Mutex<Vec<String>>, Condvar)>,
    frame: u64,
    running: bool,
    /// The window was in front the last time.
    front: bool,
    looked: Instant,
    #[cfg(debug_assertions)]
    pub shot: Option<(String, PathBuf, u32)>,
}

#[cfg(not(test))]
fn open(what: impl AsRef<std::ffi::OsStr>) {
    use std::os::windows::process::CommandExt;
    // Explorer splits what it gets at commas, unless it is quoted.
    let mut quoted = std::ffi::OsString::from("\"");
    quoted.push(what);
    quoted.push("\"");
    let _ = Command::new("explorer.exe").raw_arg(quoted).spawn();
}
/// Starts a program. For one that needs admin rights only the shell can do it, because it shows Windows' question.
fn start(exe: &Path) -> Res<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(window: isize, verb: *const u16, file: *const u16, args: *const u16, dir: *const u16, show: i32) -> isize;
    }
    let dir = exe.parent().unwrap_or(exe);
    match Command::new(exe).current_dir(dir).spawn() {
        Err(e) if e.raw_os_error() == Some(740) => {}
        r => return r.map(drop).why(exe.display()),
    }
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (file, dir, null) = (wide(exe), wide(dir), std::ptr::null());
    // SAFETY: both strings end with a zero and live until the call returns. The other pointers may be null.
    let r = unsafe { ShellExecuteW(0, null, file.as_ptr(), null, dir.as_ptr(), 1) };
    match std::io::Error::last_os_error() {
        _ if r > 32 => Ok(()),
        e if e.raw_os_error() == Some(1223) => Err("Windows asked for your permission and the answer was no.".into()),
        e => Err(format!("{}: {e}", exe.display())),
    }
}
/// Where browsers put their files, which the user can have moved.
#[cfg(not(test))]
fn downloads() -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(id: *const Guid, flags: u32, user: isize, path: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(p: *mut u16);
    }
    let id = Guid(0x374D_E290, 0x123F, 0x4565, [0x91, 0x64, 0x39, 0xC4, 0x92, 0x5E, 0x46, 0x7B]);
    let mut p = std::ptr::null_mut();
    // SAFETY: Windows writes the address of a text that ends with a zero, or none. It is read once and then given back.
    unsafe {
        let found = SHGetKnownFolderPath(&id, 0, 0, &mut p) == 0 && !p.is_null();
        let n = if found { (0..).take_while(|i| *p.add(*i) != 0).count() } else { 0 };
        let path = if found { std::ffi::OsString::from_wide(std::slice::from_raw_parts(p, n)) } else { Default::default() };
        CoTaskMemFree(p);
        path.into()
    }
}
/// Tests name a folder of their own.
#[cfg(test)]
fn downloads() -> PathBuf {
    PathBuf::new()
}
/// Windows' own dialog for a folder, or for a file of these types.
#[cfg(not(test))]
fn choose(files: Option<(&str, &[&str])>) -> Option<PathBuf> {
    match files {
        Some((name, types)) => rfd::FileDialog::new().add_filter(name, types).pick_file(),
        None => rfd::FileDialog::new().pick_folder(),
    }
}
#[cfg(test)]
use ui_tests::{choose, open};
#[cfg(test)]
#[path = "ui_tests.rs"]
mod ui_tests;

/// Addresses come from public lists, so only web pages are opened. Explorer also takes orders such as
/// `,/root,program.exe`, which must not hide in one.
fn open_page(url: &str) {
    let mut url = url.replace(',', "%2C");
    // This site asks apps to say who sent the visitor.
    if url.starts_with("https://gta6-mods.io/") {
        url += "?utm_source=mangrove-mod-manager";
    }
    if url.starts_with("https://") && url.chars().all(|c| c.is_ascii_graphic() && !"\"\\<>^`{|}".contains(c)) {
        open(&url);
    }
}

fn ago(at: u64) -> String {
    match now().saturating_sub(at) {
        0..60 => "just now".into(),
        s @ 60..3600 => plural(s / 60, "minute") + " ago",
        s @ 3600..86400 => plural(s / 3600, "hour") + " ago",
        s => plural(s / 86400, "day") + " ago",
    }
}
fn plural(n: u64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn picture(net: &Net, home: &std::path::Path, url: &str) -> Option<ColorImage> {
    use sha2::Digest;
    let dir = home.join("cache/pictures");
    let file = dir.join(format!("{}.jpg", &core::hex(&sha2::Sha256::digest(url))[..24]));
    let small = match std::fs::read(&file) {
        // An empty file marks a picture that could not be read, so it is not fetched again.
        Ok(b) if b.is_empty() => return None,
        Ok(b) => image::load_from_memory(&b).ok()?.to_rgb8(),
        Err(_) => {
            let b = net.raw(url, 12 << 20).ok()?;
            let _ = std::fs::create_dir_all(&dir);
            let mut r = image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format().ok()?;
            let mut most = image::Limits::default();
            (most.max_image_width, most.max_image_height, most.max_alloc) = (Some(9000), Some(9000), Some(256 << 20));
            r.limits(most);
            let Ok(big) = r.decode() else {
                let _ = std::fs::write(&file, b"");
                return None;
            };
            let (shape, how) = (big.width() as f32 / big.height().max(1) as f32, image::imageops::FilterType::Triangle);
            // Banners and tall shots stay whole, on their own corner's colour. The rest fill the frame.
            let small = if (1.3..2.3).contains(&shape) {
                big.resize_to_fill(THUMB.0, THUMB.1, how).to_rgb8()
            } else {
                let fit = big.resize(THUMB.0, THUMB.1, how).to_rgba8();
                let k = *fit.get_pixel(0, 0);
                let back = if k[3] < 200 { [29, 0, 46] } else { [k[0], k[1], k[2]] };
                let mut all = image::RgbaImage::from_pixel(THUMB.0, THUMB.1, image::Rgba([back[0], back[1], back[2], 255]));
                image::imageops::overlay(&mut all, &fit, ((THUMB.0 - fit.width()) / 2) as i64, ((THUMB.1 - fit.height()) / 2) as i64);
                image::DynamicImage::from(all).to_rgb8()
            };
            let mut out = vec![];
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(&small).ok()?;
            let _ = std::fs::write(&file, out);
            small
        }
    };
    Some(ColorImage::from_rgb([small.width() as usize, small.height() as usize], &small))
}

impl App {
    pub fn new(ctx: &Context, core: Core) -> App {
        let net = Net::new(core.home.join("cache"));
        App::with(ctx, core, net, runner::places())
    }

    fn with(ctx: &Context, core: Core, net: Net, places: Vec<(PathBuf, usize)>) -> App {
        look::fonts(ctx);
        look::style(ctx, pal(core.st.day));
        let (tx, rx) = channel();
        let (home, first) = (core.home.clone(), view(&core));
        let w = Worker { net, core: Arc::new(Mutex::new(core)), home, tx, ctx: ctx.clone() };
        let queue: Arc<(Mutex<Vec<String>>, Condvar)> = Default::default();
        for _ in 0..3 {
            let (w, queue) = (w.clone(), queue.clone());
            thread::spawn(move || {
                loop {
                    let mut q = queue.1.wait_while(queue.0.lock().unwrap(), |q| q.is_empty()).unwrap();
                    // The newest request is the one on screen.
                    let url = q.pop().unwrap();
                    drop(q);
                    // A picture that breaks its reader costs that picture, not all that follow.
                    let img = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match url.strip_prefix(POSTER) {
                        Some(u) => picture(&w.net, &w.home, u).map(look::poster),
                        None => picture(&w.net, &w.home, &url),
                    }));
                    let img = img.unwrap_or_default();
                    w.send(Msg::Thumb(url, img));
                }
            });
        }
        let page = if first.rows.is_empty() { Page::Browse } else { Page::Mods };
        let mut a = App {
            page,
            w,
            rx,
            view: first,
            lists: HashMap::new(),
            source_errors: HashMap::new(),
            items: Arc::default(),
            at: HashMap::new(),
            reading: HashSet::new(),
            asked: None,
            known: HashSet::new(),
            had: HashSet::new(),
            fresh: 0,
            came: HashSet::new(),
            opened: HashMap::new(),
            pages: HashSet::new(),
            was: page,
            scrolled: false,
            late: false,
            downloads: downloads(),
            turn: Arc::default(),
            fetched: vec![],
            shown: vec![],
            counts: HashMap::new(),
            stale: true,
            search: String::new(),
            kind: None,
            only: None,
            reviewed: false,
            direct: false,
            works: false,
            kinds: vec![],
            sort: Sort::Popular,
            pick: None,
            open: None,
            #[cfg(test)]
            area: Rect::ZERO,
            part: Part::All,
            recent: false,
            find: String::new(),
            busy: None,
            note: None,
            urgent: false,
            own: None,
            gone: false,
            restart: false,
            ready: None,
            ask: None,
            restore: None,
            carry: None,
            trip: None,
            offer: None,
            places,
            searching: false,
            unsaved: None,
            brought: vec![],
            thumbs: HashMap::new(),
            scenes: HashMap::new(),
            queue,
            frame: 0,
            running: false,
            front: true,
            looked: Instant::now() - Duration::from_secs(60),
            #[cfg(debug_assertions)]
            shot: None,
        };
        a.check(false);
        a
    }

    /// Reads the sources, looks for updates and installs them, unless the user wants to be asked. `asked` when somebody
    /// pressed the button for it.
    fn check(&mut self, asked: bool) {
        let what = if asked { "Looking for updates" } else { "Reading the mod lists" };
        if !self.rested() {
            let list = self.items.clone();
            return self.job(what, move |w| w.look_and_update(&list, asked));
        }
        // After an error this is "Try again", which somebody pressed too.
        let asks = asked || !self.source_errors.is_empty();
        let (mut lists, rx, off) = (self.lists.clone(), self.look(Src::ALL.into(), asks), &self.view.st.off);
        // The updates only wait for the sites that say something about the installed mods, and not for ever.
        let files = self.view.rows.iter().filter_map(|r| self.item(&r.id)).flat_map(|i| i.held.iter().filter(|h| h.usable()).map(|h| &h.page));
        let pages = self.view.rows.iter().map(|r| &r.m.page).chain(files).filter_map(|p| Src::of(p));
        let mut open: HashSet<Src> = pages.chain([Src::Aviary, Src::PortWatch, Src::GitHub]).filter(|s| s.on(off)).collect();
        self.job(what, move |w| {
            let end = Instant::now() + Duration::from_secs(20);
            while !open.is_empty()
                && let Ok((src, list, whole)) = rx.recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                if whole {
                    open.remove(&src);
                }
                if !list.is_empty() {
                    lists.insert(src, list);
                }
            }
            w.look_and_update(&sources::merge(&lists), asked)
        });
    }

    /// Asks these sites for what is new, beside everything else. `asked` when somebody pressed a button for it.
    fn look(&mut self, which: Vec<Src>, asked: bool) -> Receiver<(Src, Vec<Item>, bool)> {
        let which: Vec<Src> = which.into_iter().filter(|s| s.on(&self.view.st.off) && !self.reading.contains(s)).collect();
        self.reading.extend(&which);
        self.asked = Some(Instant::now());
        (self.known, self.had, self.fresh) = (self.at.keys().cloned().collect(), self.lists.keys().copied().collect(), 0);
        self.w.look(which, asked, self.lists.is_empty(), self.kinds.is_empty())
    }

    /// First listed today or yesterday, or not here before Mangrove started.
    fn is_new(&self, i: &Item) -> bool {
        i.new(now()) || self.arrived(i)
    }

    fn arrived(&self, i: &Item) -> bool {
        i.also.iter().any(|id| self.came.contains(id))
    }

    /// Whether the sites may be asked again. Nobody is asked more than once a minute.
    fn rested(&self) -> bool {
        self.reading.is_empty() && self.asked.is_none_or(|t| t.elapsed() >= Duration::from_secs(FRESH))
    }

    /// Makes one list of all. Cards that somebody looks at further down stay where they are, and new ones come below them.
    fn relist(&mut self) {
        let old = std::mem::replace(&mut self.items, Arc::new(sources::merge(&self.lists)));
        self.at = self.items.iter().enumerate().flat_map(|(n, i)| i.also.iter().map(move |id| (id.clone(), n))).collect();
        // The mods of a site that was not read before are not new, only new here.
        let new = |i: &&Item| !i.also.iter().any(|id| self.known.contains(id)) && i.from.iter().any(|f| self.had.contains(&f.0));
        let new: Vec<String> = self.items.iter().filter(new).map(|i| i.id.clone()).collect();
        self.fresh = new.len();
        self.came.extend(new);
        self.stale = true;
        if self.page == Page::Browse && self.scrolled {
            let mut order: Vec<usize> = self.shown.iter().filter_map(|n| self.at.get(&old.get(*n)?.id).copied()).collect();
            self.filter();
            let mut left: BTreeSet<usize> = self.shown.iter().copied().collect();
            order.retain(|n| left.remove(n));
            order.extend(self.shown.iter().filter(|n| left.contains(n)));
            (self.shown, self.late) = (order, true);
        }
    }

    /// Reads the page of the mod in the panel, when the lists say too little about it.
    fn read_page(&mut self) {
        let Some(i) = self.open.as_ref().and_then(|id| self.item(id)).filter(|i| !i.direct()) else { return };
        let little = |f: &&(Src, String, String)| matches!(f.0, Src::Fr | Src::Liberty) && f.2.is_empty() && !self.pages.contains(&f.1);
        let todo: Vec<(Src, String)> = i.from.iter().filter(little).map(|f| (f.0, f.1.clone())).collect();
        for (src, page) in todo {
            if let Some(m) = self.lists.get(&src).and_then(|l| l.iter().find(|m| m.page == page)) {
                self.w.open(src, m.clone());
            }
            self.pages.insert(page);
        }
    }

    /// One job at a time: they all work on the same folder.
    fn job(&mut self, what: &str, f: impl FnOnce(&Worker) -> Res<String> + Send + 'static) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(what.into());
        self.w.net.stop.store(false, Relaxed);
        let w = self.w.clone();
        thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&w)));
            let r = r.unwrap_or_else(|_| Err(match w.core().recover() {
                Ok(()) => "Something went wrong inside Mangrove. Nothing was changed.".into(),
                Err(e) => format!("Something went wrong inside Mangrove, and the old files are not all back yet: {e}"),
            }));
            // Stopping was the user's own wish, not a fault.
            let r = if w.net.stop.load(Relaxed) { r.or_else(Ok) } else { r };
            // Every change ends here, so this keeps the staging folder in step with all of them.
            let staged = w.core().stage(&|s| w.send(Msg::Busy(s)));
            let r = r.and_then(|said| staged.map(|_| said));
            w.show(&w.core());
            w.send(Msg::Done(r));
        });
    }

    /// A short change to the folder or the settings.
    fn change(&mut self, what: &str, f: impl FnOnce(&mut Core) -> Res<String> + Send + 'static) {
        self.job(what, move |w| f(&mut w.core()));
    }

    fn get(&mut self, w: Want) {
        let list = self.items.clone();
        self.job(&format!("Looking up {}", w.item.name), move |k| k.install(&list, w));
    }

    fn update_own(&mut self) {
        let defender = self.view.st.scan;
        self.job("Updating Mangrove", move |w| {
            own::update(&w.net, &w.home, defender, &|s| w.send(Msg::Busy(s)))?;
            w.send(Msg::Restart);
            Ok("Mangrove is updated and starts again.".into())
        });
    }

    fn item(&self, id: &str) -> Option<&Item> {
        self.items.get(*self.at.get(id)?)
    }

    /// Where an installed mod is, by any id that it goes by.
    fn row_of(&self, id: &str) -> Option<usize> {
        let rows = &self.view.rows;
        rows.iter().position(|r| r.id == id).or_else(|| self.item(id).and_then(|i| rows.iter().position(|r| i.is(&r.id))))
    }

    /// The listed mod. An installed one comes under the id that it was installed with, whether a site lists it or not.
    fn item_of(&self, id: &str) -> Option<Item> {
        let listed = self.item(id);
        match self.row_of(id) {
            Some(n) => Some(item_of(listed.map_or(&[], std::slice::from_ref), &self.view.rows[n].id, &self.view.rows[n].m)),
            None => listed.cloned(),
        }
    }

    /// Opens the page that has a mod's file, and waits for what the browser fetches there.
    fn fetch(&mut self, item: Item) {
        let from = flow::page_of(&item, self.view.st.mods.get(&item.id));
        let page = from.page.clone();
        if self.downloads.is_dir() {
            self.w.watch(self.downloads.clone(), Want { item, from: Some(from), ..Default::default() }, self.turn.clone());
        }
        open_page(&page);
    }

    fn receive(&mut self, ctx: &Context) {
        let mut changed = false;
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Busy(s) => self.busy = Some(s),
                Msg::View(v) => {
                    self.view = *v;
                    if let Some(st) = &self.unsaved {
                        self.view.st.take_settings(st);
                    }
                }
                Msg::Done(r) => {
                    self.busy = None;
                    let told = std::mem::take(&mut self.urgent);
                    match r {
                        Ok(s) if told || s.trim().is_empty() => {}
                        Ok(s) => self.note = Some((s, false)),
                        Err(e) => self.note = Some((e.trim().into(), true)),
                    }
                }
                Msg::Note(s, bad) => self.tell(s, bad),
                Msg::Before(all) => {
                    for (src, v) in all {
                        self.lists.entry(src).or_insert(v);
                    }
                    self.relist();
                    (self.known, self.had) = (self.at.keys().cloned().collect(), self.lists.keys().copied().collect());
                }
                Msg::Source(src, r, whole) => {
                    if whole {
                        self.reading.remove(&src);
                        self.source_errors.remove(&src);
                    }
                    match r {
                        _ if !src.on(&self.view.st.off) => {}
                        Ok(mut v) => {
                            for m in &mut v {
                                // What its page said holds until the site changes it.
                                if let Some(o) = self.opened.get(&m.id).filter(|o| o.updated == m.updated) {
                                    *m = o.clone();
                                }
                            }
                            if self.lists.get(&src) != Some(&v) {
                                self.lists.insert(src, v);
                                changed = true;
                            }
                        }
                        Err(e) => drop(self.source_errors.insert(src, e)),
                    }
                }
                Msg::Opened(src, m) => {
                    if let Some(o) = self.lists.get_mut(&src).and_then(|l| l.iter_mut().find(|o| o.id == m.id)) {
                        *o = (*m).clone();
                        changed = true;
                    }
                    self.opened.insert(m.id.clone(), *m);
                }
                Msg::Brought(w) => {
                    self.fetched.push(*w);
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
                }
                Msg::Kinds(k) => {
                    self.kinds = k;
                    let r = &self.view.st.runner;
                    // The first start finds one in its usual place. One chosen without the registry gets its name.
                    let new = if r.exe.as_os_str().is_empty() { runner::usual(&self.kinds) } else { Some(runner::find(&self.kinds, &r.exe)).filter(|n| r.kind.id.is_empty() && !r.told && n.same(r) && n != r) };
                    if let Some(r) = new {
                        self.change_runner(r);
                    }
                    self.stale = true;
                    self.search_runners(false);
                }
                Msg::Found(new, asked) => {
                    self.searching = false;
                    let names: Vec<String> = new.iter().map(|r| self.view.st.called(r)).collect();
                    if new.is_empty() {
                        if asked {
                            self.tell("There is no other runner on this PC.".into(), false);
                        }
                    } else {
                        if self.view.st.runner.exe.as_os_str().is_empty() {
                            self.change_runner(new[0].clone());
                        }
                        self.offer = new.iter().find(|r| !r.same(&self.view.st.runner)).cloned();
                        if new.len() > 1 || self.offer.is_none() || !self.view.st.runners().any(|r| !r.1.is_empty()) {
                            self.tell(format!("Found {}. You can change between runners in Settings.", names.join(" and ")), false);
                        }
                    }
                }
                Msg::Own(tag) => (self.own, self.gone) = (Some(tag), false),
                Msg::Gone => self.gone = true,
                Msg::Restart => self.restart = true,
                Msg::Ready(r) => self.ready = Some(r),
                Msg::Ask(w, folder, options) => self.ask = Some((w, folder, options)),
                Msg::Thumb(url, img) => {
                    let t = img.map_or(Thumb::None, |i| Thumb::Ready(ctx.load_texture(&url, i, TextureOptions::LINEAR), self.frame));
                    self.thumbs.insert(url, t);
                }
                Msg::Skipped(url) => drop(self.thumbs.remove(&url)),
            }
        }
        if changed {
            self.relist();
        }
        // A screenful is about 20 pictures. The rest is on disk.
        if self.thumbs.len() > 160 {
            let old = self.frame.saturating_sub(120);
            self.thumbs.retain(|_, t| !matches!(t, Thumb::Ready(_, seen) if *seen < old));
        }
    }

    fn thumb(&mut self, url: &str) -> Option<TextureHandle> {
        if url.is_empty() {
            return None;
        }
        match self.thumbs.get_mut(url) {
            Some(Thumb::Ready(t, seen)) => {
                *seen = self.frame;
                Some(t.clone())
            }
            Some(_) => None,
            None => {
                self.thumbs.insert(url.into(), Thumb::Wait);
                let mut q = self.queue.0.lock().unwrap();
                q.push(url.into());
                if q.len() > 40 {
                    let _ = self.w.tx.send(Msg::Skipped(q.remove(0)));
                }
                self.queue.1.notify_one();
                None
            }
        }
    }

    fn filter(&mut self) {
        let words: Vec<String> = self.search.to_lowercase().split_whitespace().map(Into::into).collect();
        self.counts.clear();
        let mut out = vec![];
        for (n, i) in self.items.iter().enumerate() {
            let from = self.only.is_none_or(|s| i.from.iter().any(|f| f.0 == s));
            let works = self.view.st.runner.works(i, &self.kinds);
            if works == Some(false) || self.works && works.is_none() {
                continue;
            }
            if !from || self.reviewed && i.card.is_none() || self.direct && !i.direct() {
                continue;
            }
            let t = format!("{} {} {} {}", i.name, i.author, i.summary, i.repo).to_lowercase();
            if !words.iter().all(|w| t.contains(w)) {
                continue;
            }
            *self.counts.entry(i.kind.clone()).or_default() += 1;
            if self.kind.is_none_or(|k| k == i.kind) {
                out.push(n);
            }
        }
        let it = &self.items;
        // Sites count different things. A like is a deliberate vote, a download is not.
        let score = |i: &Item| i.stars as u64 * 3 + i.likes as u64 * 3 + i.downloads as u64 / 60 + i.from.len() as u64 * 4;
        let title = |n: &usize| it[*n].name.to_lowercase();
        match self.sort {
            Sort::Popular => out.sort_by_cached_key(|n| (std::cmp::Reverse(score(&it[*n])), title(n))),
            Sort::Newest => out.sort_by_cached_key(|n| std::cmp::Reverse((self.arrived(&it[*n]), it[*n].listed().to_string()))),
            Sort::Updated => out.sort_by(|a, b| it[*b].updated.cmp(&it[*a].updated)),
            Sort::Name => out.sort_by_cached_key(title),
        }
        self.shown = out;
        self.stale = false;
    }

    /// The sunset with the menu on it, laid out like the game's own pause menu.
    fn rail(&mut self, ui: &mut Ui, p: Pal) {
        let full = ui.max_rect();
        const SLANT: f32 = 20.0;
        let (sky, logo) = (self.scene(ui.ctx(), "rail"), self.scene(ui.ctx(), "logo"));
        look::rail(ui.painter(), full, &sky, SLANT);
        ui.painter().line_segment([full.right_top(), full.right_bottom() - vec2(SLANT, 0.0)], Stroke::new(2.0, p.wall));
        let at = Rect::from_min_size(full.min + vec2(8.0, 14.0), vec2(full.width() - 28.0, (full.width() - 28.0) * 250.0 / 480.0));
        ui.painter().image(logo.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);

        let mut y = at.bottom() + 14.0;
        let edge = |y: f32| full.right() - SLANT * (y - full.top()) / full.height();
        look::shade(ui.painter(), full.left(), y, y + 5.0 * 41.0, edge);
        let waiting = self.view.rows.iter().filter(|r| r.update.is_some() && !r.m.hold).count();
        let many = self.view.rows.iter().any(|r| r.waiting().is_some() && self.item_of(&r.id).is_some_and(|i| !flow::by_hand(&i, &r.m)));
        let mods = self.view.st.runner.mods.clone();
        let rows = [(Some(Page::Mods), "My mods", 0), (Some(Page::Browse), "Browse", 1), (Some(Page::History), "Undo and saves", 2), (Some(Page::Settings), "Settings", 3), (None, "Mods folder", 4)];
        for (page, name, n) in rows.into_iter().filter(|r| r.0.is_some() || self.view.found && !mods.as_os_str().is_empty()) {
            let rect = Rect::from_min_size(pos2(full.left(), y), vec2(full.width(), 40.0));
            y += 41.0;
            let on = page == Some(self.page);
            let r = ui.interact(rect, ui.scope_id().with(name), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            r.widget_info(|| if page.is_some() { WidgetInfo::selected(Role::Tab, true, on, name) } else { WidgetInfo::labeled(Role::Button, true, name) });
            if on || r.hovered() || r.has_focus() {
                let q = vec![rect.left_top(), pos2(edge(rect.top()), rect.top()), pos2(edge(rect.bottom()), rect.bottom()), rect.left_bottom()];
                ui.painter().add(egui::Shape::convex_polygon(q, Color32::from_white_alpha(if on { 44 } else { 20 }), Stroke::NONE));
            }
            let mid = rect.left_center() + vec2(32.0, 0.0);
            let font = if on { bold(17.0) } else { body(17.0) };
            // The shadow keeps the words clear where the sky turns pink.
            for (off, color) in [(1.5, PLUM.gamma_multiply(0.55)), (0.0, Color32::WHITE)] {
                look::icon(ui.painter(), mid + vec2(0.0, off), n, color);
                ui.painter().text(mid + vec2(24.0, off), egui::Align2::LEFT_CENTER, name, font.clone(), color);
            }
            if page == Some(Page::Mods) && waiting > 0 {
                let dot = pos2(full.right() - 40.0, rect.center().y);
                ui.painter().circle_filled(dot, 11.0, p.pill);
                ui.painter().text(dot, egui::Align2::CENTER_CENTER, waiting, bold(12.5), PLUM);
            }
            if r.clicked() {
                match page {
                    Some(page) => self.page = page,
                    None => {
                        let _ = std::fs::create_dir_all(&mods);
                        open(&mods);
                    }
                }
            }
        }

        let on = self.view.rows.iter().filter(|r| r.on != Some(false)).count();
        let line = match (self.view.rows.len(), waiting) {
            _ if self.running => "The game is running. Close it to change mods.".into(),
            _ if !self.view.found => "Mangrove needs to know your runner. That is the program that runs the game.".into(),
            (0, _) => "No mods yet. Browse has over a thousand.".into(),
            (all, 0) => format!("{on} of {} on.\nAll up to date.", plural(all as u64, "mod")),
            (all, n) => format!("{on} of {} on.\n{} ready.", plural(all as u64, "mod"), plural(n as u64, "update")),
        };
        let foot = Rect::from_min_max(full.left_bottom() + vec2(20.0, -260.0), full.right_bottom() - vec2(SLANT + 12.0, 18.0));
        // In a low window the words stand on the sunset.
        look::shade(ui.painter(), full.left(), full.bottom() - 150.0, full.bottom(), edge);
        ui.scope_builder(UiBuilder::new().max_rect(foot).layout(Layout::bottom_up(Align::Min)), |ui| {
            let (page, name) = own::author();
            if ui.link(RichText::new(format!("Created by @{name}")).size(13.0).color(Color32::WHITE)).on_hover_text(page).clicked() {
                open_page(page);
            }
            ui.add_space(4.0);
            // The same place and size in every state.
            if !self.view.found {
                if look::play(ui, "Choose your runner", self.busy.is_none(), p).clicked() {
                    self.add_runner();
                }
            } else if self.running {
                look::play(ui, "Playing", false, p);
            } else if look::play(ui, "Play", true, p).clicked() {
                self.play();
            }
            ui.add_space(6.0);
            ui.add(Label::new(RichText::new(line).size(14.0).color(Color32::WHITE)).selectable(false).wrap());
            // Above the rest, so that nothing moves when they appear.
            if many && !self.running {
                ui.add_space(6.0);
                if button(ui, "Update all", Color32::WHITE, p, self.busy.is_none()).clicked() {
                    let list = self.items.clone();
                    self.job("Updating", move |w| w.update_all(&list, true));
                }
            }
            if let Some(tag) = self.own.clone() {
                ui.add_space(6.0);
                if button(ui, "Update Mangrove", Color32::WHITE, p, self.busy.is_none()).on_hover_text(format!("{tag} is out. Mangrove checks it, then starts again.")).clicked() {
                    self.update_own();
                }
            }
        });
    }

    fn add_runner(&mut self) {
        if let Some(exe) = choose(Some(("Program", &["exe"]))) {
            let r = runner::find(&self.kinds, &exe);
            if !self.view.st.lists(&r) {
                self.offer = Some(r.clone());
            }
            self.change_runner(r);
        }
    }

    /// Looks for runners beside everything else, because a slow disk can take a while.
    fn search_runners(&mut self, asked: bool) {
        if self.searching || self.running || self.kinds.is_empty() {
            return;
        }
        self.searching = true;
        let (w, kinds, places) = (self.w.clone(), self.kinds.clone(), self.places.clone());
        thread::spawn(move || {
            let mut all = runner::search(&kinds, &places);
            let mut c = w.core();
            all.retain(|r| !c.st.lists(r) && !c.st.ignored.contains(&r.exe));
            if !all.is_empty() {
                c.st.others.extend(all.iter().map(|r| core::Other { runner: r.clone(), ..Default::default() }));
                let _ = c.save();
                w.show(&c);
            }
            drop(c);
            w.send(Msg::Found(all, asked));
        });
    }

    /// The other runner with the most mods is where they come from.
    fn source(&self, to: &Runner) -> Option<Runner> {
        self.view.st.runners().filter(|r| !r.0.same(to) && !r.1.is_empty()).max_by_key(|r| r.1.len()).map(|r| r.0.clone())
    }

    /// What "Copy mods" suggests: into the chosen runner what only another one has, else from it to the emptiest other one.
    fn route(&self) -> Option<(Runner, Runner)> {
        let (st, here) = (&self.view.st, &self.view.st.runner);
        if let Some(from) = self.source(here).filter(|r| st.mods_of(r).keys().any(|id| !st.mods.contains_key(id))) {
            return Some((from, here.clone()));
        }
        let to = st.runners().filter(|r| !r.0.same(here) && !st.mods.is_empty()).min_by_key(|r| r.1.len())?;
        Some((here.clone(), to.0.clone()))
    }

    /// The newest saves go to the chosen runner, or from it to the next one when it has the newest.
    fn open_trip(&mut self) {
        let (st, here) = (&self.view.st, &self.view.st.runner);
        let others: Vec<&Runner> = st.runners().map(|r| r.0).filter(|r| !r.same(here)).collect();
        let Some(best) = others.iter().max_by_key(|r| core::last_saved(r)) else { return };
        let to = others.iter().find(|r| core::saves_fit(here, r).is_ok()).unwrap_or(&others[0]);
        let (from, to) = if core::last_saved(best) > core::last_saved(here) { (*best, here) } else { (here, *to) };
        self.trip = Some(Trip::new(from.clone(), to.clone(), &self.kinds));
    }

    fn open_carry(&mut self, from: Runner, to: Runner, new: bool) {
        let lines = carry::check(&self.view.st, &from, &to, &self.kinds, &self.items);
        let trip = Trip::new(from.clone(), to.clone(), &self.kinds);
        // Without being asked, saves only go where there are none.
        self.carry = Some(Carry { saves: trip.no.is_none() && trip.at[1].is_none(), trip, from, to, new, lines });
    }

    fn change_runner(&mut self, r: Runner) {
        self.view.st.choose(r);
        self.unsaved = Some(self.view.st.clone());
        self.stale = true;
    }

    fn tell(&mut self, s: String, bad: bool) {
        self.urgent = bad && self.busy.is_some();
        self.note = Some((s, bad));
    }

    fn play(&mut self) {
        let chosen = Some(self.view.st.launcher.clone()).filter(|l| l.is_file());
        let Some(exe) = chosen.or_else(|| self.view.st.runner.launcher()) else {
            return self.tell("Choose the launcher that Play opens in Settings first.".into(), true);
        };
        let name = exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        // On a thread of its own, because Windows may ask for permission first and waits for the answer.
        // It is not a job, or Play would do nothing while one runs.
        let w = self.w.clone();
        thread::spawn(move || {
            w.send(match start(&exe) {
                Ok(()) => Msg::Note(format!("Opened {name}."), false),
                Err(e) => Msg::Note(format!("The launcher did not start. {e}"), true),
            });
        });
    }

    fn mods(&mut self, ui: &mut Ui, p: Pal) {
        ui.horizontal(|ui| {
            // Pictures alone say enough where the words do not fit.
            let roomy = ui.available_width() > ROOMY;
            ui.label(title("My mods", if roomy { 24.0 } else { 22.0 }));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (on, all) = self.view.rows.iter().filter_map(|r| r.on).fold((0, 0), |(on, all), x| (on + usize::from(x), all + 1));
                if all > 0 {
                    let free = self.busy.is_none() && !self.running;
                    let r = look::slide(ui, on as f32 / all as f32, free, &format!("All mods, {on} of {all} on"), p);
                    let to = on < all;
                    if r.on_hover_text(if to { "Switch all mods on" } else { "Switch all mods off, to play the plain game" }).clicked() {
                        let list = self.items.clone();
                        self.change("Switching", move |c| {
                            c.set_all(to)?;
                            let more = if to { flow::settle(c, &list, None, true)? } else { String::new() };
                            Ok(if more.is_empty() { format!("All mods are {}.", if to { "on" } else { "off" }) } else { more })
                        });
                    }
                    ui.label(if roomy { "All mods" } else { "All" });
                    ui.add_space(if roomy { 6.0 } else { 0.0 });
                }
                if act(ui, Glyph::Plus, "Add a file", roomy, self.busy.is_none(), p).on_hover_text("A .zip, .7z, .rar, .dll, .asi or .luau file. You can also drop it on this window.").clicked()
                    && let Some(f) = choose(Some(("Mods", &TYPES)))
                {
                    self.bring(f);
                }
                if all > 0 {
                    let ways = [(Glyph::Cover, "Cover", "The mods as the front of a game box"), (Glyph::Rows, "List", "The mods in rows, with filters")];
                    if let Some(n) = look::either(ui, ways, usize::from(self.view.st.list), p) {
                        self.view.st.list = n == 1;
                        self.unsaved = Some(self.view.st.clone());
                    }
                }
                if act(ui, Glyph::Refresh, "Check for updates", roomy, self.busy.is_none(), p).clicked() {
                    self.check(true);
                }
            });
        });
        ui.add_space(8.0);
        if self.view.halted {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} has its own mods folder switched off, so nothing in it loads.", self.view.st.runner.kind.name));
                if ui.add_enabled(self.busy.is_none() && !self.running, egui::Button::new("Switch it on")).clicked() {
                    self.change("Switching", |c| c.resume().map(|_| "The mods folder is on again.".into()));
                }
            });
            ui.add_space(8.0);
        }
        let lost = self.view.rows.iter().filter(|r| r.missing > 0).count();
        if lost > 0 {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} lost files. An update of your runner can do that.", plural(lost as u64, "mod")));
                let r = button(ui, "Fix all", p.pill, p, self.busy.is_none() && !self.running);
                if r.on_hover_text("Puts them back from Mangrove's staging folder. What is not in there is downloaded again, in the version you had.").clicked() {
                    let list = self.items.clone();
                    self.job("Fixing mods", move |w| flow::repair(&w.net, &w.home, &w.core, &list, &|s| w.send(Msg::Busy(s))));
                }
            });
            ui.add_space(8.0);
        }
        let list = self.view.st.list && !self.view.rows.is_empty();
        if list {
            self.options(ui, p);
        }
        ScrollArea::vertical().id_salt(("mods", list)).auto_shrink(false).show(ui, |ui| {
            if self.view.rows.is_empty() {
                self.blank(ui, p);
            } else if list {
                self.list(ui, p);
            } else {
                self.cover(ui, p);
            }
            if !self.view.strays.is_empty() {
                ui.add_space(18.0);
                ui.label(RichText::new("Not managed yet").font(bold(15.0)));
                ui.label(RichText::new("These files load with the game, but Mangrove did not install them.").color(p.soft));
                for f in self.view.strays.clone() {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(self.busy.is_none(), egui::Button::new("Manage")).clicked() {
                            let name = core::base(&f).rsplit_once('.').map_or(f.clone(), |x| x.0.into());
                            let (id, m) = (format!("local:{}", name.to_lowercase()), Mod { name: name.clone(), ..Default::default() });
                            self.pick = Some(id.clone());
                            let f = f.clone();
                            self.change("Adding", move |c| c.adopt(&id, m, &[f]).map(|_| format!("{name} is managed now.")));
                        }
                        ui.label(&f);
                    });
                }
            }
            ui.add_space(12.0);
        });
    }

    /// The cover before the first install. Each panel leads to one kind of mod.
    fn blank(&mut self, ui: &mut Ui, p: Pal) {
        ui.horizontal(|ui| {
            if button(ui, "Browse mods", p.pill, p, true).clicked() {
                self.page = Page::Browse;
            }
            ui.add_space(6.0);
            ui.add(Label::new("Nothing is installed through Mangrove yet. Pick a kind of mod.").wrap());
        });
        ui.add_space(8.0);
        let high = if self.view.strays.is_empty() { ui.available_height() - 24.0 } else { 260.0 };
        let (board, _) = ui.allocate_exact_size(vec2(ui.available_width(), high.clamp(260.0, 560.0)), Sense::hover());
        ui.painter().rect_filled(board, 0.0, if p.day { p.wall } else { PLUM });
        let quads = (0..2).flat_map(|row| look::cut(board.shrink(4.0), row, 2, 3));
        for (kind, q) in KINDS.into_iter().zip(quads) {
            let all = Rect::from_points(&q);
            let hit = ui.interact(all.shrink2(vec2(10.0, 4.0)), ui.scope_id().with(kind), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            hit.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Browse {}", kind.to_lowercase())));
            let scene = self.scene(ui.ctx(), kind);
            look::picture(ui.painter(), q, scene.id(), 16.0 / 9.0, Color32::WHITE);
            let (left, right) = (q[3].x + 14.0, q[2].x.min(q[1].x) - 8.0);
            let name = look::line(ui.painter(), kind, look::deco(if board.width() > 480.0 { 19.0 } else { 16.0 }), Color32::WHITE, right - left);
            look::fade(ui.painter(), q, name.size().y + 18.0);
            look::outline(ui.painter(), q, if hit.hovered() || hit.has_focus() { Stroke::new(3.0, p.pill) } else { Stroke::new(1.5, PLUM) });
            ui.painter().galley(pos2(left, q[2].y.min(q[3].y) - 11.0 - name.size().y), name, Color32::WHITE);
            if hit.clicked() {
                (self.page, self.kind, self.stale) = (Page::Browse, Some(kind), true);
            }
        }
    }

    /// The installed mods as the front of a game box, one panel each.
    fn cover(&mut self, ui: &mut Ui, p: Pal) {
        let (all, wide) = (self.view.rows.len(), ui.available_width());
        let strays = self.view.strays.len();
        let high = ui.available_height() - 32.0 - if strays > 0 { 72.0 + 30.0 * strays.min(2) as f32 } else { 0.0 };
        let (rows, tall) = grid(all, wide, high);
        let (board, _) = ui.allocate_exact_size(vec2(wide, rows as f32 * tall + 8.0), Sense::hover());
        ui.painter().rect_filled(board, 0.0, if p.day { p.wall } else { PLUM });
        // A place of its own, so that the panels do not move what comes after the board.
        let mut on_board = ui.new_child(UiBuilder::new().max_rect(board));
        let mut n = 0;
        for row in 0..rows {
            for q in look::cut(board.shrink(4.0), row, rows, all / rows + usize::from(row < all % rows)) {
                self.panel(&mut on_board, n, q, p);
                n += 1;
            }
        }
    }

    /// Which of the installed mods the list shows, and in which order.
    fn options(&mut self, ui: &mut Ui, p: Pal) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for part in [Part::All, Part::On, Part::Off, Part::Updates, Part::Problems] {
                let n = self.view.rows.iter().filter(|r| part.has(r)).count();
                if chip(ui, part.name(), Some(n), self.part == part, p).clicked() {
                    self.part = part;
                }
            }
        });
        ui.horizontal(|ui| {
            look::search(ui, &mut self.find, "Find a mod", ui.available_width() - 150.0, p);
            look::pick(ui, "Order", ui.available_width(), if self.recent { "Last changed" } else { "By name" }, |ui| {
                for (recent, name) in [(false, "By name"), (true, "Last changed")] {
                    if choice(ui, self.recent == recent, name).clicked() {
                        self.recent = recent;
                    }
                }
            });
        });
        ui.add_space(4.0);
    }

    fn list(&mut self, ui: &mut Ui, p: Pal) {
        let words = self.find.to_lowercase();
        let mut rows: Vec<usize> = (0..self.view.rows.len()).collect();
        rows.retain(|n| {
            let r = &self.view.rows[*n];
            let t = format!("{} {}", r.m.name, r.m.author).to_lowercase();
            self.part.has(r) && words.split_whitespace().all(|w| t.contains(w))
        });
        if self.recent {
            // The history is newest first. Mods without one were there before it began.
            rows.sort_by_cached_key(|n| self.view.history.iter().position(|u| u.id == self.view.rows[*n].id).unwrap_or(usize::MAX));
        }
        if rows.is_empty() {
            ui.add_space(24.0);
            ui.label(match self.part {
                _ if !words.is_empty() => "No installed mod has that name.",
                Part::Updates => "Everything is up to date.",
                Part::Problems => "No problems. Every mod has all its files and can load.",
                Part::Off => "No mod is off.",
                _ => "No mod is on.",
            });
        }
        ui.spacing_mut().item_spacing.y = 4.0;
        for n in rows {
            self.line(ui, n, p);
        }
    }

    /// One installed mod in the list.
    fn line(&mut self, ui: &mut Ui, n: usize, p: Pal) {
        let r = self.view.rows[n].clone();
        let (say, loud) = r.say();
        let (all, hit) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::click());
        hit.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Details of {}, {say}", r.m.name)));
        let picked = self.open.as_ref() == Some(&r.id);
        if picked || hit.hovered() || hit.has_focus() {
            ui.painter().rect_filled(all, 6.0, p.raised);
        }
        if picked || hit.has_focus() {
            ui.painter().rect_stroke(all, 6.0, Stroke::new(2.0, p.hot), egui::StrokeKind::Inside);
        }
        let q = look::quad(Rect::from_min_size(all.min + vec2(8.0, 7.0), vec2(82.0, 46.0)));
        let (image, kind) = self.item(&r.id).map_or(Default::default(), |i| (i.image.clone(), i.kind.clone()));
        if ui.is_rect_visible(all) {
            self.art(ui, &image, &kind, q, if r.on == Some(false) { NIGHT } else { Color32::WHITE }, p);
        }
        let side = Rect::from_min_max(all.min + vec2(104.0, 0.0), all.max - vec2(12.0, 0.0));
        let mut side = ui.new_child(UiBuilder::new().max_rect(side).layout(Layout::right_to_left(Align::Center)).id_salt(("line", &r.id)));
        self.flip(&mut side, &r, p);
        self.renew(&mut side, &r, all.width() < 560.0, p);
        let left = all.left() + 104.0;
        let room = side.min_rect().left() - left - 12.0;
        let name = look::line(ui.painter(), &r.m.name, bold(15.5), p.ink, room);
        let under = look::line(ui.painter(), &say, body(12.5), if loud { p.warn } else { p.soft }, room);
        let y = all.center().y - (name.size().y + under.size().y) / 2.0;
        let high = name.size().y;
        ui.painter().galley(pos2(left, y), name, p.ink);
        ui.painter().galley(pos2(left, y + high), under, p.soft);
        if hit.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.pick = Some(r.id.clone());
        }
    }

    /// The switch of one installed mod.
    fn flip(&mut self, ui: &mut Ui, r: &Row, p: Pal) {
        let free = self.busy.is_none() && !self.running;
        if switch(ui, r.on, free, &r.m.name, p).on_hover_text(if r.on == Some(false) { "Switch on" } else { "Switch off" }).clicked() {
            let (id, to, list) = (r.id.clone(), r.on == Some(false), self.items.clone());
            self.change("Switching", move |c| {
                c.set_on(&id, to)?;
                if to { flow::settle(c, &list, Some(&id), false) } else { Ok(String::new()) }
            });
        }
    }

    /// The button for a waiting update.
    fn renew(&mut self, ui: &mut Ui, r: &Row, short: bool, p: Pal) {
        let Some((tag, item)) = r.waiting().zip(self.item_of(&r.id)) else { return };
        let by_hand = flow::by_hand(&item, &r.m);
        let text = match (by_hand, short) {
            (true, true) => "Get".into(),
            (true, false) => format!("Get {tag}"),
            (_, true) => "Update".into(),
            _ => format!("Update to {tag}"),
        };
        if !button(ui, &text, p.pill, p, self.busy.is_none() && !self.running).on_hover_text(format!("{} is out", tag)).clicked() {
            return;
        }
        if r.id == flow::CAR_LOGOS {
            open_page(&format!("https://github.com/{}/releases/latest", item.repo));
            self.note = Some(("This one builds its files with its own installer. Run that, then check for updates again.".into(), false));
        } else if by_hand {
            self.note = Some((format!("{} opens in your browser. {}", item.name, self.by_browser()), false));
            self.fetch(item);
        } else {
            self.get(Want { item, ..Default::default() });
        }
    }

    /// What happens with a file that only a browser may fetch.
    fn by_browser(&self) -> &'static str {
        if self.downloads.is_dir() {
            "Download it there. Mangrove finds the file in your Downloads folder and asks before it installs anything. You can also drop it on this window."
        } else {
            "Download it there, then drop the file on this window."
        }
    }

    fn panel(&mut self, ui: &mut Ui, n: usize, q: Quad, p: Pal) {
        let r = self.view.rows[n].clone();
        let (say, loud) = r.say();
        let all = Rect::from_points(&q);
        let hit = ui.interact(all.shrink2(vec2(10.0, 4.0)), ui.scope_id().with(("panel", &r.id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        hit.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Details of {}, {say}", r.m.name)));
        let picked = self.open.as_ref() == Some(&r.id);

        // Colour while the mod is on, night while it is off.
        let lit = ui.ctx().animate_bool_with_time(hit.id.with("lit"), r.on != Some(false), 0.25);
        let (image, kind) = self.item(&r.id).map_or(Default::default(), |i| (if i.image.is_empty() { String::new() } else { format!("{POSTER}{}", i.image) }, i.kind.clone()));
        // Pictures are read only for the panels on the page.
        if ui.is_rect_visible(all) {
            self.art(ui, &image, &kind, q, NIGHT.lerp_to_gamma(Color32::WHITE, lit), p);
        }
        let (left, right, low) = (q[3].x + 14.0, q[2].x.min(q[1].x) - 14.0, q[2].y.min(q[3].y) - 11.0);
        let small = look::line(ui.painter(), &say, body(12.5), if loud { Color32::from_rgb(0xFF, 0xB0, 0xA8) } else { Color32::from_rgb(0xDD, 0xD5, 0xFA) }, right - left);
        // A long name takes a second line where the panel is high enough for it and the switch.
        let big = look::lines(ui.painter(), &r.m.name, bold(17.0), Color32::WHITE, right - left, if all.height() > 112.0 { 2 } else { 1 });
        look::fade(ui.painter(), q, big.size().y + small.size().y + 20.0);
        let edge = if picked { Stroke::new(3.5, if p.day { p.hot } else { Color32::WHITE }) } else if hit.hovered() || hit.has_focus() { Stroke::new(3.0, p.pill) } else { Stroke::new(1.5, PLUM) };
        look::outline(ui.painter(), q, edge);
        let (y, short) = (low - small.size().y, big.elided || small.elided);
        ui.painter().galley(pos2(left, y - big.size().y), big, Color32::WHITE);
        ui.painter().galley(pos2(left, y), small, Color32::WHITE);

        let top = q[0].y.max(q[1].y) + 11.0;
        let place = |x: f32, w: f32| UiBuilder::new().max_rect(Rect::from_min_size(pos2(x, top), vec2(w, 32.0))).layout(Layout::left_to_right(Align::Min));
        let (from, to) = (q[0].x.max(q[3].x) + 12.0, q[1].x.min(q[2].x) - 58.0);
        ui.scope_builder(place(to, 46.0).id_salt(("flip", &r.id)), |ui| self.flip(ui, &r, p));
        ui.scope_builder(place(from, to - from).id_salt(("up", &r.id)), |ui| self.renew(ui, &r, to - from < 170.0, p));
        let hit = if short { hit.on_hover_text(format!("{}, {say}", r.m.name)) } else { hit };
        if hit.clicked() {
            self.pick = Some(r.id.clone());
        }
    }

    fn browse(&mut self, ui: &mut Ui, p: Pal) {
        let before = (self.search.clone(), self.kind, self.only, self.reviewed, self.direct, self.works, self.sort);
        // In a small window the kinds go in a list.
        let roomy = ui.available_width() > ROOMY;
        let total: usize = self.counts.values().sum();
        let kinds: Vec<_> = std::iter::once((None, total)).chain(KINDS.map(|k| (Some(k), self.counts.get(k).copied().unwrap_or(0)))).collect();
        ui.horizontal(|ui| {
            ui.label(title("Browse", if roomy { 24.0 } else { 22.0 }));
            ui.add_space(if roomy { 10.0 } else { 6.0 });
            let wide = (ui.available_width() - if roomy { 150.0 } else { 44.0 }).min(420.0);
            let s = look::search(ui, &mut self.search, "Search all sites", wide, p);
            if ui.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
                s.request_focus();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let tip = if self.reading.is_empty() { "Looks for new mods. Mangrove also does that each time you open this page, at most once a minute, and at GTA6-Mods.io once an hour." } else { "Mangrove is looking for new mods right now." };
                if act(ui, Glyph::Refresh, "Refresh", roomy, self.rested(), p).on_hover_text(tip).clicked() {
                    self.look(Src::ALL.into(), true);
                }
            });
        });
        ui.add_space(2.0);
        // Taken before the filter row, which may ask for more room than there is.
        let wide = ui.available_width() - 14.0;
        ui.horizontal_wrapped(|ui| {
            look::pick(ui, "Order", 126.0, self.sort.name(), |ui| {
                for sort in Sort::ALL {
                    if choice(ui, self.sort == sort, sort.name()).clicked() {
                        self.sort = sort;
                    }
                }
            });
            look::pick(ui, "Where the mods are listed", 126.0, self.only.map_or("All sites", |s| s.name()), |ui| {
                for s in std::iter::once(None).chain(Src::ALL.into_iter().filter(|s| s.on(&self.view.st.off)).map(Some)) {
                    if choice(ui, self.only == s, s.map_or("All sites", |s| s.name())).clicked() {
                        self.only = s;
                    }
                }
            });
            if !roomy {
                look::pick(ui, "Kind of mod", 126.0, self.kind.unwrap_or("Everything"), |ui| {
                    for (k, n) in &kinds {
                        if choice(ui, self.kind == *k, &format!("{} ({n})", k.unwrap_or("Everything"))).clicked() {
                            self.kind = *k;
                        }
                    }
                });
            }
            self.reviewed ^= chip(ui, "Reviewed", None, self.reviewed, p).on_hover_text("Checked by aVIary's reviewers, who publish each file's checksum").clicked();
            self.direct ^= chip(ui, "One click", None, self.direct, p).on_hover_text("Mods that install from here. The others open their page.").clicked();
            if !self.view.st.runner.exe.as_os_str().is_empty() {
                let name = format!("Works on {}", self.view.st.runner.kind.name);
                self.works ^= chip(ui, &name, None, self.works, p).on_hover_text("Only mods that aVIary or players on PortWatch say work there. Those known not to work are never listed.").clicked();
            }
        });
        ui.add_space(2.0);
        if roomy {
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                for (k, n) in kinds {
                    if chip(ui, k.unwrap_or("Everything"), Some(n), self.kind == k, p).clicked() {
                        self.kind = k;
                    }
                }
            });
        }
        if before != (self.search.clone(), self.kind, self.only, self.reviewed, self.direct, self.works, self.sort) {
            self.filter();
        }
        if !self.source_errors.is_empty() {
            let failed: Vec<Src> = Src::ALL.into_iter().filter(|s| self.source_errors.contains_key(s)).collect();
            let who: Vec<_> = failed.iter().map(|s| s.name().to_string()).collect();
            ui.horizontal(|ui| {
                if ui.add_enabled(self.busy.is_none() && self.reading.is_empty(), egui::Button::new("Try again")).clicked() {
                    // Without aVIary's list the start did not get far.
                    if failed.contains(&Src::Aviary) { self.check(false) } else { drop(self.look(failed, true)) }
                }
                ui.label(RichText::new(format!("No answer from {}.", flow::some(&who))).color(p.warn)).on_hover_text("Settings shows what each site said.");
            });
        }
        ui.add_space(6.0);
        if self.shown.is_empty() {
            ui.add_space(30.0);
            ui.label(match self.items.is_empty() {
                true if !self.reading.is_empty() => "Reading the mod lists.",
                true => "The mod lists could not be read. Check your internet connection, then try again.",
                false => "No mod matches. Try fewer words, or another kind above.",
            });
            return;
        }
        let gap = 18.0;
        let cols = ((wide + gap) / (205.0 + gap)).floor().max(if wide > 540.0 { 3.0 } else { 2.0 }) as usize;
        let w = (wide - gap * (cols - 1) as f32) / cols as f32;
        let h = w * 9.0 / 16.0 + 82.0;
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        let key = (self.kind, self.sort as u8, self.only, self.reviewed, self.direct, self.works, self.search.clone());
        let out = ScrollArea::vertical().id_salt(key).auto_shrink(false).show_rows(ui, h, self.shown.len().div_ceil(cols), |ui, rows| {
            for row in rows {
                ui.horizontal(|ui| {
                    for n in row * cols..((row + 1) * cols).min(self.shown.len()) {
                        let i = self.items[self.shown[n]].clone();
                        self.card(ui, &i, vec2(w, h), p);
                    }
                });
            }
        });
        self.scrolled = out.state.clamped_offset().y > 1.0 || ui.rect_contains_pointer(out.inner_rect);
        // Back at the top, and with the mouse elsewhere, what came meanwhile takes its place.
        if self.late && !self.scrolled {
            (self.stale, self.late) = (true, false);
            ui.ctx().request_repaint();
        }
    }

    /// A mod in the catalogue: a slanted picture, name, one line, and where it is from.
    fn card(&mut self, ui: &mut Ui, i: &Item, size: egui::Vec2, p: Pal) {
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}, {}", i.name, i.kind)));
        let picked = self.open.as_ref().is_some_and(|id| i.is(id));
        let mut q = look::quad(Rect::from_min_size(rect.min, vec2(size.x, size.x * 9.0 / 16.0)));
        q[2].y -= 9.0;
        let sum = i.id.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b.into())) as usize;
        if !self.art(ui, &i.image, &i.kind, q, TINTS[sum % TINTS.len()], p) {
            // Many mods have no picture of their own. Their name on the scene tells them apart.
            let name = look::lines(ui.painter(), &i.name.to_uppercase(), look::deco(14.0), Color32::WHITE, size.x - 24.0, 2);
            look::fade(ui.painter(), q, name.size().y + 16.0);
            ui.painter().galley(pos2(q[3].x + 12.0, q[2].y - name.size().y - 5.0), name, Color32::WHITE);
        }
        let edge = if picked { Stroke::new(3.5, if p.day { p.hot } else { Color32::WHITE }) } else if r.hovered() || r.has_focus() { Stroke::new(3.0, p.hot) } else { Stroke::new(1.5, p.wall) };
        look::outline(ui.painter(), q, edge);
        let mut at = q[0] + vec2(9.0, 9.0);
        if self.view.rows.iter().any(|x| i.is(&x.id)) {
            at = look::tag(ui.painter(), at, "Installed", p.aqua);
        } else if i.card.is_some() {
            at = look::tag(ui.painter(), at, "Reviewed", p.pill);
        }
        if self.is_new(i) {
            look::tag(ui.painter(), at, "New", Color32::WHITE);
        }
        let (left, wide) = (rect.left() + 2.0, size.x - 4.0);
        let name = look::line(ui.painter(), &i.name, bold(15.5), p.ink, wide);
        let by = if i.author.is_empty() { String::new() } else { format!("by {}", i.author) };
        let about = look::lines(ui.painter(), if i.summary.is_empty() { &by } else { &i.summary }, body(12.5), p.ink, wide, 2);
        let stars = if i.stars > 0 { format!("{}, ", plural(i.stars as u64, "star")) } else { String::new() };
        let sites = i.from.iter().map(|f| f.0.name()).collect::<Vec<_>>().join(", ");
        let from = if i.from.len() > 1 { plural(i.from.len() as u64, "site") } else { sites.clone() };
        let foot = look::line(ui.painter(), &format!("{stars}{from}"), body(12.5), p.soft, wide);
        let (y, low) = (q[3].y + 4.0, rect.bottom() - foot.size().y);
        let high = name.size().y;
        ui.painter().galley(pos2(left, y), name, p.ink);
        ui.painter().galley(pos2(left, y + high), about, p.ink);
        ui.painter().galley(pos2(left, low), foot, p.soft);
        let r = if i.from.len() > 1 && r.hover_pos().is_some_and(|at| at.y > low) { r.on_hover_text(format!("Listed on {sites}")) } else { r };
        if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.pick = Some(i.id.clone());
        }
    }

    /// The mod's own picture, or a scene for its kind when it has none, which gives false.
    fn art(&mut self, ui: &Ui, image: &str, kind: &str, q: Quad, tint: Color32, p: Pal) -> bool {
        let (t, own) = match self.thumb(image) {
            Some(t) => (t, true),
            None if matches!(self.thumbs.get(image), Some(Thumb::Wait)) => {
                ui.painter().add(egui::Shape::convex_polygon(q.to_vec(), p.raised, Stroke::NONE));
                return true;
            }
            None => (self.scene(ui.ctx(), kind), false),
        };
        look::picture(ui.painter(), q, t.id(), 16.0 / 9.0, if own && TINTS.contains(&tint) { Color32::WHITE } else { tint });
        own
    }

    fn scene(&mut self, ctx: &Context, name: &str) -> TextureHandle {
        self.scenes.entry(name.into()).or_insert_with(|| look::art(ctx, name)).clone()
    }

    /// What is going on, or how it ended. A long message grows over the page and moves nothing.
    fn message(&mut self, ctx: &Context, room: Rect, p: Pal) {
        let busy = self.busy.clone().filter(|_| !self.urgent);
        let bad = match (&busy, &self.note) {
            (None, None) => return,
            (busy, note) => busy.is_none() && note.as_ref().is_some_and(|n| n.1),
        };
        let press = |ui: &mut Ui, text: &str| ui.add(egui::Button::new(RichText::new(text).font(bold(13.5))).min_size(vec2(72.0, 30.0)).corner_radius(15)).clicked();
        egui::Area::new(egui::Id::unique("message")).pivot(egui::Align2::LEFT_BOTTOM).fixed_pos(room.left_bottom() + vec2(22.0, -8.0)).show(ctx, |ui| {
            let round = egui::CornerRadius { nw: 0, ne: 0, sw: 12, se: 12 };
            Frame::new().fill(p.raised).corner_radius(round).inner_margin(Margin::symmetric(14, 6)).show(ui, |ui| {
                ui.set_width(room.width() - 44.0 - 28.0);
                ui.set_min_height(30.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let text = if let Some(b) = busy.clone() {
                        if b.starts_with("Downloading ") && press(ui, "Stop") {
                            self.w.net.stop.store(true, Relaxed);
                        }
                        b
                    } else if let Some((s, _)) = self.note.clone() {
                        if press(ui, "Close") {
                            (self.note, self.urgent) = (None, false);
                        }
                        s
                    } else {
                        String::new()
                    };
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if busy.is_some() {
                            ui.add(egui::Spinner::new().size(16.0).color(p.hot));
                            ui.add(Label::new(text).truncate());
                        } else {
                            let (at, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                            look::glyph(ui.painter(), at.center(), if bad { Glyph::Warn } else { Glyph::Check }, if bad { p.warn } else { p.hot });
                            ui.add(Label::new(text).wrap());
                        }
                    });
                });
            });
            let r = ui.min_rect();
            let top = Rect::from_min_size(r.min, vec2(r.width(), 3.0));
            if bad {
                ui.painter().rect_filled(top, 0.0, p.warn);
            } else {
                look::sunset(ui.painter(), top);
            }
        });
    }

    /// What the bar at the bottom says while nothing happens.
    fn hint(&self) -> String {
        match self.page {
            Page::Mods => "Drop a mod's file on this window to add it.".into(),
            Page::Browse => {
                let look = match self.asked {
                    _ if !self.reading.is_empty() => " Looking for new ones.".into(),
                    Some(t) => format!(" Checked {}{}.", ago(now().saturating_sub(t.elapsed().as_secs())), if self.fresh > 0 { format!(", {} new", self.fresh) } else { String::new() }),
                    None => String::new(),
                };
                format!("{} of {} from {}.{look}", self.shown.len(), plural(self.items.len() as u64, "mod"), plural(self.lists.len() as u64, "site"))
            }
            Page::History => "Saves are never changed without a copy of the ones you have.".into(),
            Page::Settings => "Changes are saved as you make them.".into(),
        }
    }

    /// The mod in the panel: the last one picked, or the page's first while that one is not here.
    fn chosen(&self) -> Option<String> {
        let mods = self.page == Page::Mods;
        let here = |id: &&String| if mods { self.view.rows.iter().any(|r| r.id == **id) } else { self.item_of(id).is_some() };
        let first = || if mods { Some(self.view.rows.first()?.id.clone()) } else { Some(self.items.get(*self.shown.first()?)?.id.clone()) };
        self.pick.as_ref().filter(here).cloned().or_else(first)
    }

    /// Everything about one mod, installed or not.
    fn detail(&mut self, ui: &mut Ui, p: Pal) {
        let Some(i) = self.open.clone().and_then(|id| self.item_of(&id)) else {
            ui.label(RichText::new("No mod to show yet.").text_style(egui::TextStyle::Heading));
            ui.label(RichText::new("Pick one on Browse to see what it does, who made it and where it is listed.").color(p.soft));
            return;
        };
        let id = &i.id;
        let free = self.busy.is_none();
        let row = self.view.rows.iter().position(|r| r.id == *id);
        ScrollArea::vertical().id_salt(id).auto_shrink(false).show(ui, |ui| {
            let w = ui.available_width();
            let (art, _) = ui.allocate_exact_size(vec2(w, w * 9.0 / 16.0), Sense::hover());
            let mut q = look::quad(art);
            q[2].y -= 14.0;
            self.art(ui, &i.image, &i.kind, q, Color32::WHITE, p);
            look::outline(ui.painter(), q, Stroke::new(1.5, p.raised));
            ui.add_space(4.0);
            ui.label(RichText::new(&i.name).text_style(egui::TextStyle::Heading));
            // For an installed mod the line below names the version that is really there.
            let tag = if i.tag.is_empty() || row.is_some() { String::new() } else { format!(", {}", i.tag) };
            ui.label(RichText::new(format!("{} by {}{tag}", i.kind, if i.author.is_empty() { "an unknown author" } else { &i.author }).trim().to_string()).color(p.soft));
            if !i.summary.is_empty() {
                ui.label(&i.summary);
            }
            ui.add_space(6.0);
            match row {
                None if i.direct() => {
                    if button(ui, "Install", p.pill, p, free && !self.running && self.view.found).clicked() {
                        self.get(Want { item: i.clone(), ..Default::default() });
                    }
                    let size = i.card.as_ref().filter(|c| c.size > 0).map_or(String::new(), |c| format!("The download is {}. ", flow::mb(c.size)));
                    ui.label(RichText::new(format!("{size}At your own risk: look at its stars and its page first. You see what it adds before anything is copied.")).small().color(p.soft));
                }
                None => {
                    if button(ui, "Open its page", p.pill, p, true).clicked() {
                        self.fetch(i.clone());
                    }
                    ui.label(RichText::new(self.by_browser()).small().color(p.soft));
                }
                Some(n) => self.installed(ui, n, &i, free, p),
            }
            // What the site found that hands out the file.
            if i.card.is_none()
                && !i.home()
                && let Some(h) = flow::held(&i, None).or(i.held.first()).filter(|h| h.scan.is_some())
            {
                let ((found, bad), site) = (h.scanned(), Src::of(&h.page).map_or("Its page", Src::name));
                mark(ui, if bad { Glyph::Warn } else { Glyph::Check }, if bad { p.warn } else { p.hot }, RichText::new(format!("{site} says: {found}.")).size(13.0));
            }
            if self.view.found {
                let name = &self.view.st.runner.kind.name;
                let (sign, color, said) = match self.view.st.runner.works(&i, &self.kinds) {
                    Some(true) => (Glyph::Check, p.hot, format!("Reported to work on {name}.")),
                    Some(false) => (Glyph::Warn, p.warn, format!("Reported not to work on {name}.")),
                    None => (Glyph::Dash, p.soft, format!("No reports for {name} yet.")),
                };
                ui.add_space(2.0);
                mark(ui, sign, color, RichText::new(said).size(13.0));
            }
            ui.add_space(8.0);
            if !i.how().is_empty() {
                ui.label(RichText::new("How to use it").font(bold(14.5)));
                ui.label(i.how());
            }
            let mine = |r: &Row| self.item(&r.id).map_or(vec![], |i| flow::keys(i, &r.m));
            let used = row.map_or(i.keys().to_vec(), |n| flow::keys(&i, &self.view.rows[n].m));
            if !used.is_empty() {
                look::keys(ui, &used, p);
            }
            for r in self.view.rows.iter().filter(|r| r.id != *id && r.on == Some(true)) {
                let both = flow::shared(&used, &mine(r));
                if !both.is_empty() {
                    mark(ui, Glyph::Warn, p.warn, RichText::new(format!("{} uses {} too.", r.m.name, both.join(" and "))).size(13.0));
                }
            }
            let needs: Vec<_> = flow::needs(&i, &self.items).into_iter().map(|(name, i)| (name, i.map(|i| i.id.clone()))).collect();
            if !needs.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Needs:");
                    for (name, id) in needs {
                        match id {
                            // On My mods only the installed ones have a place, so this goes to Browse.
                            Some(id) => {
                                if ui.link(name).clicked() {
                                    self.pick = Some(id);
                                    self.page = Page::Browse;
                                }
                            }
                            None => drop(ui.label(name)),
                        }
                    }
                });
            }
            let source = !i.repo.is_empty() && !i.from.iter().any(|f| f.0 == Src::GitHub);
            if !i.from.is_empty() || source {
                ui.add_space(8.0);
                ui.label(RichText::new("Listed on").font(bold(14.5)));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(14.0, 3.0);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    for (s, url, tag) in &i.from {
                        if ui.link(format!("{} {tag}", s.name()).trim()).clicked() {
                            open_page(url);
                        }
                    }
                    if source && ui.link("Source and releases").clicked() {
                        open_page(&format!("https://{}/{}", crate::net::host(&i.forge).unwrap_or("github.com"), i.repo));
                    }
                });
            }
            ui.add_space(12.0);
        });
    }

    fn installed(&mut self, ui: &mut Ui, n: usize, i: &Item, free: bool, p: Pal) {
        let r = &self.view.rows[n];
        // Reinstalling fetches the newest version, so say so when that is another one.
        let (newer, fetch) = (r.update.clone(), !flow::by_hand(i, &r.m));
        let (id, own, files) = (r.id.clone(), r.m.own_installer && r.id != VISE, r.m.files.len());
        let mut hold = r.m.hold;
        let can = free && !self.running;
        let count = plural(files as u64, "file");
        ui.label(if r.m.tag.is_empty() { format!("Installed: {count} of your own.") } else { format!("Installed: {} with {count}.", r.m.tag) });
        let source = i.direct() || Src::of(&r.m.page).is_some();
        if source && ui.add_enabled_ui(free, |ui| setting(ui, &mut hold, "Keep this version, skip its updates", p)).inner {
            let id = id.clone();
            self.change("Saving", move |c| {
                if let Some(m) = c.st.mods.get_mut(&id) {
                    m.hold = hold;
                }
                c.save().map(|_| String::new())
            });
        }
        if let Some(t) = newer.as_ref().filter(|_| fetch)
            && button(ui, &format!("Update to {t}"), p.pill, p, can).clicked()
        {
            self.get(Want { item: i.clone(), ..Default::default() });
        }
        if let Some(t) = newer.as_ref().filter(|_| !fetch && id != flow::CAR_LOGOS) {
            if button(ui, &format!("Get {t} from its page"), p.pill, p, can).clicked() {
                self.fetch(i.clone());
            }
            ui.label(RichText::new(self.by_browser()).small().color(p.soft));
        }
        ui.horizontal_wrapped(|ui| {
            // All three fit in the narrow panel of a small window.
            ui.spacing_mut().button_padding.x = 11.0;
            ui.spacing_mut().item_spacing.x = 7.0;
            if ui.add_enabled(free, egui::Button::new("Check files")).on_hover_text("Compares every file with what the author shipped").clicked() {
                let id = id.clone();
                self.change("Checking files", move |c| {
                    let (gone, edited) = (c.missing(&id), c.changed(&id));
                    let name = c.st.mods[&id].name.clone();
                    Ok(match (gone.is_empty(), edited.is_empty()) {
                        (true, true) => format!("All files of {name} are as shipped."),
                        (true, _) => format!("Changed since install: {}.", flow::some(&edited)),
                        _ => format!("Missing: {}. Reinstall {name} to repair it.", flow::some(&gone)),
                    })
                });
            }
            if fetch && newer.is_none() && ui.add_enabled(can, egui::Button::new("Reinstall")).clicked() {
                self.get(Want { item: i.clone(), ..Default::default() });
            }
            ui.add_space(6.0);
            if !own && ui.add_enabled(can, egui::Button::new(RichText::new("Remove").color(p.warn))).on_hover_text("You can undo this").clicked() {
                self.change("Removing", move |c| {
                    let name = c.st.mods[&id].name.clone();
                    c.uninstall(&id).map(|_| format!("Removed {name}. Undo is under Undo and saves."))
                });
            }
        });
        if own {
            ui.label(RichText::new("Its own installer placed it, so that also has to remove it. Switching it off here works.").small().color(p.soft));
        }
    }

    fn history(&mut self, ui: &mut Ui, p: Pal) {
        let free = self.busy.is_none() && !self.running;
        ui.label(title("Undo and saves", 24.0));
        ui.add_space(8.0);
        let [mut a, mut b] = halves(ui);
        section(&mut a, "Changes", p, |ui| {
            ui.label(RichText::new("Undo puts back every file a change replaced or removed.").small().color(p.soft));
            ui.add_space(6.0);
            ScrollArea::vertical().id_salt("changes").auto_shrink(false).show(ui, |ui| {
                if self.view.history.is_empty() {
                    mark(ui, Glyph::Back, p.soft, "No changes yet. Installs, updates and removals show up here.");
                }
                let mut seen = BTreeSet::new();
                let mut go = None;
                for u in &self.view.history {
                    let newest = seen.insert(&u.id);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(free && newest, egui::Button::new("Undo")).on_disabled_hover_text(if newest { "Not while the game or another change is running" } else { "Undo this mod's newer change first" }).clicked() {
                            go = Some((u.dir.clone(), u.what.clone()));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(8.0);
                            ui.label(RichText::new(ago(u.at)).small().color(p.soft));
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(Label::new(&u.what).truncate()));
                        });
                    });
                }
                if let Some((dir, what)) = go {
                    self.change("Undoing", move |c| c.undo(&dir).map(|kept| format!("Undone: {what}.{kept}")));
                }
            });
        });
        section(&mut b, "Game saves", p, |ui| {
            ui.label(RichText::new("Copied before every install and update, if they changed. The last 10 are kept.").small().color(p.soft));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if button(ui, "Copy saves now", p.pill, p, self.busy.is_none()).clicked() {
                    self.change("Copying saves", |c| Ok(if c.copy_saves()? { "Your saves are copied." } else { "The newest copy already matches your saves." }.into()));
                }
                if self.view.st.runners().count() > 1 && ui.button("Copy to another runner").on_hover_text("So that you go on there where you stopped here").clicked() {
                    self.open_trip();
                }
            });
            ui.add_space(6.0);
            ScrollArea::vertical().id_salt("saves").auto_shrink(false).show(ui, |ui| {
                if self.view.saves.is_empty() {
                    mark(ui, Glyph::Copy, p.soft, "No copies yet.");
                }
                for s in &self.view.saves {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(free, egui::Button::new("Restore")).clicked() {
                            self.restore = Some(s.dir.clone());
                        }
                        if ui.button("Open").on_hover_text("Shows this copy in its folder").clicked() {
                            open(&s.dir);
                        }
                        ui.label(format!("{}, {:.1} MB", ago(s.at), s.size as f64 / 1e6));
                    });
                }
            });
        });
    }

    fn settings(&mut self, ui: &mut Ui, p: Pal) {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.label(title("Settings", 24.0));
            ui.add_space(8.0);
            let mut st = self.view.st.clone();
            let (mut dirty, mut light) = (false, false);
            let [mut a, mut b] = halves(ui);
            section(&mut a, "Runner", p, |ui| {
                ui.add_enabled_ui(self.busy.is_none(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let now = &self.view.st.runner;
                        let mut to = None;
                        look::pick(ui, "The runner whose mods you see", 170.0, &if now.exe.as_os_str().is_empty() { "Not chosen".into() } else { self.view.st.called(now) }, |ui| {
                            for (r, _) in self.view.st.runners() {
                                if choice(ui, r.same(now), &self.view.st.called(r)).on_hover_text(r.exe.display().to_string()).clicked() {
                                    to = Some(r.clone());
                                }
                            }
                        });
                        if ui.button("Add a runner").on_hover_text("Choose the program that runs the game").clicked() {
                            self.add_runner();
                            st = self.view.st.clone();
                        }
                        let free = !self.searching && !self.running && !self.kinds.is_empty();
                        if ui.add_enabled(free, egui::Button::new(if self.searching { "Looking" } else { "Find runners" })).on_hover_text("Looks for runners on the drives of this PC").clicked() {
                            self.search_runners(true);
                        }
                        if let Some((from, to)) = self.route().filter(|_| self.view.found)
                            && ui.button("Copy mods").on_hover_text("From one runner to another, after a check of each mod").clicked()
                        {
                            self.open_carry(from, to, false);
                        }
                        if let Some(r) = to {
                            self.change_runner(r);
                            st = self.view.st.clone();
                        }
                    });
                });
                ui.label(RichText::new(if st.runner.exe.as_os_str().is_empty() { "Choose the program that runs the game.".into() } else { st.runner.exe.display().to_string() }).small().color(p.soft));
                // Several runners name their program alike, and only the user knows which one it is.
                let now = self.view.st.runner.clone();
                let file = now.exe.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let alike: Vec<Kind> = self.kinds.iter().filter(|k| k.exe.iter().any(|e| e.eq_ignore_ascii_case(&file))).cloned().collect();
                let unlisted = now.kind.id.is_empty();
                // Whoever answered can still change the answer.
                if !alike.is_empty() && (unlisted || alike.len() > 1 || now.told) {
                    const OTHER: &str = "One that Mangrove does not know";
                    let called = |k: &Kind| if k.by.is_empty() { k.name.clone() } else { format!("{} by {}", k.name, k.by) };
                    let is = alike.iter().find(|k| k.id == now.kind.id);
                    let mut to = None;
                    ui.add_space(6.0);
                    ui.label(format!("Several runners have a {file}. Yours is:"));
                    ui.add_enabled_ui(self.busy.is_none(), |ui| {
                        look::pick(ui, "Which runner this is", 280.0, &if unlisted { OTHER.into() } else { called(is.unwrap_or(&now.kind)) }, |ui| {
                            for k in &alike {
                                if choice(ui, k.id == now.kind.id, &called(k)).clicked() {
                                    to = Some(Runner::new(k.clone(), now.exe.clone()));
                                }
                            }
                            if choice(ui, unlisted, OTHER).clicked() {
                                to = Some(Runner::unlisted(&now.exe));
                            }
                        });
                    });
                    ui.label(RichText::new("Mangrove uses this to say which mods work. If you are not sure, leave it.").small().color(p.soft));
                    if let Some(r) = to.filter(|r| r.kind.id != now.kind.id) {
                        self.change_runner(Runner { told: true, ..r });
                        st = self.view.st.clone();
                    }
                }
            });
            section(&mut a, "Launcher that Play opens", p, |ui| {
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.busy.is_none(), egui::Button::new("Choose")).clicked()
                        && let Some(g) = choose(Some(("Program", &["exe"])))
                    {
                        st.launcher = g;
                        dirty = true;
                    }
                    ui.add(Label::new(match st.runner.launcher() {
                        _ if !st.launcher.as_os_str().is_empty() => st.launcher.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                        Some(_) => format!("{}'s own launcher", st.runner.kind.name),
                        None => "Not chosen".into(),
                    }).truncate());
                });
                if !st.launcher.as_os_str().is_empty() {
                    ui.label(RichText::new(st.launcher.display().to_string()).small().color(p.soft));
                }
            });
            section(&mut a, "Folders", p, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Open the runner's folder").clicked() {
                        open(self.view.st.runner.dir());
                    }
                    if ui.button("Open Mangrove's data").clicked() {
                        open(&self.w.home);
                    }
                });
            });
            section(&mut a, &format!("Mangrove {}", own::VERSION), p, |ui| {
                ui.horizontal(|ui| {
                    let free = self.busy.is_none();
                    if let Some(tag) = self.own.clone() {
                        if button(ui, &format!("Update to {tag}"), p.pill, p, free).clicked() {
                            self.update_own();
                        }
                    } else if ui.add_enabled(free, egui::Button::new("Check for a new version")).clicked() {
                        self.job("Looking for a new Mangrove", |w| {
                            let Some(tag) = own::newest(&w.net)? else { return Ok("This is the newest Mangrove.".into()) };
                            w.send(Msg::Own(tag.clone()));
                            Ok(format!("Mangrove {tag} is out."))
                        });
                    }
                    if ui.link("What is new").clicked() {
                        open_page(&format!("{}/releases", own::PAGE));
                    }
                });
                if self.gone {
                    ui.label(RichText::new("Mangrove's page on GitHub is gone. New versions can be on its other page.").color(p.warn));
                    if ui.link("Open its other page").on_hover_text(own::SPARE).clicked() {
                        open_page(own::SPARE);
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label(RichText::new("Thanks to ").small().color(p.soft));
                    if ui.link(RichText::new("@celguar").small()).on_hover_text("Opens his version of Mangrove in your browser").clicked() {
                        open_page("https://git.gtahub.st/celg/Mangrove-Manager");
                    }
                    ui.label(RichText::new(", who shared his version and helped to improve this one.").small().color(p.soft));
                });
            });
            section(&mut b, "Downloads and display", p, |ui| {
                let mut auto = !st.ask_before_updates;
                dirty |= setting(ui, &mut auto, "Install updates by itself", p);
                st.ask_before_updates = !auto;
                ui.label(RichText::new("When Mangrove starts, and when you press \"Check for updates\". Each one can be undone. At the start only versions that aVIary reviewed install. Others wait for the button, and so does VISE.").small().color(p.soft));
                let mut settle = !st.leave_conflicts;
                dirty |= setting(ui, &mut settle, "Resolve conflicts by itself", p);
                st.leave_conflicts = !settle;
                ui.label(RichText::new("Of two mods that do not work together, the one you switched on last stays on. If two use the same key, one gets another key where its settings allow that.").small().color(p.soft));
                dirty |= setting(ui, &mut st.scan, "Check every download with Microsoft Defender", p);
                light = setting(ui, &mut st.day, "Daylight colours", p);
                if light {
                    look::style(ui.ctx(), pal(st.day));
                }
            });
            if dirty || light {
                self.view.st = st.clone();
                self.unsaved = Some(st);
            }
            let mut flip = None;
            section(&mut b, "Where the mods come from", p, |ui| {
                for s in Src::ALL {
                    ui.horizontal(|ui| {
                        let mut on = s.on(&self.view.st.off);
                        if s == Src::Aviary {
                            switch(ui, Some(true), false, s.name(), p).on_hover_text("Always on, because it brings the reviews and the list of blocked mods");
                            ui.label(s.name());
                        } else if setting(ui, &mut on, s.name(), p) {
                            flip = Some((s, on));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| match (self.lists.get(&s), self.source_errors.get(&s)) {
                            _ if !on => drop(ui.label(RichText::new("off").color(p.soft))),
                            (_, Some(e)) => drop(ui.add(Label::new(RichText::new(format!("no answer ({e})")).color(p.warn)).truncate())),
                            (Some(l), _) => drop(ui.label(plural(l.len() as u64, "mod"))),
                            _ => drop(ui.label(RichText::new("not read yet").color(p.soft))),
                        });
                    });
                }
                ui.label(RichText::new(format!("{} different mods. The lists belong to their sites. Downloads come from each author's own releases, or from the site's own server.", self.items.len())).small().color(p.soft));
                if ui.link("Look around on GTA HUB").on_hover_text("Opens in your browser").clicked() {
                    open_page("https://git.gtahub.st/explore/repos");
                }
            });
            if let Some((s, on)) = flip {
                self.view.st.off.retain(|o| o != s.name());
                if on {
                    drop(self.look(vec![s], false));
                } else {
                    self.view.st.off.push(s.name().into());
                    self.lists.remove(&s);
                    self.source_errors.remove(&s);
                    self.only = self.only.filter(|o| *o != s);
                    self.relist();
                }
                self.unsaved = Some(self.view.st.clone());
            }
            ui.allocate_rect(a.min_rect().union(b.min_rect()), Sense::hover());
        });
    }

    fn dialogs(&mut self, ctx: &Context, p: Pal) {
        // The job behind these two still tidies up for a moment. A click on Install before its end would be lost.
        if self.busy.is_none()
            && let Some(r) = self.ready.take()
        {
            let mut answer = None;
            let m = Modal::new(egui::Id::unique("ready")).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new(format!("Install {} {}", r.m.name, r.m.tag)).text_style(egui::TextStyle::Heading));
                if r.puts.is_empty() {
                    ui.label("VISE's own installer will place its files.");
                } else {
                    ui.label(format!("{} into {}:", plural(r.puts.len() as u64, "file"), self.view.st.runner.kind.name));
                    Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(10).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                        ScrollArea::vertical().max_height(120.0).auto_shrink([false, true]).show(ui, |ui| {
                            for (_, rel) in &r.puts {
                                ui.label(RichText::new(rel).small());
                            }
                        });
                    });
                }
                if !r.news.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new("What is new").font(bold(14.5)));
                    ScrollArea::vertical().id_salt("news").max_height(110.0).auto_shrink([false, true]).show(ui, |ui| ui.label(&r.news));
                }
                ui.add_space(6.0);
                for n in &r.notes {
                    mark(ui, Glyph::Check, p.hot, RichText::new(n).color(p.soft));
                }
                if !r.origin.is_empty() {
                    mark(ui, Glyph::Dash, p.soft, RichText::new(&r.origin).color(p.soft));
                }
                for w in &r.warnings {
                    mark(ui, Glyph::Warn, p.warn, RichText::new(w).font(bold(14.0)).color(p.warn));
                }
                let stars = self.item(&r.id).map(|i| i.stars).filter(|n| *n > 0);
                mark(ui, Glyph::Warn, p.warn, RichText::new(flow::risk(r.scanned, stars)).font(bold(14.0)).color(p.warn));
                if ui.link("Look it up on VirusTotal").on_hover_text("VirusTotal shows what about 70 virus scanners say about a file. Opens your browser with the file's checksum. Nothing is uploaded.").clicked() {
                    open_page(&format!("https://www.virustotal.com/gui/file/{}", r.sha));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if button(ui, "Install", p.pill, p, !self.running).clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        answer = Some(false);
                    }
                });
            });
            match answer {
                Some(true) => {
                    let list = self.items.clone();
                    self.change(&format!("Installing {}", r.m.name), move |c| {
                        let id = r.id.clone();
                        let said = flow::commit(c, *r)?;
                        Ok(format!("{said} {}", flow::settle(c, &list, Some(&id), false).unwrap_or_else(|e| e)).trim().into())
                    });
                }
                _ if answer == Some(false) || m.should_close() => drop(std::fs::remove_dir_all(self.w.home.join("tmp"))),
                _ => self.ready = Some(r),
            }
        }
        if self.busy.is_none()
            && let Some((mut w, folder, options)) = self.ask.take()
        {
            let mut choice = None;
            let m = Modal::new(egui::Id::unique("ask")).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new(format!("Which {}?", w.item.name)).text_style(egui::TextStyle::Heading));
                ui.label(if folder { "This download holds several versions of the same files. Its page says which one you need." } else { "The author offers several files. The page says which one you need." });
                ui.add_space(6.0);
                for o in &options {
                    if ui.button(if o.is_empty() { "The files outside any folder" } else { o }).clicked() {
                        choice = Some(o.clone());
                    }
                }
                ui.add_space(6.0);
                if ui.link("Open its page").clicked() {
                    open_page(&if w.item.repo.is_empty() { w.item.page.clone() } else { format!("https://{}/{}", crate::net::host(&w.item.forge).unwrap_or("github.com"), w.item.repo) });
                }
                if ui.button("Cancel").clicked() {
                    choice = Some("\0".into());
                }
            });
            match choice {
                Some(c) if c == "\0" => {}
                Some(c) => {
                    *(if folder { &mut w.folder } else { &mut w.file }) = Some(c);
                    self.get(*w);
                }
                None if m.should_close() => {}
                None => self.ask = Some((w, folder, options)),
            }
        }
        if let Some(c) = self.carry.take() {
            self.ask_carry(ctx, c, p);
        }
        if let Some(t) = self.trip.take() {
            let (mut copy, mut done, mut other) = (false, false, None);
            let m = Modal::new(egui::Id::unique("trip")).show(ctx, |ui| {
                ui.set_width(480.0);
                ui.label(RichText::new("Copy your game saves").text_style(egui::TextStyle::Heading));
                other = t.choose(ui, &self.view.st, |_| true);
                ui.add_space(6.0);
                for (r, at) in [(&t.from, t.at[0]), (&t.to, t.at[1])] {
                    let when = at.map_or("no saves yet".into(), |at| format!("last saved {}", ago(at)));
                    ui.label(format!("{}: {when}.", self.view.st.called(r)));
                }
                ui.add_space(6.0);
                if let Some(no) = t.no.as_ref().or(t.doubt.as_ref()) {
                    mark(ui, Glyph::Warn, p.warn, RichText::new(no).font(bold(14.0)).color(p.warn));
                }
                if t.no.is_none() {
                    let to = self.view.st.called(&t.to);
                    let kept = if t.at[1].is_some() { format!("The saves in {to} are replaced. They are copied first, and \"Restore\" on this page brings them back when {to} is chosen in Settings.") } else { String::new() };
                    ui.label(RichText::new(format!("All saves go along, with the game's own settings. They also stay in {}. {kept}", self.view.st.called(&t.from)).trim()).small().color(p.soft));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    copy = button(ui, "Copy saves", p.pill, p, t.no.is_none() && self.busy.is_none() && !self.running).clicked();
                    done = ui.button("Cancel").clicked();
                });
            });
            if let Some((from, to)) = other {
                self.trip = Some(Trip::new(from, to, &self.kinds));
            } else if copy {
                let to = self.view.st.called(&t.to);
                self.change("Copying saves", move |c| c.take_saves(&t.from, &t.to).map(|_| format!("Your saves are in {to} now.")));
            } else if !done && !m.should_close() {
                self.trip = Some(t);
            }
        }
        if let Some(dir) = self.restore.take() {
            let mut answer = None;
            let m = Modal::new(egui::Id::unique("restore")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(RichText::new("Restore these saves?").text_style(egui::TextStyle::Heading));
                ui.label("They replace your current saves. Your current saves are copied first, so you can go back.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if button(ui, "Restore", p.pill, p, true).clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        answer = Some(false);
                    }
                });
            });
            match answer {
                Some(true) => self.change("Restoring saves", move |c| c.restore_saves(&dir).map(|_| "Your saves are restored.".into())),
                _ if answer == Some(false) || m.should_close() => {}
                _ => self.restore = Some(dir),
            }
        }
    }

    fn ask_carry(&mut self, ctx: &Context, mut c: Carry, p: Pal) {
        let (mut done, mut copy, mut hide, mut other) = (false, false, false, None);
        let m = Modal::new(egui::Id::unique("carry")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.label(RichText::new(if c.new { format!("New runner: {}. Copy your mods?", c.to.kind.name) } else { "Copy mods to another runner".into() }).text_style(egui::TextStyle::Heading));
            other = c.trip.choose(ui, &self.view.st, |r| r.1 > 0);
            ui.add(Label::new(RichText::new(c.to.exe.display().to_string()).small().color(p.soft)).truncate());
            ui.add_space(6.0);
            Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(10).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                ScrollArea::vertical().max_height((ctx.content_rect().height() - 390.0).clamp(150.0, 380.0)).auto_shrink([false, true]).show(ui, |ui| {
                    for l in &mut c.lines {
                        let (sign, color) = match l.fit {
                            Fit::Works | Fit::Likely => (Glyph::Check, p.hot),
                            Fit::Unknown | Fit::There => (Glyph::Dash, p.soft),
                            Fit::Doubt | Fit::Never => (Glyph::Warn, p.warn),
                        };
                        ui.add_enabled(l.can(), egui::Checkbox::new(&mut l.take, RichText::new(&l.name).font(bold(14.5))));
                        ui.horizontal(|ui| {
                            ui.add_space(22.0);
                            mark(ui, sign, color, RichText::new(&l.why).size(13.0).color(if color == p.warn { p.warn } else { p.soft }));
                        });
                        ui.add_space(4.0);
                    }
                });
            });
            carry::pull(&mut c.lines);
            ui.add_space(6.0);
            ui.add_enabled(c.trip.no.is_none(), egui::Checkbox::new(&mut c.saves, RichText::new("Copy the game saves too").font(bold(14.5))));
            let about = match (&c.trip.no, &c.trip.doubt, c.trip.at[1]) {
                (Some(no), ..) => no.clone(),
                (_, Some(doubt), _) => doubt.clone(),
                (.., Some(_)) => format!("They replace the ones in {}, which are copied first.", self.view.st.called(&c.to)),
                _ => format!("Last saved {}.", ago(c.trip.at[0].unwrap_or(0))),
            };
            ui.horizontal(|ui| {
                ui.add_space(22.0);
                ui.label(RichText::new(about).size(13.0).color(p.soft));
            });
            ui.add_space(4.0);
            ui.label(RichText::new(format!("They stay in {}, too, and Mangrove then shows {}. Settings you changed come along, and each copy can be undone.", self.view.st.called(&c.from), self.view.st.called(&c.to))).small().color(p.soft));
            ui.add_space(6.0);
            let n = c.lines.iter().filter(|l| l.take).count();
            ui.horizontal(|ui| {
                let free = (n > 0 || c.saves) && self.busy.is_none() && self.unsaved.is_none() && !self.running;
                let what = match (n, c.saves) {
                    (0, true) => "the saves".into(),
                    (_, true) => format!("{} and the saves", plural(n as u64, "mod")),
                    _ => plural(n as u64, "mod"),
                };
                copy = button(ui, &format!("Copy {what}"), p.pill, p, free).clicked();
                done = ui.button("Not now").clicked();
                // One with mods, or the one in use, is in the list for a reason.
                let empty = !c.to.same(&self.view.st.runner) && self.view.st.mods_of(&c.to).is_empty();
                hide = empty && ui.link("Do not list this runner").on_hover_text("Mangrove does not offer it again. \"Add a runner\" brings it back.").clicked();
            });
        });
        if let Some((from, to)) = other {
            let new = c.new && to.same(&c.to);
            self.open_carry(from, to, new);
        } else if copy {
            let (list, mods) = (self.items.clone(), c.lines.iter().filter(|l| l.take).map(|l| (l.id.clone(), l.fetch)).collect::<Vec<_>>());
            self.page = Page::Mods;
            self.job(&format!("Copying mods to {}", c.to.kind.name), move |w| w.take_along(&list, &c.from, &c.to, &mods, c.saves));
        } else if hide {
            self.change("Saving", move |s| {
                s.st.others.retain(|o| !o.runner.same(&c.to));
                s.st.ignored.push(c.to.exe);
                s.save().map(|_| String::new())
            });
        } else if !done && !m.should_close() {
            self.carry = Some(c);
        }
    }

    /// The mod that a file belongs to: the only one whose file has this very name, else the only one whose file has the same
    /// name with another version. An installed mod counts first, and any other one has to be called like the file then.
    fn whose(&self, name: &str) -> Option<String> {
        let mine: Vec<(&str, &str)> = self.view.rows.iter().map(|r| (&*r.id, &*r.m.asset)).collect();
        let files = |i: &'_ Item| -> Vec<String> { i.card.as_ref().and_then(|c| c.url.rsplit('/').next()).into_iter().chain(i.held.iter().map(|h| &*h.file.name)).map(crate::net::unescape).collect() };
        let theirs: Vec<(&Item, String)> = self.items.iter().flat_map(|i| files(i).into_iter().map(move |f| (i, f))).collect();
        let only = |ids: Vec<&str>| ids.first().filter(|a| ids.iter().all(|b| b == *a)).map(|id| id.to_string());
        let same = |f: &str| !f.is_empty() && first_name(f) == first_name(name);
        // "v1.2.zip" says nothing about the mod.
        let telling = name.rsplit_once('.').map_or(name, |x| x.0).chars().filter(|c| c.is_alphabetic() && !"vV".contains(*c)).count() >= 4;
        let near = |f: &str| telling && !f.is_empty() && same_file(f, name);
        only(mine.iter().filter(|x| same(x.1)).map(|x| x.0).collect())
            .or_else(|| only(theirs.iter().filter(|x| same(&x.1)).map(|x| &*x.0.id).collect()))
            .or_else(|| only(mine.iter().filter(|x| near(x.1)).map(|x| x.0).collect()))
            .or_else(|| only(theirs.iter().filter(|x| near(&x.1) && sources::named_like(name, &x.0.name)).map(|x| &*x.0.id).collect()))
    }

    /// A file from the user. When it is a new version of something known, it goes there.
    fn bring(&mut self, f: PathBuf) {
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let stem = name.rsplit_once('.').map_or(name.clone(), |x| x.0.into());
        let item = self.whose(&name).and_then(|id| self.item_of(&id)).unwrap_or(Item { id: format!("local:{}", stem.to_lowercase()), name: stem, ..Default::default() });
        // The page of a mod without a repository may say what the file must be.
        let from = item.held.iter().find(|h| item.card.is_none() && !item.home() && !silent(h) && described(&f, h, &item.name)).cloned();
        self.get(Want { item, local: Some(f), from, ..Default::default() });
    }
}

/// Ctrl and + makes everything bigger, up to what a window of this `size` has room for.
fn zoom(size: egui::Vec2, now: f32) -> f32 {
    now.min((size * now / LEAST).min_elem().max(1.0))
}

/// Two columns of the same width.
fn halves(ui: &mut Ui) -> [Ui; 2] {
    let all = ui.available_rect_before_wrap();
    let w = (all.width() - 14.0) / 2.0;
    [0, 1].map(|n| ui.new_child(UiBuilder::new().id_salt(("half", n)).max_rect(Rect::from_min_size(all.min + vec2(n as f32 * (w + 14.0), 0.0), vec2(w, all.height())))))
}

impl App {
    /// Writes changed settings as soon as no job holds the folder. The window never waits for that.
    fn keep_settings(&mut self) {
        let Some(st) = self.unsaved.take() else { return };
        let mut c = match self.w.core.try_lock() {
            Ok(c) => c,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return self.unsaved = Some(st),
        };
        c.st.take_settings(&st);
        if let Err(e) = c.save() {
            self.note = Some((e, true));
        }
        self.view = view(&c);
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.frame += 1;
        self.receive(ctx);
        // The user may have started the game or used another program's switches meanwhile.
        if self.looked.elapsed() > Duration::from_secs(3) {
            self.looked = Instant::now();
            self.running = self.view.st.runner.running();
            if self.busy.is_none() && self.unsaved.is_none() && ctx.input(|i| i.focused) {
                self.view = view(&self.w.core());
            }
        }
        self.keep_settings();
        // Somebody comes back, perhaps from the game, where mods save their settings.
        let front = ctx.input(|i| i.focused);
        let back = !std::mem::replace(&mut self.front, front) && front;
        if back && self.busy.is_none() {
            let w = self.w.clone();
            thread::spawn(move || w.core().stage(&|_| ()));
        }
        // Every visit to Browse looks for new mods, and so does coming back to it.
        let came = std::mem::replace(&mut self.was, self.page) != self.page;
        if self.page == Page::Browse && (came || back) {
            if came {
                (self.stale, self.scrolled) = (true, false);
            }
            if self.rested() {
                self.look(Src::ALL.into(), false);
            }
        }
        if self.restart && self.busy.is_none() && self.unsaved.is_none() {
            own::RESTART.store(true, Relaxed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ctx.input(|i| i.focused) {
            ctx.request_repaint_after(Duration::from_secs(4));
        }
        self.brought.extend(ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect::<Vec<_>>()));
        if !self.brought.is_empty() && self.busy.is_none() && self.ready.is_none() && self.ask.is_none() {
            let f = self.brought.remove(0);
            self.bring(f);
        } else if !self.fetched.is_empty() && self.busy.is_none() && self.ready.is_none() && self.ask.is_none() {
            let w = self.fetched.remove(0);
            self.get(w);
        }
        let free = self.busy.is_none() && self.unsaved.is_none() && self.ready.is_none() && self.ask.is_none() && self.restore.is_none() && self.carry.is_none() && self.trip.is_none();
        if free
            && let Some(to) = self.offer.take()
            && let Some(from) = self.source(&to)
        {
            self.open_carry(from, to, true);
        }
        #[cfg(debug_assertions)]
        self.photo(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let p = pal(self.view.st.day);
        ui.ctx().set_zoom_factor(zoom(ui.ctx().content_rect().size(), ui.ctx().zoom_factor()));
        ui.painter().rect_filled(ui.ctx().content_rect(), 0.0, p.wall);
        // They follow from the window alone, so nothing on a page can move them.
        let (rail, side) = if ui.ctx().content_rect().width() < 1100.0 { (200.0, 308.0) } else { (240.0, 328.0) };
        Panel::left("rail").exact_size(rail).resizable(false).show_separator_line(false).frame(Frame::new()).show(ui, |ui| self.rail(ui, p));
        if self.stale {
            self.filter();
        }
        if self.pick.is_none() && self.busy.is_none() {
            self.pick = self.chosen();
        }
        self.open = self.chosen();
        self.read_page();
        if matches!(self.page, Page::Mods | Page::Browse) {
            let f = Frame::new().fill(p.raised).inner_margin(Margin::same(20));
            Panel::right("detail").exact_size(side).resizable(false).show_separator_line(false).frame(f).show(ui, |ui| self.detail(ui, p));
        }
        // Always there, so that the page keeps its place when a job starts or ends.
        let room = ui.available_rect_before_wrap();
        let edge = Margin::symmetric(26, 8);
        Panel::bottom("status").exact_size(46.0).resizable(false).show_separator_line(false).frame(Frame::new().inner_margin(edge)).show(ui, |ui| {
            if self.busy.is_none() && self.note.is_none() {
                ui.add_space(6.0);
                ui.add(Label::new(RichText::new(self.hint()).size(13.0).color(p.soft)).truncate());
            }
        });
        self.message(ui.ctx(), room, p);
        egui::CentralPanel::default().frame(Frame::new().fill(p.wall).inner_margin(Margin { left: 22, right: 22, top: 18, bottom: 0 })).show(ui, |ui| {
            #[cfg(test)]
            {
                self.area = ui.max_rect();
            }
            match self.page {
                Page::Mods => self.mods(ui, p),
                Page::Browse => self.browse(ui, p),
                Page::History => self.history(ui, p),
                Page::Settings => self.settings(ui, p),
            }
        });
        let hover = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        if hover {
            let r = ui.ctx().content_rect();
            let top = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop")));
            top.rect_filled(r, 0.0, PLUM.gamma_multiply(0.9));
            top.text(r.center(), egui::Align2::CENTER_CENTER, "DROP THE MOD TO INSTALL IT", look::deco(30.0), Color32::WHITE);
            look::sunset(&top, Rect::from_center_size(r.center() + vec2(0.0, 34.0), vec2(460.0, 4.0)));
        }
        self.dialogs(&ui.ctx().clone(), p);
    }
}

/// Pictures of the window for checking the design: `--shot page:pick file.png`.
#[cfg(debug_assertions)]
impl App {
    fn photo(&mut self, ctx: &Context) {
        let Some((what, file, left)) = self.shot.clone() else { return };
        ctx.request_repaint();
        let mut parts = what.split('|');
        self.page = match parts.next() {
            Some("browse") => Page::Browse,
            Some("history") => Page::History,
            Some("settings") => Page::Settings,
            _ => Page::Mods,
        };
        self.view.st.list = what.starts_with("list");
        if let Some(id) = parts.next().filter(|s| !s.is_empty()) {
            self.pick = Some(id.into());
        }
        if what.contains("trip") && self.trip.is_none() && !self.kinds.is_empty() {
            self.open_trip();
        }
        if what.contains("newest") {
            self.stale |= self.sort != Sort::Newest;
            self.sort = Sort::Newest;
        }
        if let Some(k) = KINDS.into_iter().find(|k| what.contains(&format!("kind={k}"))) {
            self.stale |= self.kind != Some(k);
            self.kind = Some(k);
        }
        if what.contains("note") && self.busy.is_none() {
            self.note = Some(("Could not check Real Car Logos: the author's site answered with an error (403), and Window Title: no answer within 20 seconds. Check your internet connection, then try again.".into(), true));
        }
        // Only the pictures of these mods, for pictures of the window that go on a page of ours.
        if let Some(keep) = what.split("plain=").nth(1) {
            let keep: Vec<&str> = keep.trim_end_matches(" wide").split('+').collect();
            Arc::make_mut(&mut self.items).iter_mut().filter(|i| !keep.contains(&&*i.name)).for_each(|i| i.image.clear());
        }
        if what.ends_with("small") {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(980.0, 640.0)));
        }
        if what.ends_with("wide") {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(1280.0, 720.0)));
        }
        if self.busy.is_some() || !self.reading.is_empty() || self.searching || self.offer.is_some() || self.thumbs.values().any(|t| matches!(t, Thumb::Wait)) {
            return;
        }
        if parts.next().is_some_and(|x| x.starts_with("get")) && self.ready.is_none() && self.ask.is_none() && left > 30 {
            self.shot = Some((what.clone(), file, 30));
            let item = self.pick.clone().and_then(|id| self.item_of(&id)).unwrap();
            return self.get(Want { item, ..Default::default() });
        }
        self.shot = Some((what, file.clone(), left.saturating_sub(1)));
        if left == 1 {
            let c = ctx.clone();
            ctx.request_screenshot(move |img| {
                let [w, h] = img.resolution();
                let raw: Vec<u8> = img.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
                image::RgbImage::from_raw(w as u32, h as u32, raw).unwrap().save(&file).unwrap();
                c.send_viewport_cmd(egui::ViewportCommand::Close);
            });
        }
    }
}
