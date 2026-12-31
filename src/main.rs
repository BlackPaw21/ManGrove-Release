#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod carry;
mod cli;
mod core;
mod flow;
mod look;
mod net;
mod own;
mod plan;
mod runner;
mod sources;
#[cfg(test)]
mod tests;

use eframe::egui;
use std::{
    path::PathBuf,
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};

#[cfg(not(debug_assertions))]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn AttachConsole(process: u32) -> i32;
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).filter(|a| a != own::UPDATED).collect();
    let (given, updated) = (args.clone(), std::env::args().any(|a| a == own::UPDATED));
    let mut take = |flag: &str| {
        let i = args.iter().position(|a| a == flag)?;
        args.remove(i);
        (i < args.len()).then(|| PathBuf::from(args.remove(i)))
    };
    // Full paths, because Defender looks from a folder of its own.
    let full = |p: PathBuf| std::path::absolute(&p).unwrap_or(p);
    let program = take("--runner").map(full);
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("data")));
    let home = take("--home").map(full).or(beside).expect("a folder to work in");
    #[cfg(debug_assertions)]
    let shot = take("--shot").zip(take("--to"));
    if !args.is_empty() {
        // A window program has no console of its own, so its words go to the one it was started from.
        #[cfg(not(debug_assertions))]
        unsafe {
            AttachConsole(u32::MAX);
        }
        // Answered without the data folder, which the version being replaced still holds.
        if args == ["version"] {
            return println!("{}", own::VERSION);
        }
        if let Err(e) = cli::run(home, program, &args) {
            println!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let fail = |e: String| {
        rfd::MessageDialog::new().set_title("Mangrove").set_description(e).set_level(rfd::MessageLevel::Error).show();
        std::process::exit(1);
    };
    // Opened inside its zip, Windows runs a copy in the temporary folder and later deletes its data.
    if home.starts_with(std::env::temp_dir()) && !cfg!(debug_assertions) {
        return fail("Unpack Mangrove first, into a folder of your own. Opened inside a zip it would forget everything.".into());
    }
    let start = Instant::now();
    let mut core = loop {
        match core::Core::open(home.clone()) {
            Ok(c) => break c,
            Err(_) if updated && start.elapsed() < Duration::from_secs(10) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return fail(e),
        }
    };
    own::tidy(&home);
    if let Some(p) = program {
        core.st.choose(runner::find(&runner::kinds(&net::Net::new(home.join("cache"))).unwrap_or_default(), &p));
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")).unwrap_or_default();
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1240.0, 800.0]).with_min_inner_size(app::LEAST).with_title("Mangrove").with_icon(icon),
        centered: true,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    // Pictures are taken beside the screen and without the keyboard, so that they disturb nobody.
    #[cfg(debug_assertions)]
    if shot.is_some() {
        options.centered = false;
        options.viewport = options.viewport.with_active(false).with_taskbar(false).with_position([-9000.0, 0.0]);
    }
    let start = move |cc: &eframe::CreationContext<'_>| {
        #[allow(unused_mut)]
        let mut a = app::App::new(&cc.egui_ctx, core);
        if updated {
            a.note = Some((format!("Mangrove is {} now.", own::VERSION), false));
        }
        #[cfg(debug_assertions)]
        {
            a.shot = shot.map(|(w, f)| (w.to_string_lossy().into_owned(), f, 90));
        }
        Ok(Box::new(a) as Box<dyn eframe::App>)
    };
    if let Err(e) = eframe::run_native("Mangrove", options, Box::new(start)) {
        fail(format!("The window could not open: {e}"));
    }
    if own::RESTART.load(Relaxed)
        && let Ok(exe) = std::env::current_exe()
        && let Err(e) = std::process::Command::new(exe).args(given).arg(own::UPDATED).spawn()
    {
        fail(format!("Mangrove is updated but could not start again. Open it yourself. {e}"));
    }
}
