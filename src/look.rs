//! Colours, type and the hand-drawn parts: the sunset rail, the slanted cover panels, pills and switches.
//! The pictures come from `art/make.py`.

use eframe::egui::{
    self, Color32, Context, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Galley, Mesh, Painter, Pos2, Rect, Response, RichText, Role, Sense, Shape, Stroke, StrokeKind, TextStyle, TextureHandle, TextureId, TextureOptions, Ui, WidgetInfo, epaint::Vertex,
    pos2, text::LayoutJob, vec2,
};
use egui::accesskit::Action;
use std::{f32::consts::TAU, sync::Arc};

#[derive(Clone, Copy)]
pub struct Pal {
    pub day: bool,
    pub wall: Color32,
    pub raised: Color32,
    pub line: Color32,
    /// The border of what can be pressed or typed in.
    pub edge: Color32,
    pub ink: Color32,
    pub soft: Color32,
    /// The pink of the main buttons, always with plum text.
    pub pill: Color32,
    /// Pink that reads as text or as a thin line on the wall.
    pub hot: Color32,
    pub aqua: Color32,
    pub warn: Color32,
}

const fn c(x: u32) -> Color32 {
    Color32::from_rgb((x >> 16) as u8, (x >> 8) as u8, x as u8)
}
pub const PLUM: Color32 = c(0x1D002E);
const SUNSET: [Color32; 6] = [c(0x4C5FCA), c(0x813DBB), c(0xCC46A0), c(0xF76685), c(0xFF885F), c(0xFFA948)];

pub fn pal(day: bool) -> Pal {
    if day {
        Pal { day, wall: c(0xFCEBEA), raised: c(0xFFF8F5), line: c(0xE7C4D1), edge: c(0x9A6F98), ink: PLUM, soft: c(0x684879), pill: c(0xFF9FC1), hot: c(0xB5257A), aqua: c(0x8FDDE2), warn: c(0xB3263F) }
    } else {
        Pal { day, wall: c(0x0C0D1B), raised: c(0x1F1F38), line: c(0x3D3A66), edge: c(0x8A83C4), ink: c(0xFFF6F2), soft: c(0xCCC2F5), pill: c(0xFFC7D6), hot: c(0xFF7DB0), aqua: c(0x7FE0E8), warn: c(0xFF8F86) }
    }
}

pub fn deco(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("deco".into()))
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}
pub fn body(size: f32) -> FontId {
    FontId::proportional(size)
}
/// Wide capitals for page titles only.
pub fn title(text: &str, size: f32) -> RichText {
    RichText::new(text.to_uppercase()).font(deco(size)).extra_letter_spacing(size * 0.13)
}

/// The fonts come from Windows, so the program carries none.
pub fn fonts(ctx: &Context) {
    let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into())).join("Fonts");
    let mut f = FontDefinitions { font_data: Default::default(), families: Default::default() };
    let mut add = |family: FontFamily, files: &[&str]| {
        let mut names = vec![];
        for file in files {
            if let Ok(b) = std::fs::read(dir.join(file)) {
                let mut d = FontData::from_owned(b);
                if *file == "ReemKufi.ttf" {
                    d.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", 700.0)]);
                }
                f.font_data.insert(file.to_string(), Arc::new(d));
                names.push(file.to_string());
            }
        }
        f.families.insert(family, names);
    };
    add(FontFamily::Proportional, &["segoeui.ttf", "arial.ttf"]);
    add(FontFamily::Monospace, &["segoeui.ttf", "arial.ttf"]);
    add(FontFamily::Name("bold".into()), &["seguisb.ttf", "segoeui.ttf", "arial.ttf"]);
    // Reem Kufi comes with LibreOffice, Century Gothic with Office. Bahnschrift is part of Windows.
    add(FontFamily::Name("deco".into()), &["ReemKufi.ttf", "GOTHICB.TTF", "GOTHIC.TTF", "bahnschrift.ttf", "arial.ttf"]);
    ctx.set_fonts(f);
}

pub fn style(ctx: &Context, p: Pal) {
    ctx.set_theme(if p.day { egui::Theme::Light } else { egui::Theme::Dark });
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Body, body(14.5)),
            (TextStyle::Button, body(14.5)),
            (TextStyle::Small, body(12.5)),
            (TextStyle::Monospace, body(13.0)),
            (TextStyle::Heading, deco(23.0)),
        ]
        .into();
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(14.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        // Where a page goes on below, its last lines fade instead of being cut through.
        s.spacing.scroll.fade = egui::style::ScrollFadeStyle { strength: 1.0, size: 26.0 };
        s.spacing.window_margin = egui::Margin::same(24);
        s.spacing.menu_margin = egui::Margin::same(18);
        let v = &mut s.visuals;
        v.override_text_color = Some(p.ink);
        v.weak_text_color = Some(p.soft);
        v.panel_fill = p.wall;
        v.window_fill = p.raised;
        v.extreme_bg_color = if p.day { Color32::WHITE } else { c(0x15162A) };
        v.window_stroke = Stroke::new(1.0, p.line);
        v.window_corner_radius = CornerRadius::same(20);
        v.menu_corner_radius = CornerRadius::same(16);
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        v.hyperlink_color = p.hot;
        v.selection.bg_fill = p.hot.gamma_multiply(0.4);
        v.selection.stroke = Stroke::new(2.0, p.hot);
        let w = &mut v.widgets;
        for (x, fill, edge) in [(&mut w.noninteractive, p.raised, p.line), (&mut w.inactive, p.raised, p.edge), (&mut w.hovered, p.raised, p.hot), (&mut w.active, p.line, p.hot), (&mut w.open, p.raised, p.hot)] {
            x.bg_fill = fill;
            x.weak_bg_fill = fill;
            x.bg_stroke = Stroke::new(1.0, edge);
            x.fg_stroke = Stroke::new(1.5, p.ink);
            x.corner_radius = CornerRadius::same(15);
            x.expansion = 0.0;
        }
    });
}

/// White or plum, whichever reads better on `on`.
pub fn over(on: Color32) -> Color32 {
    let l = 0.299 * on.r() as f32 + 0.587 * on.g() as f32 + 0.114 * on.b() as f32;
    if l > 125.0 { PLUM } else { Color32::WHITE }
}

fn focus_ring(ui: &Ui, r: &Response, p: Pal) {
    if r.has_focus() {
        ui.painter().rect_stroke(r.rect.expand(3.0), 255, Stroke::new(2.0, p.hot), StrokeKind::Outside);
    }
}

/// The filled pill for the one main action of a place.
pub fn button(ui: &mut Ui, text: &str, fill: Color32, p: Pal, enabled: bool) -> Response {
    let g = ui.painter().layout_no_wrap(text.into(), bold(14.5), Color32::PLACEHOLDER);
    let (rect, r) = ui.allocate_exact_size(g.size() + vec2(36.0, 15.0), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    if enabled {
        let blur = if r.hovered() { 26 } else { 16 };
        ui.painter().add(egui::Shadow { offset: [0, 2], blur, spread: 0, color: fill.gamma_multiply(0.3) }.as_shape(rect, 255));
    }
    let fill = if !enabled { p.line } else if r.is_pointer_button_down_on() { fill.lerp_to_gamma(PLUM, 0.2) } else if r.hovered() { fill.lerp_to_gamma(Color32::WHITE, 0.3) } else { fill };
    ui.painter().rect_filled(rect, 255, fill);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, if enabled { over(fill) } else { p.soft });
    focus_ring(ui, &r, p);
    if enabled { r.on_hover_cursor(CursorIcon::PointingHand) } else { r }
}

/// A filter that is on or off. `n` is how many mods it holds; those come in long rows, so they are smaller.
pub fn chip(ui: &mut Ui, text: &str, n: Option<usize>, on: bool, p: Pal) -> Response {
    let ink = if on { over(p.pill) } else { p.ink };
    let (size, pad, high) = if n.is_some() { (13.0, 10.0, 26.0) } else { (14.0, 13.0, 30.0) };
    let [thin, thick] = [body(size), bold(size)].map(|f| ui.painter().layout_no_wrap(text.into(), f, ink));
    // Room for both, so that the chips beside it stay where they are when it is switched.
    let room = thin.size().x.max(thick.size().x);
    let g = if on { thick } else { thin };
    let count = ui.painter().layout_no_wrap(n.map_or(String::new(), |n| n.to_string()), body(11.5), if on { ink } else { p.soft });
    let more = if n.is_some() { count.size().x + 5.0 } else { 0.0 };
    let (rect, r) = ui.allocate_exact_size(vec2(room + more + 2.0 * pad, high), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, n.map_or(text.into(), |n| format!("{text}, {n} {}", if n == 1 { "mod" } else { "mods" }))));
    ui.painter().rect_filled(rect, 255, if on { p.pill } else { p.raised });
    ui.painter().rect_stroke(rect, 255, Stroke::new(1.0, if r.hovered() { p.hot } else if on { p.pill } else { p.line }), StrokeKind::Inside);
    let y = |g: &Galley| rect.center().y - g.size().y / 2.0;
    let (a, b) = (pos2(rect.left() + pad + (room - g.size().x) / 2.0, y(&g)), pos2(rect.right() - pad - count.size().x, y(&count)));
    ui.painter().galley(a, g, ink);
    ui.painter().galley(b, count, ink);
    focus_ring(ui, &r, p);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// Something to do, as opposed to a filter: a pink border and a small picture. Without `words` only the picture shows.
pub fn act(ui: &mut Ui, g: Glyph, text: &str, words: bool, enabled: bool, p: Pal) -> Response {
    let ink = if enabled { p.ink } else { p.soft };
    let t = ui.painter().layout_no_wrap(if words { text.into() } else { String::new() }, body(14.0), ink);
    let (rect, r) = ui.allocate_exact_size(vec2(if words { t.size().x + 44.0 } else { 34.0 }, 30.0), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    ui.painter().rect_filled(rect, 255, if r.is_pointer_button_down_on() { p.line } else { p.raised });
    ui.painter().rect_stroke(rect, 255, Stroke::new(if r.hovered() && enabled { 2.0 } else { 1.5 }, if enabled { p.hot } else { p.line }), StrokeKind::Inside);
    glyph(ui.painter(), if words { rect.left_center() + vec2(19.0, 0.0) } else { rect.center() }, g, if enabled { p.hot } else { p.soft });
    ui.painter().galley(pos2(rect.left() + 32.0, rect.center().y - t.size().y / 2.0), t, ink);
    focus_ring(ui, &r, p);
    let r = if words { r } else { r.on_hover_text(text) };
    if enabled { r.on_hover_cursor(CursorIcon::PointingHand) } else { r }
}

/// Two ways to see the same thing. Gives the one that was pressed.
pub fn either(ui: &mut Ui, ways: [(Glyph, &str, &str); 2], on: usize, p: Pal) -> Option<usize> {
    let (all, _) = ui.allocate_exact_size(vec2(72.0, 30.0), Sense::hover());
    ui.painter().rect(all, 255, p.raised, Stroke::new(1.0, p.edge), StrokeKind::Inside);
    let mut hit = None;
    for (n, (g, name, tip)) in ways.into_iter().enumerate() {
        let rect = Rect::from_min_size(all.min + vec2(36.0 * n as f32, 0.0), vec2(36.0, 30.0));
        let r = ui.interact(rect, ui.scope_id().with(name), Sense::click());
        r.widget_info(|| WidgetInfo::selected(Role::Button, true, n == on, name));
        if n == on {
            ui.painter().rect_filled(rect.shrink(3.0), 255, p.pill);
        }
        glyph(ui.painter(), rect.center(), g, if n == on { PLUM } else if r.hovered() { p.hot } else { p.ink });
        focus_ring(ui, &r, p);
        if r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked() {
            hit = Some(n);
        }
    }
    hit
}

/// The biggest button there is. It keeps its place and size while it cannot be pressed.
pub fn play(ui: &mut Ui, text: &str, enabled: bool, p: Pal) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width().min(168.0), 44.0), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    let fill = if !enabled { p.pill.lerp_to_gamma(PLUM, 0.55) } else if r.is_pointer_button_down_on() { p.pill.lerp_to_gamma(PLUM, 0.2) } else if r.hovered() { Color32::WHITE } else { p.pill };
    if enabled {
        ui.painter().add(egui::Shadow { offset: [0, 3], blur: if r.hovered() { 30 } else { 18 }, spread: 0, color: PLUM.gamma_multiply(0.45) }.as_shape(rect, 255));
    }
    ui.painter().rect_filled(rect, 255, fill);
    let ink = over(fill);
    let sign = enabled && text == "Play";
    let g = line(ui.painter(), text, bold(if sign { 18.0 } else { 14.5 }), ink, rect.width() - 14.0);
    debug_assert!(!g.elided, "no room for {text:?}");
    let left = rect.center().x - (g.size().x + if sign { 21.0 } else { 0.0 }) / 2.0;
    if sign {
        glyph(ui.painter(), pos2(left + 6.0, rect.center().y), Glyph::Play, ink);
    }
    ui.painter().galley(pos2(left + if sign { 21.0 } else { 0.0 }, rect.center().y - g.size().y / 2.0), g, ink);
    focus_ring(ui, &r, p);
    if enabled { r.on_hover_cursor(CursorIcon::PointingHand) } else { r }
}

/// A part of a page with its own heading.
pub fn section<R>(ui: &mut Ui, name: &str, p: Pal, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = egui::Frame::new().fill(p.raised).corner_radius(14).inner_margin(egui::Margin::symmetric(18, 15)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(name).font(bold(16.0)));
        ui.add_space(2.0);
        add(ui)
    });
    ui.add_space(14.0);
    r.inner
}

/// A small picture and words: a check that passed, a warning, or a place where nothing is yet.
pub fn mark(ui: &mut Ui, g: Glyph, color: Color32, text: impl Into<egui::WidgetText>) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(16.0, 19.0), Sense::hover());
        glyph(ui.painter(), rect.center(), g, color);
        ui.add(egui::Label::new(text).wrap());
    });
}

/// Keys as they look on a keyboard.
pub fn keys(ui: &mut Ui, all: &[String], p: Pal) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.label("Keys:");
        for k in all {
            let g = ui.painter().layout_no_wrap(k.clone(), bold(12.5), p.ink);
            let (rect, r) = ui.allocate_exact_size(vec2((g.size().x + 14.0).max(24.0), 23.0), Sense::hover());
            r.widget_info(|| WidgetInfo::labeled(Role::Label, true, k));
            ui.painter().rect_filled(rect, 5, p.edge);
            let top = Rect::from_min_max(rect.min + vec2(1.0, 1.0), rect.max - vec2(1.0, 3.5));
            ui.painter().rect_filled(top, 4, ui.visuals().extreme_bg_color);
            ui.painter().galley(top.center() - g.size() / 2.0, g, p.ink);
        }
    });
}

/// On and off. `None` is a state that cannot be switched, and shows as on.
pub fn switch(ui: &mut Ui, on: Option<bool>, enabled: bool, name: &str, p: Pal) -> Response {
    slide(ui, if on == Some(false) { 0.0 } else { 1.0 }, enabled && on.is_some(), name, p)
}

/// The switch itself. `to` is 0 for off and 1 for on. In between, some of what it stands for is on.
pub fn slide(ui: &mut Ui, to: f32, can: bool, name: &str, p: Pal) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(44.0, 24.0), if can { Sense::click() } else { Sense::hover() });
    r.widget_info(|| WidgetInfo::selected(Role::Switch, can, to == 1.0, name));
    let t = ui.ctx().animate_value_with_time(r.id, to, 0.14);
    // By day an off switch is an empty outline, or it would look as strong as one that is on.
    let (off, knob) = if p.day { (c(0xFFF6F4), p.edge) } else { (c(0x34315A), Color32::WHITE) };
    let full = if can || to == 0.0 { p.pill } else { p.pill.lerp_to_gamma(p.line, 0.35) };
    ui.painter().rect_filled(rect, 255, off.lerp_to_gamma(full, t));
    ui.painter().rect_stroke(rect, 255, Stroke::new(1.5, if r.hovered() && can { if p.day { p.hot } else { Color32::WHITE } } else if to == 0.0 { p.edge } else { PLUM }), StrokeKind::Outside);
    let at = pos2(egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t), rect.center().y);
    ui.painter().circle_filled(at, 8.5, knob.lerp_to_gamma(PLUM, t));
    focus_ring(ui, &r, p);
    if can { r.on_hover_cursor(CursorIcon::PointingHand) } else { r }
}

/// A search field. Its hint is painted only, so screen readers get it as the name.
pub fn search(ui: &mut Ui, text: &mut String, hint: &str, width: f32, p: Pal) -> Response {
    let r = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(width - 42.0).margin(egui::Margin { left: 14, right: 28, top: 7, bottom: 7 }));
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(hint));
    if !text.is_empty() {
        let at = r.rect.right_center() - vec2(16.0, 0.0);
        let x = ui.interact(Rect::from_center_size(at, vec2(26.0, 26.0)), r.id.with("clear"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        x.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Clear"));
        glyph(ui.painter(), at, Glyph::Cross, if x.hovered() { p.hot } else { p.soft });
        focus_ring(ui, &x, p);
        if x.clicked() {
            text.clear();
            r.request_focus();
        }
    }
    r
}

/// A list to choose from. `name` says what it is for, `now` is the choice it shows.
pub fn pick(ui: &mut Ui, name: &str, width: f32, now: &str, add: impl FnOnce(&mut Ui)) {
    let was = egui::ComboBox::is_open(ui.ctx(), ui.make_persistent_id(egui::IdSalt::new(name)));
    let r = egui::ComboBox::from_id_salt(name).width(width).height(400.0).selected_text(now).show_ui(ui, add).response.on_hover_text(name);
    // Screen readers and voice control open a list with an order of their own, which egui does not know.
    let open = egui::ComboBox::is_open(ui.ctx(), r.id);
    ui.ctx().accesskit_node_builder(r.id, |n| {
        n.set_expanded(open);
        n.add_action(Action::Expand);
        n.add_action(Action::Collapse);
    });
    if ui.input(|i| [Action::Expand, Action::Collapse].iter().any(|a| i.has_accesskit_action_request(r.id, *a))) {
        egui::Popup::toggle_id(ui.ctx(), egui::Popup::default_response_id(&r));
    }
    // Whoever chose with the keyboard goes on from here, not from the top of the window.
    if was && !open && !ui.input(|i| i.pointer.any_click()) {
        r.request_focus();
    }
}

/// One entry of a list. Choosing it closes the list, which egui by itself does for the mouse only.
pub fn choice(ui: &mut Ui, on: bool, text: &str) -> Response {
    let r = ui.selectable_label(on, text);
    if r.clicked() {
        ui.close();
    }
    r
}

/// A switch with its words. True when it was changed.
pub fn setting(ui: &mut Ui, value: &mut bool, text: &str, p: Pal) -> bool {
    let hit = ui.horizontal(|ui| {
        let a = switch(ui, Some(*value), true, text, p).clicked();
        let b = ui.add(egui::Label::new(text).wrap().selectable(false).sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand).clicked();
        a || b
    });
    *value ^= hit.inner;
    hit.inner
}

/// One line of text, cut off with an ellipsis at `width`.
pub fn line(p: &Painter, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut j = LayoutJob::simple_singleline(text.into(), font, color);
    j.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
    p.layout_job(j)
}

/// Words on up to `rows` lines, cut off with an ellipsis after that.
pub fn lines(p: &Painter, text: &str, font: FontId, color: Color32, width: f32, rows: usize) -> Arc<Galley> {
    let mut j = LayoutJob::simple(text.into(), font, color, width.max(10.0));
    j.wrap.max_rows = rows;
    p.layout_job(j)
}

/// Corners clockwise from the top left.
pub type Quad = [Pos2; 4];

pub fn quad(r: Rect) -> Quad {
    [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

/// A picture that fills `q`, cropped around its middle. `shape` is its width divided by its height.
pub fn picture(p: &Painter, q: Quad, tex: TextureId, shape: f32, tint: Color32) {
    let b = Rect::from_points(&q);
    let k = b.width() / b.height() / shape;
    let crop = Rect::from_center_size(pos2(0.5, 0.5), if k > 1.0 { vec2(1.0, 1.0 / k) } else { vec2(k, 1.0) });
    let mut m = Mesh::with_texture(tex);
    m.vertices = q.map(|v| Vertex { pos: v, uv: crop.min + (v - b.min) / b.size() * crop.size(), color: tint }).to_vec();
    m.indices = vec![0, 1, 2, 0, 2, 3];
    p.add(m);
}

/// Darkens the lower part of `q`, so that words `high` points high read on any picture.
pub fn fade(p: &Painter, q: Quad, high: f32) {
    let mut m = Mesh::default();
    // The words take the same room on a low panel as on a high one.
    let text = (1.0 - high / (q[3].y - q[0].y)).clamp(0.33, 0.72);
    for (i, (at, dark)) in [(text - 0.32, 0.0), (text, 0.8), (1.0, 0.97)].into_iter().enumerate() {
        m.colored_vertex(q[0].lerp(q[3], at), PLUM.gamma_multiply(dark));
        m.colored_vertex(q[1].lerp(q[2], at), PLUM.gamma_multiply(dark));
        if i > 0 {
            let n = i as u32 * 2;
            m.indices.extend([n - 2, n - 1, n + 1, n - 2, n + 1, n]);
        }
    }
    p.add(m);
}

/// A picture in the colours of the sunset: its dark parts plum, its light parts warm, a little of its own colour kept.
pub fn poster(img: egui::ColorImage) -> egui::ColorImage {
    const RAMP: [Color32; 5] = [c(0x2A0A45), c(0x7A35AE), c(0xD84C9C), c(0xFF8A6B), c(0xFFE9C4)];
    let light = |p: &Color32| (p.r() as usize * 77 + p.g() as usize * 150 + p.b() as usize * 29) >> 8;
    let mut count = [0usize; 256];
    img.pixels().iter().for_each(|p| count[light(p)] += 1);
    // Stretched between the darkest and the lightest three percent, because most screenshots are dark.
    let part = img.pixels().len() * 3 / 100;
    let passes = || {
        let mut sum = 0;
        move |i: &usize| {
            sum += count[*i];
            sum > part
        }
    };
    let (low, high) = ((0..256).find(passes()).unwrap_or(0) as f32, (0..256).rev().find(passes()).unwrap_or(255) as f32);
    let paint = |p: &Color32| {
        let t = ((light(p) as f32 - low) / (high - low).max(40.0)).clamp(0.0, 1.0) * 4.0;
        let n = (t as usize).min(3);
        RAMP[n].lerp_to_gamma(RAMP[n + 1], t - n as f32).lerp_to_gamma(*p, 0.07)
    };
    egui::ColorImage::new(img.resolution(), img.pixels().iter().map(paint).collect())
}

pub fn outline(p: &Painter, q: Quad, s: Stroke) {
    p.add(Shape::closed_line(q.to_vec(), s));
}

/// One row of the cover: `k` panels with slanted cuts between them, as on a game box.
pub fn cut(board: Rect, row: usize, rows: usize, k: usize) -> Vec<Quad> {
    const GUTTER: f32 = 4.0;
    let edge = |n: usize, x: f32| {
        let tilt = if n == 0 || n == rows { 0.0 } else if n % 2 == 1 { 7.0 } else { -7.0 };
        board.top() + board.height() * n as f32 / rows as f32 + tilt * ((x - board.left()) / board.width() * 2.0 - 1.0)
    };
    let weight = |i: usize| [1.0, 1.28, 0.94][(i + row) % 3];
    let sum: f32 = (0..k).map(weight).sum();
    let side = |i: usize, low: bool| {
        let x = board.left() + board.width() * (0..i).map(weight).sum::<f32>() / sum;
        let lean = if i == 0 || i == k { 0.0 } else if (i + row) % 2 == 0 { 11.0 } else { -11.0 };
        if low { x - lean } else { x + lean }
    };
    let corner = |i: usize, low: bool, gap: f32| {
        let x = side(i, low) + gap;
        pos2(x, edge(row + low as usize, x) + if low { -GUTTER } else { GUTTER })
    };
    (0..k).map(|i| [corner(i, false, GUTTER), corner(i + 1, false, -GUTTER), corner(i + 1, true, -GUTTER), corner(i, true, GUTTER)]).collect()
}

/// The sunset beside every page. The sky stretches with the window, the scene below keeps its shape.
pub fn rail(p: &Painter, r: Rect, tex: &TextureHandle, slant: f32) {
    const SKY: f32 = 0.4;
    let [w, h] = tex.resolution();
    let scene = r.width() * h as f32 / w as f32 * (1.0 - SKY);
    let split = (r.bottom() - scene).max(r.top());
    let mut m = Mesh::with_texture(tex.id());
    for (y, v) in [(r.top(), 0.0), (split, SKY), (r.bottom(), 1.0)] {
        let u = 1.0 - slant / r.width() * (y - r.top()) / r.height();
        for u in [0.0, u] {
            m.vertices.push(Vertex { pos: pos2(r.left() + r.width() * u, y), uv: pos2(u, v), color: Color32::WHITE });
        }
    }
    m.indices = vec![0, 1, 3, 0, 3, 2, 2, 3, 5, 2, 5, 4];
    p.add(m);
}

/// A soft shade between two heights, so white words stay readable where the sky is pink.
/// `edge` gives the right border at a height.
pub fn shade(p: &Painter, left: f32, top: f32, bottom: f32, edge: impl Fn(f32) -> f32) {
    let mut m = Mesh::default();
    let dark = PLUM.gamma_multiply(0.42);
    for (i, (y, color)) in [(top - 26.0, Color32::TRANSPARENT), (top + 6.0, dark), (bottom - 6.0, dark), (bottom + 50.0, Color32::TRANSPARENT)].into_iter().enumerate() {
        m.colored_vertex(pos2(left, y), color);
        m.colored_vertex(pos2(edge(y), y), color);
        if i > 0 {
            let n = 2 * i as u32;
            m.add_triangle(n - 2, n - 1, n);
            m.add_triangle(n - 1, n + 1, n);
        }
    }
    p.add(m);
}

/// The full sunset as a thin strip, for the moments when something happens.
pub fn sunset(p: &Painter, r: Rect) {
    let mut m = Mesh::default();
    for (i, color) in SUNSET.into_iter().enumerate() {
        let x = r.left() + r.width() * i as f32 / 5.0;
        m.colored_vertex(pos2(x, r.top()), color);
        m.colored_vertex(pos2(x, r.bottom()), color);
        if i > 0 {
            let n = i as u32 * 2;
            m.indices.extend([n - 2, n, n + 1, n - 2, n + 1, n - 1]);
        }
    }
    p.add(m);
}

/// The four menu icons, about 20 points wide.
pub fn icon(p: &Painter, at: Pos2, which: usize, color: Color32) {
    let s = Stroke::new(2.2, color);
    let arc = |r: f32, from: f32, to: f32| (0..=20).map(|i| at + r * egui::Vec2::angled(TAU * (from + (to - from) * i as f32 / 20.0))).collect::<Vec<_>>();
    match which {
        // Cover panels
        0 => {
            let a = |x: f32, y: f32| at + vec2(x, y);
            for q in [[a(-9.0, -9.0), a(2.0, -9.0), a(-1.0, 0.0), a(-9.0, 1.5)], [a(5.0, -9.0), a(9.0, -9.0), a(9.0, -1.5), a(2.5, -0.5)], [a(-9.0, 4.5), a(-2.5, 3.2), a(-4.5, 9.0), a(-9.0, 9.0)], [a(0.8, 2.6), a(9.0, 1.4), a(9.0, 9.0), a(-1.4, 9.0)]] {
                p.add(Shape::convex_polygon(q.to_vec(), color, Stroke::NONE));
            }
        }
        // Magnifier
        1 => {
            p.circle_stroke(at - vec2(2.0, 2.0), 6.5, s);
            p.line_segment([at + vec2(3.0, 3.0), at + vec2(8.5, 8.5)], Stroke::new(3.2, color));
        }
        // Arrow back
        2 => {
            let a = arc(7.5, -0.42, 0.36);
            let tip = a[0];
            p.add(Shape::line(a, s));
            p.add(Shape::convex_polygon(vec![tip + vec2(-3.5, -5.5), tip + vec2(-3.0, 4.5), tip + vec2(5.0, 0.5)], color, Stroke::NONE));
        }
        // Folder
        4 => {
            let a = |x: f32, y: f32| at + vec2(x, y);
            p.add(Shape::closed_line(vec![a(-9.0, -6.5), a(-2.5, -6.5), a(0.0, -3.5), a(9.0, -3.5), a(9.0, 7.0), a(-9.0, 7.0)], s));
        }
        // Sliders
        _ => {
            for (y, x) in [(-6.5, 3.5), (0.0, -4.0), (6.5, 1.5)] {
                p.line_segment([at + vec2(-9.0, y), at + vec2(9.0, y)], s);
                p.circle_filled(at + vec2(x, y), 3.6, color);
            }
        }
    }
}

/// The small pictures in buttons and beside words, about 14 points wide.
#[derive(Clone, Copy, PartialEq)]
pub enum Glyph {
    Check,
    Cross,
    Warn,
    Refresh,
    Plus,
    Play,
    Cover,
    Rows,
    Copy,
    Back,
    Dash,
}

pub fn glyph(p: &Painter, at: Pos2, g: Glyph, color: Color32) {
    let s = Stroke::new(1.8, color);
    let a = |x: f32, y: f32| at + vec2(x, y);
    let path = |v: Vec<Pos2>| p.add(Shape::line(v, s));
    match g {
        Glyph::Check => drop(p.add(Shape::line(vec![a(-5.5, 0.5), a(-1.5, 4.5), a(6.0, -4.5)], Stroke::new(2.4, color)))),
        Glyph::Cross => [[a(-4.0, -4.0), a(4.0, 4.0)], [a(-4.0, 4.0), a(4.0, -4.0)]].into_iter().for_each(|l| { p.line_segment(l, s); }),
        Glyph::Warn => {
            p.add(Shape::convex_polygon(vec![a(0.0, -6.5), a(7.5, 6.5), a(-7.5, 6.5)], color, Stroke::new(1.5, color)));
            let ink = over(color);
            p.line_segment([a(0.0, -2.2), a(0.0, 2.2)], Stroke::new(1.8, ink));
            p.circle_filled(a(0.0, 4.7), 1.1, ink);
        }
        Glyph::Refresh => {
            let v: Vec<_> = (0..=18).map(|i| at + 5.6 * egui::Vec2::angled(TAU * (0.02 + 0.8 * i as f32 / 18.0))).collect();
            let tip = v[18];
            path(v);
            p.add(Shape::convex_polygon(vec![tip + vec2(-3.2, -3.4), tip + vec2(3.8, -1.4), tip + vec2(-1.4, 3.6)], color, Stroke::NONE));
        }
        Glyph::Plus => [[a(-5.5, 0.0), a(5.5, 0.0)], [a(0.0, -5.5), a(0.0, 5.5)]].into_iter().for_each(|l| { p.line_segment(l, Stroke::new(2.0, color)); }),
        Glyph::Play => drop(p.add(Shape::convex_polygon(vec![a(-5.5, -7.5), a(7.5, 0.0), a(-5.5, 7.5)], color, Stroke::new(1.0, color)))),
        Glyph::Cover => {
            for q in [[a(-7.0, -6.0), a(0.5, -6.0), a(-1.5, 6.0), a(-7.0, 6.0)], [a(3.2, -6.0), a(7.0, -6.0), a(7.0, 6.0), a(1.2, 6.0)]] {
                p.add(Shape::convex_polygon(q.to_vec(), color, Stroke::NONE));
            }
        }
        Glyph::Rows => [-5.0, 0.0, 5.0].into_iter().for_each(|y| { p.line_segment([a(-7.0, y), a(7.0, y)], Stroke::new(2.2, color)); }),
        Glyph::Copy => {
            p.rect_stroke(Rect::from_min_max(a(-6.0, -6.0), a(2.5, 2.5)), 2, s, StrokeKind::Middle);
            path(vec![a(5.5, -2.0), a(5.5, 5.5), a(-2.0, 5.5)]);
        }
        Glyph::Back => {
            path(vec![a(-5.0, -3.0), a(2.5, -3.0), a(5.5, 0.0), a(5.5, 2.0), a(2.5, 5.0), a(-3.0, 5.0)]);
            p.add(Shape::convex_polygon(vec![a(-7.0, -3.0), a(-2.0, -7.0), a(-2.0, 1.0)], color, Stroke::NONE));
        }
        Glyph::Dash => drop(p.line_segment([a(-4.0, 0.0), a(4.0, 0.0)], s)),
    }
}

/// A small label in a picture's corner.
/// Gives where the next one can begin.
pub fn tag(p: &Painter, corner: Pos2, text: &str, fill: Color32) -> Pos2 {
    let g = p.layout_no_wrap(text.into(), bold(12.0), over(fill));
    let r = Rect::from_min_size(corner, g.size() + vec2(18.0, 6.0));
    p.rect_filled(r, 255, fill);
    p.galley(r.min + vec2(9.0, 3.0), g, over(fill));
    r.right_top() + vec2(5.0, 0.0)
}

const ART: [(&str, &[u8]); 12] = [
    ("Gameplay", include_bytes!("../art/gameplay.webp")),
    ("Vehicles", include_bytes!("../art/vehicles.webp")),
    ("Characters", include_bytes!("../art/characters.webp")),
    ("Menus", include_bytes!("../art/menus.webp")),
    ("Camera", include_bytes!("../art/camera.webp")),
    ("Graphics", include_bytes!("../art/graphics.webp")),
    ("Audio", include_bytes!("../art/audio.webp")),
    ("Fixes", include_bytes!("../art/fixes.webp")),
    ("Loaders", include_bytes!("../art/loaders.webp")),
    ("Tools", include_bytes!("../art/tools.webp")),
    ("rail", include_bytes!("../art/rail.webp")),
    ("logo", include_bytes!("../art/logo.webp")),
];

/// One of our own pictures: a scene for each kind of mod, the rail or the logo. Unknown names get the beach.
pub fn art(ctx: &Context, name: &str) -> TextureHandle {
    let (name, b) = ART.iter().find(|a| a.0 == name).unwrap_or(&ART[0]);
    let i = image::load_from_memory(b).expect("a picture we packed").to_rgba8();
    let size = [i.width() as usize, i.height() as usize];
    ctx.load_texture(*name, egui::ColorImage::from_rgba_unmultiplied(size, &i), TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG's contrast between two colours.
    fn ratio(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| {
            let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            });
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn everything_can_be_read() {
        let mut bad = vec![];
        for day in [false, true] {
            let p = pal(day);
            let (panel, night) = (Color32::from_rgb(0xDD, 0xD5, 0xFA), PLUM);
            for (what, a, b, least) in [
                ("text", p.ink, p.wall, 4.5),
                ("text on panels", p.ink, p.raised, 4.5),
                ("quiet text", p.soft, p.wall, 4.5),
                ("quiet text on panels", p.soft, p.raised, 4.5),
                ("warnings", p.warn, p.wall, 4.5),
                ("warnings on panels", p.warn, p.raised, 4.5),
                ("links", p.hot, p.wall, 4.5),
                ("links on panels", p.hot, p.raised, 4.5),
                ("main button", over(p.pill), p.pill, 4.5),
                ("status bar", over(p.line), p.line, 4.5),
                ("failure bar", over(p.warn), p.warn, 4.5),
                ("button that is off", p.soft, p.line, 3.0),
                ("installed tag", over(p.aqua), p.aqua, 4.5),
                ("words on the cover", panel, night, 4.5),
                ("borders", p.edge, p.wall, 3.0),
                ("borders on panels", p.edge, p.raised, 3.0),
                ("Play while the game runs", over(p.pill.lerp_to_gamma(PLUM, 0.55)), p.pill.lerp_to_gamma(PLUM, 0.55), 4.5),
                ("focus ring", p.hot, p.wall, 3.0),
                ("focus ring on panels", p.hot, p.raised, 3.0),
            ] {
                let r = ratio(a, b);
                if r < least {
                    bad.push(format!("{} {what}: {r:.2}, needs {least}", if day { "day" } else { "night" }));
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
}
