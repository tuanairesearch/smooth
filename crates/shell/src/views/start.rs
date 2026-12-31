//! Start and search are one panel: typing turns the first into the second.
use crate::state::*;
use crate::ui::*;
use smooth_core::applist::{self, Row};
use smooth_core::color::{rgb, Color};
use smooth_core::config::{AppsAs, SearchCfg, StartAt, StartSize};
use smooth_core::i18n::tr;
use smooth_core::start::{Pin, Target, Tile};
use smooth_core::{rect, Rect};
use std::hash::{DefaultHasher, Hash, Hasher};

const PAD: f32 = 18.0;
pub const TILE: f32 = 92.0;
const COLUMN: f32 = 604.0 / 6.0;
pub const ICON_SIZE: f32 = 40.0;
pub const FOLDER_RADIUS: f32 = 11.5;
/// The line above the list: what it is, and the way to the other one. It does not scroll.
const HEADER: f32 = 36.0;
const FOLDER_COLS: usize = 4;
pub const ROWS: usize = 7;
const ROW: f32 = 50.0;
/// The card next to the results: its picture, names and button, and a line for everything else that can be done.
const CARD: f32 = 198.0;
const LINE: f32 = 34.0;
/// Everything but what is between that line and the buttons at the bottom.
const FRAME: f32 = PAD + 48.0 + 6.0 + HEADER + 10.0 + FOOT + PAD;
const FOOT: f32 = 40.0;
/// What stands above the recent files, below the pins.
const HEADING: f32 = 34.0;
const FILE: f32 = 48.0;
/// All apps as a list: a letter, and an app or a folder.
const LETTER: f32 = 30.0;
const APP: f32 = 42.0;
const AZ: &str = "A–Z";

const MOST: usize = SearchCfg::ROWS_MAX as usize;

/// How many apps are next to each other, and how many rows of them there are at least and at most as long as nobody has
/// said how many.
fn shape(st: &State) -> (usize, usize, usize) {
    match st.cfg.search.start_size {
        StartSize::Small => (5, 2, 3),
        StartSize::Normal => (6, 3, 4),
        StartSize::Large => (8, 3, 5),
    }
}
/// How many pins are next to each other, in Start itself and in a folder.
pub fn cols(st: &State, folder: bool) -> usize {
    if folder {
        FOLDER_COLS
    } else {
        shape(st).0
    }
}
/// The apps on the page of all apps.
fn listed(st: &State) -> Vec<&smooth_platform::apps::App> {
    let s = &st.cfg.search;
    st.apps.iter().filter(|a| s.all_apps && !s.hidden.contains(&a.id)).collect()
}
/// Is there something to go back to from all apps?
pub fn apart(st: &State) -> bool {
    st.cfg.search.pinned || recent(st) > 0
}
/// Is it all apps that can be seen? They have a page of their own beside that of the pins.
pub fn all(st: &State) -> bool {
    (st.all_apps || !apart(st)) && !listed(st).is_empty()
}
/// The same as a list.
fn rows(st: &State) -> Vec<Row> {
    let apps: Vec<(&str, &str)> = listed(st).iter().map(|a| (a.name.as_str(), if st.cfg.search.folders { a.folder.as_str() } else { "" })).collect();
    applist::rows(&apps, &st.open_folders)
}
fn row_height(r: &Row) -> f32 {
    if matches!(r, Row::Letter(_)) {
        LETTER
    } else {
        APP
    }
}
/// The letters all apps begin with, and how far down each of them is.
pub fn letters(st: &State) -> Vec<(char, f32)> {
    let mut y = 0.0;
    match st.cfg.search.apps_as {
        AppsAs::Grid => applist::letters(listed(st).iter().map(|a| a.name.as_str())).into_iter().map(|(l, i)| (l, y + (i / cols(st, false)) as f32 * TILE)).collect(),
        AppsAs::List => {
            let mut out = vec![];
            for r in rows(st) {
                if let Row::Letter(l) = r {
                    out.push((l, y));
                }
                y += row_height(&r);
            }
            out
        }
    }
}
fn searching(st: &State) -> bool {
    !st.draft(Field::Search).trim().is_empty()
}

/// How many rows all of the pins need.
fn pin_rows(st: &State) -> usize {
    let count = st.cfg.bar.start_pins.as_ref().map_or_else(|| st.pins().len(), |p| p.0.len());
    count.div_ceil(cols(st, false)).max(1)
}
/// The height there is between the first line and the buttons at the bottom, on that screen.
fn room(st: &State, ctx: Ctx) -> f32 {
    ctx.h - margins(st) - FRAME
}
/// How many rows of recent files stand below the pins. On a low screen the pins go first.
fn file_rows(st: &State, ctx: Ctx) -> usize {
    let fit = (room(st, ctx) - TILE - HEADING) / FILE;
    recent(st).div_ceil(2).min(fit.max(0.0) as usize)
}
fn files_height(rows: usize) -> f32 {
    if rows == 0 {
        0.0
    } else {
        HEADING + rows as f32 * FILE
    }
}
/// How many rows of pins, or of all apps, can be seen: as many as somebody wants, or as there are. The others scroll.
pub fn shown_rows(st: &State, ctx: Ctx) -> usize {
    let (_, least, most) = shape(st);
    let want = match st.cfg.search.start_rows {
        0 if st.cfg.search.pinned => pin_rows(st).clamp(least, most),
        0 => most,
        n => n.into(),
    };
    want.min(most_rows(st, ctx))
}
/// How many fit on that screen, beside the recent files.
pub fn most_rows(st: &State, ctx: Ctx) -> usize {
    let files = if st.cfg.search.pinned { files_height(file_rows(st, ctx)) } else { 0.0 };
    (((room(st, ctx) - files) / TILE).max(1.0) as usize).min(MOST)
}
/// How many it has once it was pulled that much taller: it goes from one whole row to the next.
pub fn pulled(rows: usize, by: f32) -> usize {
    (rows as f32 + by / TILE).round().max(1.0) as usize
}
/// Can it be pulled taller? Without pins the first page has nothing that could need the room.
fn pulls(st: &State) -> bool {
    st.cfg.search.pinned || all(st)
}
fn list_height(st: &State) -> f32 {
    match st.cfg.search.apps_as {
        _ if !all(st) && st.cfg.search.pinned => pin_rows(st) as f32 * TILE,
        _ if !all(st) => recent(st).div_ceil(2) as f32 * FILE,
        AppsAs::Grid => listed(st).len().div_ceil(cols(st, false)) as f32 * TILE,
        AppsAs::List => rows(st).iter().map(row_height).sum::<f32>(),
    }
}
/// How much is between the first line and the buttons at the bottom. With pins both pages are the same size.
fn shown_height(st: &State, ctx: Ctx, all: bool) -> f32 {
    let rows = shown_rows(st, ctx) as f32 * TILE;
    match st.cfg.search.pinned {
        true => rows + files_height(file_rows(st, ctx)),
        false if all => rows,
        false => recent(st).div_ceil(2) as f32 * FILE,
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    if searching(st) {
        let list = (st.results.len().min(ROWS) as f32 * ROW).max(CARD + 3.0 * LINE);
        // Enough for any of them, so that it stays as it is while going through the list.
        let list = st.results.iter().take(ROWS).map(|h| CARD + h.more.len() as f32 * LINE).fold(list, f32::max);
        return (800.0f32.min(ctx.w - 24.0), PAD + 48.0 + 12.0 + list + 12.0 + 20.0 + PAD);
    }
    rest(st, ctx, all(st))
}
/// While nothing is looked for.
fn rest(st: &State, ctx: Ctx, all: bool) -> (f32, f32) {
    let w = 2.0 * PAD + shape(st).0 as f32 * COLUMN;
    (w.min(ctx.w - 24.0), (FRAME + shown_height(st, ctx, all)).min(ctx.h - margins(st)))
}
/// What it leaves free above and below. In the middle of the screen that is the bar, on both sides.
fn margins(st: &State) -> f32 {
    let strip = crate::layout::strip(st);
    match st.cfg.search.start_at {
        StartAt::Middle => (2.0 * strip).max(120.0),
        _ if st.cfg.bar.edge.upright() => 24.0,
        _ => 24.0 + strip,
    }
}
/// Where it is in the middle of the screen. The field stays where it is when typing turns Start into search, and from one page
/// to the other.
pub fn middle(st: &State, ctx: Ctx, s: (f32, f32)) -> Rect {
    let (m, top) = (crate::layout::middle(ctx, s), crate::layout::middle(ctx, rest(st, ctx, !apart(st) && all(st))).y);
    rect(m.x, top.min(ctx.h - s.1 - 12.0).max(12.0), s.0, s.1)
}

pub fn draw(ui: &mut Ui) {
    let st = ui.st;
    let mut a = ui.p.area().inset(PAD, PAD);
    ui.field(a.cut_top(48.0), Field::Search, tr("Search apps, files and the web"), Some(g::SEARCH), 15.0);
    if searching(st) {
        a.cut_top(12.0);
        return results(ui, a);
    }
    a.cut_top(6.0);
    let foot = a.cut_bottom(FOOT);
    a.cut_bottom(10.0);
    // Painted apart, as it leaves with its list.
    let head = a.cut_top(HEADER);
    for b in top(ui, head) {
        let s = ui.spot(b.r, b.name, 10.0, b.act);
        s.tip = b.tip.then(|| b.name.into());
    }
    // Below the pins, which scroll by themselves.
    let files = if st.cfg.search.pinned && !all(st) { file_rows(st, ui.ctx) } else { 0 };
    if files > 0 {
        let r = a.cut_bottom(files_height(files));
        ui.out.tail = Some(r);
        file_spots(ui, rect(r.x, r.y + HEADING, r.w, r.h - HEADING));
    }
    (ui.out.head, ui.out.body, ui.out.foot, ui.out.pull) = (Some(head), Some((a, list_height(st))), Some(foot), pulls(st));
    let (me, buttons) = bottom(st, foot);
    ui.spot(me.inset(-4.0, 1.0), tr("Account settings"), 16.0, Act::Url("ms-settings:yourinfo".into()));
    for (r, _, l, act) in buttons {
        ui.spot(r, l, r.h / 2.0, act).tip = Some(l.into());
    }
}
/// The user and the buttons at the bottom.
fn bottom(st: &State, mut foot: Rect) -> (Rect, Vec<(Rect, char, &'static str, Act)>) {
    // From the right. The first one behind a menu, so that no single click turns the computer off.
    let mut buttons =
        vec![(g::POWER, tr("Power"), Act::Open(What::Menu(Menu::Power))), (g::LOCK, tr("Lock"), Act::Session(Session::Lock)), (g::SETTINGS, tr("Windows settings"), Act::Url("ms-settings:".into()))];
    if st.cfg.search.places {
        // By the names Windows has for them, wherever they are.
        buttons.extend(
            [(g::PICTURE, tr("Pictures"), "shell:My Pictures"), (g::DOWNLOAD, tr("Downloads"), "shell:Downloads"), (g::FILE, tr("Documents"), "shell:Personal")]
                .map(|(gl, l, at)| (gl, l, Act::Url(at.into()))),
        );
    }
    let me = foot.cut_left((foot.w - 40.0 * buttons.len() as f32).min(260.0));
    (me, buttons.into_iter().map(|(gl, l, act)| (foot.cut_right(40.0).center(36.0, 36.0), gl, l, act)).collect())
}
/// They are painted apart, as they stay where they are when Start is pulled taller.
pub fn foot(ui: &Ui) {
    let (st, c) = (ui.st, ui.c);
    let (me, buttons) = bottom(st, ui.p.area());
    let pic = rect(me.x, me.cy() - 15.0, 30.0, 30.0);
    let name = Some(st.cfg.general.name.trim()).filter(|n| !n.is_empty()).unwrap_or(&st.user);
    match st.user_picture.as_ref().and_then(|p| st.icon(p)) {
        Some(b) => ui.p.image(&b, pic, 15.0, 1.0),
        None => {
            ui.p.fill(pic, 15.0, c.accent);
            let initial: String = name.chars().next().unwrap_or('S').to_uppercase().collect();
            ui.center(&initial, pic, 13.5, 600, c.on_accent);
        }
    }
    ui.text(name, rect(pic.right() + 10.0, me.y, me.w - 40.0, me.h), 13.0, 600, c.text);
    for (r, glyph, ..) in buttons {
        ui.p.icon(glyph, r, 15.0, c.dim);
    }
}
/// So do the recent files below the pins.
pub fn tail(ui: &Ui) {
    let mut a = ui.p.area();
    ui.text(tr("Recent"), a.cut_top(HEADING).inset(6.0, 0.0), 13.0, 600, ui.c.dim);
    paint_files(ui, a);
}
/// Where the recent files are, as many as have room there.
fn files(st: &State, mut a: Rect) -> Vec<(&(String, String), Rect)> {
    let rows = (a.h / FILE).round() as usize;
    st.recent[..recent(st)].chunks(2).take(rows).flat_map(|row| row.iter().zip(a.cut_top(FILE).columns(2, 6.0)).map(|(f, r)| (f, r.inset(2.0, 2.0)))).collect()
}
fn file_spots(ui: &mut Ui, a: Rect) {
    for ((name, path), r) in files(ui.st, a) {
        ui.spot(r, name, 12.0, Act::Url(path.clone())).alt = Act::Open(What::Menu(Menu::File(path.clone())));
    }
}
fn paint_files(ui: &Ui, a: Rect) {
    for ((name, path), mut r) in files(ui.st, a) {
        r.cut_left(8.0);
        ui.picture(&IconRef::File(path.clone()), r.cut_left(28.0).center(26.0, 26.0));
        r.cut_left(10.0);
        ui.text(name, r, 12.5, 400, ui.c.text);
    }
}
/// A button at the end of the line above the list.
struct Button {
    r: Rect,
    /// What it says, and what it is called.
    text: &'static str,
    name: &'static str,
    tip: bool,
    /// An arrow in front of the words, or behind them.
    arrow: Option<(char, bool)>,
    act: Act,
}
fn top(ui: &Ui, mut r: Rect) -> Vec<Button> {
    let st = ui.st;
    let mut out = vec![];
    let mut add = |text, name, arrow: Option<(char, bool)>, act| {
        let w = (ui.p.measure(text, 12.0, 600) + 20.0 + if arrow.is_some() { 14.0 } else { 0.0 }).ceil();
        let at = r.cut_right(w).center(w, 26.0);
        r.cut_right(6.0);
        out.push(Button { r: at, text, name, tip: text != name, arrow, act });
    };
    if !all(st) {
        if !listed(st).is_empty() {
            add(tr("All apps"), tr("All apps"), Some((g::RIGHT, false)), Act::AllApps(true));
        }
        return out;
    }
    if apart(st) {
        add(tr("Back"), tr("Back"), Some((g::LEFT, true)), Act::AllApps(false));
    }
    add(AZ, tr("Go to a letter"), None, Act::Open(What::Menu(Menu::Letters)));
    out
}
/// The line above the list, by itself.
pub fn head(ui: &Ui) {
    let (st, c) = (ui.st, ui.c);
    let r = ui.p.area();
    let title = if all(st) {
        tr("All apps")
    } else if st.cfg.search.pinned {
        tr("Pinned")
    } else {
        tr("Recent")
    };
    ui.text(title, r.inset(6.0, 0.0), 13.0, 600, c.dim);
    for b in top(ui, r) {
        ui.plate(b.r, 10.0, c.track);
        let mut a = b.r.inset(10.0, 0.0);
        if let Some((glyph, first)) = b.arrow {
            let at = if first { a.cut_left(14.0) } else { a.cut_right(14.0) };
            ui.p.icon(glyph, if first { at.offset(-3.0, 0.5) } else { at.offset(3.0, 0.5) }, 8.5, c.dim);
        }
        ui.center(b.text, a, 12.0, 600, c.text);
    }
}
/// See `views::stamp`.
pub fn stamp(st: &State) -> u64 {
    let mut h = DefaultHasher::new();
    let pins = st.start_pins();
    let drag = st.pin_drag.as_ref().filter(|d| d.folder.is_none());
    let gap = drag.map(|d| (d.lands(), (d.target == Target::Insert).then_some(d.gap)));
    all(st).hash(&mut h);
    format!("{:?} {:?} {:?} {:?} {gap:?} {}", st.cfg.search, pins, st.cfg.bar.icons, st.open_folders, st.rtl).hash(&mut h);
    pins.tiles(None).into_iter().flatten().for_each(|t| {
        if let Tile::App(id) = t {
            st.app_name(&id).hash(&mut h);
        }
    });
    st.recent[..recent(st)].hash(&mut h);
    for a in listed(st) {
        (&a.id, &a.name, &a.folder).hash(&mut h);
    }
    h.finish()
}
/// The pictures of all that is there, from the top down, so that they can be loaded before somebody scrolls to them.
pub fn pictures(st: &State) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut seen = std::collections::HashSet::new();
    let pinned = st.start_pins().0.into_iter().flat_map(|p| match p {
        Pin::App(a) => vec![a],
        Pin::Folder(f) => f.apps,
    });
    for id in pinned.chain(listed(st).into_iter().map(|a| a.id.clone())) {
        let key = st.icon_key(st.cfg.bar.icons.get(&id).unwrap_or(&id)).to_string();
        if !st.icons.borrow().contains_key(&key) && seen.insert(key.clone()) {
            out.push(key);
        }
    }
    out
}
fn recent(st: &State) -> usize {
    if st.cfg.search.recent {
        st.recent.len().min(6)
    } else {
        0
    }
}

fn app_icon(ui: &Ui, r: Rect, id: &str) {
    ui.picture(&IconRef::App(id.into()), r);
}

/// How large an app is in a folder, and how many of them can be seen there.
pub const MINI: f32 = 14.0;
pub const MINIS: usize = 4;
/// Each has a quarter of the folder. So one that is there stays where it is when the next one comes.
pub fn miniature(r: Rect, i: usize) -> Rect {
    let side = |second| if second { 8.0 } else { -8.0 };
    r.center(MINI, MINI).offset(side(i % 2 == 1), side(i / 2 == 1))
}

fn folder_icon<'a>(ui: &Ui, r: Rect, apps: impl Iterator<Item = &'a str>) {
    if !ui.p.sees(r.inset(-4.0, -4.0)) {
        return;
    }
    folder_plate(ui, r);
    for (i, id) in apps.take(MINIS).enumerate() {
        app_icon(ui, miniature(r, i), id);
    }
}
/// A folder with nothing in it.
pub fn folder_plate(ui: &Ui, r: Rect) {
    if ui.c.edge.is_some() {
        ui.plate(r, FOLDER_RADIUS, ui.c.card);
    }
    let (shadow, top, bottom, rim) = if ui.c.edge.is_some() {
        (0.0, Color::WHITE.alpha(0.0), Color::WHITE.alpha(0.0), 0.0)
    } else if ui.c.dark {
        (0.24, Color::WHITE.alpha(0.33), rgb(0xb9c9ec).alpha(0.18), 0.26)
    } else {
        (0.115, Color::WHITE.alpha(0.90), rgb(0xfafcff).alpha(0.46), 0.84)
    };
    for i in (0..5).rev() {
        let spread = i as f32 * 0.42;
        let shade = rgb(0x02091b).alpha(shadow * (5 - i) as f32 / 15.0);
        ui.p.fill(r.inset(-spread, -spread).offset(0.0, 1.35), FOLDER_RADIUS + spread, shade);
    }
    ui.p.fill_gradient(r, FOLDER_RADIUS, &[(0.0, top), (1.0, bottom)], false);
    ui.p.stroke(r, FOLDER_RADIUS, 0.9, Color::WHITE.alpha(rim));
    ui.p.stroke(r.inset(1.0, 1.0), FOLDER_RADIUS - 1.0, 0.5, Color::WHITE.alpha(0.08));
}
/// An app by itself, as large as there is room.
pub fn app_alone(ui: &Ui, id: &str) {
    app_icon(ui, ui.p.area(), id);
}
/// The name below an icon that has a layer of its own. `group`: the one of the folder that it is about to become.
pub fn label(ui: &Ui, id: &str, group: bool) {
    let name = if group {
        let base = tr("New folder");
        ui.st.cfg.bar.start_pins.as_ref().map_or_else(|| base.to_owned(), |p| p.folder_name(base))
    } else {
        ui.st.app_name(id)
    };
    tile_name(ui, ui.p.area(), &name);
}

pub fn drag_icon(ui: &Ui, tile: &Tile) {
    let r = ui.p.area().center(ICON_SIZE, ICON_SIZE);
    match tile {
        Tile::App(id) => app_icon(ui, r, id),
        Tile::Folder(id) => {
            if let Some(f) = ui.st.cfg.bar.start_pins.as_ref().and_then(|p| p.folder(*id)) {
                folder_icon(ui, r, f.apps.iter().map(String::as_str));
            }
        }
    }
}

pub fn folder_size(st: &State, ctx: Ctx) -> (f32, f32) {
    let count = st.start_folder().map_or(0, |f| f.apps.len());
    let rows = count.div_ceil(FOLDER_COLS).clamp(1, 3);
    let height = 80.0 + TILE * rows as f32;
    (436.0, height.min(size(st, ctx).1 - 32.0))
}

pub fn folder(ui: &mut Ui) {
    let Some(f) = ui.st.start_folder() else { return };
    let mut a = ui.p.area().inset(PAD, PAD);
    let header = a.cut_top(38.0);
    if ui.st.field == Some(Field::FolderName) {
        ui.field(header.inset(24.0, 0.0), Field::FolderName, tr("Folder name"), None, 16.0);
    } else {
        let width = (ui.p.measure(&f.name, 16.0, 600) + 32.0).clamp(72.0, header.w);
        let title = header.center(width, header.h);
        let s = ui.spot(title, &f.name, 12.0, Act::EditFolder(f.id));
        s.tip = Some(tr("Rename").into());
        ui.center(&f.name, title.inset(8.0, 0.0), 16.0, 600, ui.c.text);
    }
    a.cut_top(6.0);
    ui.out.body = Some((a, TILE * f.apps.len().div_ceil(FOLDER_COLS).max(1) as f32));
}

pub fn folder_body(ui: &mut Ui) {
    let Some(f) = ui.st.start_folder() else { return };
    let mut a = ui.p.area();
    grid(ui, &mut a, Some(f.id));
}

/// The icon inside the shortcut's clickable area, also the origin of a folder opening.
pub fn tile_icon(spot: Rect) -> Rect {
    rect(spot.cx() - ICON_SIZE / 2.0, spot.y + 12.0, ICON_SIZE, ICON_SIZE)
}
/// The same for a whole cell of the grid.
pub fn cell_icon(cell: Rect) -> Rect {
    tile_icon(cell.inset(4.0, 3.0))
}

fn tile_name(ui: &Ui, r: Rect, name: &str) {
    ui.center(name, rect(r.x + 5.0, r.bottom() - 31.0, r.w - 10.0, 20.0), 12.0, 400, ui.c.text);
}

/// The name of a folder whose icon has layers of its own.
pub fn folder_name(ui: &Ui, tile: &Tile) {
    let Tile::Folder(id) = tile else { return };
    if let Some(f) = ui.st.cfg.bar.start_pins.as_ref().and_then(|p| p.folder(*id)) {
        tile_name(ui, ui.p.area(), &f.name);
    }
}

/// Draw both the static tiles and their individual layers during a drag.
pub fn paint_tile(ui: &Ui, r: Rect, tile: &Tile, group: Option<&str>) {
    let q = r.inset(4.0, 3.0);
    let icon = tile_icon(q);
    let pins = ui.st.cfg.bar.start_pins.as_ref();
    match (tile, group) {
        (Tile::App(id), None) => {
            app_icon(ui, icon, id);
            tile_name(ui, r, &ui.st.app_name(id));
        }
        (Tile::App(id), Some(held)) => {
            folder_icon(ui, icon, [id.as_str(), held].into_iter());
            let base = tr("New folder");
            let name = pins.map_or_else(|| base.to_owned(), |p| p.folder_name(base));
            tile_name(ui, r, &name);
        }
        (Tile::Folder(id), _) => {
            let Some(f) = pins.and_then(|p| p.folder(*id)) else { return };
            folder_icon(ui, icon, f.apps.iter().map(String::as_str).chain(group));
            tile_name(ui, r, &f.name);
        }
    }
    if group.is_some() {
        ui.p.stroke(q.inset(1.0, 1.0), 15.0, 2.0, ui.c.accent);
    }
}

fn grid(ui: &mut Ui, a: &mut Rect, folder: Option<u32>) {
    let st = ui.st;
    let cols = cols(st, folder.is_some());
    let drag = st.pin_drag.as_ref().filter(|d| d.folder == folder);
    let tiles = st.start_pins().tiles(folder).unwrap_or_default();
    if tiles.is_empty() && folder.is_none() {
        ui.text(tr("Right-click an app to pin it here"), a.cut_top(TILE).inset(6.0, 0.0), 13.0, 400, ui.c.faint);
    }
    for row in tiles.chunks(cols) {
        for (i, r) in a.cut_top(TILE).columns(cols, 0.0).into_iter().enumerate() {
            ui.out.pin_cells.push(r);
            let Some(tile) = row.get(i) else { continue };
            if drag.is_some_and(|d| !d.lands()) {
                continue;
            }
            let q = r.inset(4.0, 3.0);
            let act = Act::StartTile(tile.clone());
            match tile {
                Tile::App(id) => {
                    ui.spot(q, &st.app_name(id), 16.0, act).alt = Act::Open(What::Menu(Menu::StartApp(id.clone())));
                }
                Tile::Folder(id) => {
                    let Some(f) = st.cfg.bar.start_pins.as_ref().and_then(|p| p.folder(*id)) else { continue };
                    let s = ui.spot(q, &f.name, 16.0, act);
                    s.alt = Act::Open(What::Menu(Menu::StartFolder(*id)));
                    s.detail = tr("Folder").into();
                    s.tip = Some(f.name.clone());
                }
            }
            // What was let go still moves to its place, on layers of its own.
            if drag.is_none() {
                paint_tile(ui, r, tile, None);
            }
        }
    }
    if let Some(d) = drag {
        if let Some(r) = ui.out.pin_cells.get(d.gap).filter(|_| d.target == Target::Insert) {
            ui.chosen(r.inset(5.0, 4.0), 16.0, 0.13);
        }
    }
}

pub fn body(ui: &mut Ui) {
    let mut a = ui.p.area();
    if all(ui.st) {
        apps(ui, a);
    } else if ui.st.cfg.search.pinned {
        grid(ui, &mut a, None);
    } else {
        file_spots(ui, a);
        paint_files(ui, a);
    }
}

fn apps(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    if st.cfg.search.apps_as == AppsAs::List {
        return list(ui, a);
    }
    let cols = cols(st, false);
    for row in listed(st).chunks(cols) {
        for (app, r) in row.iter().zip(a.cut_top(TILE).columns(cols, 0.0)) {
            let q = r.inset(4.0, 3.0);
            ui.spot(q, &app.name, 16.0, Act::Launch(app.id.clone())).alt = Act::Open(What::Menu(Menu::StartApp(app.id.clone())));
            app_icon(ui, tile_icon(q), &app.id);
            tile_name(ui, r, &app.name);
        }
    }
}

fn list(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let all = listed(st);
    for row in rows(st) {
        let r = a.cut_top(row_height(&row)).inset(2.0, 1.0);
        let (pic, text) = (rect(r.x + 10.0, r.cy() - 13.0, 26.0, 26.0), rect(r.x + 48.0, r.y, r.w - 60.0, r.h));
        match row {
            Row::Letter(l) => {
                ui.spot(rect(r.x + 6.0, r.y, 36.0, r.h), &l.to_string(), 9.0, Act::Open(What::Menu(Menu::Letters))).detail = tr("Go to a letter").into();
                ui.text(&l.to_string(), r.inset(18.0, 0.0), 12.5, 600, c.dim);
            }
            Row::Folder { name, count, open } => {
                ui.spot(r, &name, 12.0, Act::AppFolder(name.clone())).role = Role::Toggle(open);
                ui.p.icon(g::FOLDER, pic, 20.0, c.accent);
                ui.p.icon(if open { g::UP } else { g::DOWN }, rect(r.right() - 34.0, r.y, 24.0, r.h), 11.0, c.dim);
                ui.right(&count.to_string(), rect(r.right() - 84.0, r.y, 46.0, r.h), 12.0, 400, c.faint);
                ui.text(&name, rect(text.x, r.y, text.w - 80.0, r.h), 13.0, 400, c.text);
            }
            Row::App { at, inside } => {
                let app = all[at];
                let by = if inside { 32.0 } else { 0.0 };
                let r = rect(r.x + by, r.y, r.w - by, r.h);
                ui.spot(r, &app.name, 12.0, Act::Launch(app.id.clone())).alt = Act::Open(What::Menu(Menu::StartApp(app.id.clone())));
                app_icon(ui, pic.offset(by, 0.0), &app.id);
                ui.text(&app.name, rect(text.x + by, r.y, text.w - by, r.h), 13.0, 400, c.text);
            }
        }
    }
}

fn results(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let mut foot = a.cut_bottom(20.0);
    for (key, what) in [("Enter", tr("Open")), ("Ctrl + Enter", tr("As administrator")), ("↑ ↓", tr("Choose")), ("Esc", tr("Close"))] {
        let w = ui.p.measure(key, 11.0, 600) + 12.0;
        let k = foot.cut_left(w);
        ui.plate(k, 6.0, c.track);
        ui.center(key, k, 11.0, 600, c.dim);
        foot.cut_left(7.0);
        let w = ui.p.measure(what, 11.5, 400) + 18.0;
        ui.text(what, foot.cut_left(w), 11.5, 400, c.faint);
    }
    a.cut_bottom(12.0);
    let mut side = a.cut_right(a.w * 0.4);
    a.cut_right(14.0);
    if st.results.is_empty() {
        ui.empty(a, g::SEARCH, tr("Nothing found"), st.draft(Field::Search));
        return;
    }
    for (i, h) in st.results.iter().take(ROWS).enumerate() {
        let r = a.cut_top(ROW);
        let q = r.inset(0.0, 1.5);
        if i == st.selected {
            ui.out.ring = Some((q, 13.0));
        }
        let s = ui.spot(q, &format!("{}. {}", h.title, h.kind), 13.0, Act::Result(i));
        s.role = Role::Radio(i == st.selected);
        s.alt = match (&h.act, &h.icon) {
            (Act::Launch(id), _) => Act::Open(What::Menu(Menu::StartApp(id.clone()))),
            (_, IconRef::File(p)) => Act::Open(What::Menu(Menu::File(p.clone()))),
            _ => Act::None,
        };
        let mut r = q.inset(10.0, 0.0);
        ui.picture(&h.icon, r.cut_left(30.0).center(28.0, 28.0));
        r.cut_left(12.0);
        let w = ui.p.measure(h.kind, 11.5, 400) + 4.0;
        ui.right(h.kind, r.cut_right(w), 11.5, 400, c.faint);
        r.cut_right(8.0);
        if h.sub.is_empty() {
            ui.text(&h.title, r, 13.5, 600, c.text);
        } else {
            ui.text(&h.title, rect(r.x, r.y + 5.0, r.w, 20.0), 13.5, 600, c.text);
            ui.text(&h.sub, rect(r.x, r.y + 24.0, r.w, 17.0), 11.5, 400, c.dim);
        }
    }
    let Some(h) = st.results.get(st.selected) else { return };
    ui.card(side);
    side = side.inset(14.0, 16.0);
    let file = matches!(h.icon, IconRef::File(_));
    let pic = side.cut_top(if file { 76.0 } else { 62.0 });
    match &h.icon {
        IconRef::File(p) => ui.picture(&IconRef::File(format!("preview:{p}")), pic.center(110.0, 72.0)),
        i => ui.picture(i, pic.center(58.0, 58.0)),
    }
    side.cut_top(10.0);
    ui.center(&h.title, side.cut_top(24.0), 16.0, 600, c.text);
    ui.center(if h.sub.is_empty() { h.kind } else { &h.sub }, side.cut_top(20.0), 12.0, 400, c.dim);
    side.cut_top(12.0);
    ui.button(side.cut_top(36.0), None, tr("Open"), Kind::Primary, Act::Result(st.selected));
    for (gl, l, act) in &h.more {
        if side.h < LINE {
            break;
        }
        side.cut_top(2.0);
        let mut r = side.cut_top(32.0);
        let bad = *gl == g::DELETE;
        ui.spot(r, l, 10.0, act.clone());
        r.cut_left(10.0);
        ui.p.icon(*gl, r.cut_left(18.0), 14.0, if bad { c.bad } else { c.dim });
        r.cut_left(10.0);
        ui.text(l, r, 13.0, 400, if bad { c.bad } else { c.text });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::config::Config;

    fn state(cfg: Config) -> State {
        State::new(cfg, smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None })
    }

    #[test]
    fn start_in_the_middle_keeps_its_field_in_place_and_off_the_bar() {
        let mut cfg = Config::default();
        cfg.search.start_at = StartAt::Middle;
        let mut st = state(cfg);
        st.taskbar_pins = (0..20).map(|i| i.to_string()).collect();
        for size in [StartSize::Small, StartSize::Normal, StartSize::Large] {
            st.cfg.search.start_size = size;
            for (w, h) in [(1920.0, 1080.0), (1366.0, 768.0), (960.0, 540.0)] {
                let ctx = Ctx { apps: 0, monitor: 0, w, h };
                st.drafts.clear();
                let start = middle(&st, ctx, super::size(&st, ctx));
                st.drafts.insert(Field::Search, smooth_core::edit::TextBox::new("notes"));
                let search = middle(&st, ctx, super::size(&st, ctx));
                assert!(start.x >= 0.0 && start.right() <= w && start.bottom() <= h - 60.0, "{start:?} on {w}x{h}");
                assert!(search.bottom() <= h && search.y <= start.y, "{search:?} on {w}x{h}");
                assert!(h < 600.0 || search.y == start.y);
            }
        }
    }
    #[test]
    fn a_letter_leads_to_where_its_apps_are() {
        let mut st = state(Config::default());
        st.apps = ["Alpha", "Beta", "Bravo", "Calc", "Delta", "Echo", "Fax", "Golf"].map(|n| smooth_platform::apps::App { id: n.into(), name: n.into(), ..Default::default() }).into();
        st.all_apps = true;
        assert_eq!(letters(&st).iter().find(|l| l.0 == 'G'), Some(&('G', TILE)));
        st.cfg.search.apps_as = AppsAs::List;
        assert_eq!(letters(&st)[1], ('B', LETTER + APP));
        assert_eq!(list_height(&st), 7.0 * LETTER + 8.0 * APP);
        st.cfg.search.hidden = vec!["Alpha".into()];
        assert_eq!(letters(&st)[0], ('B', 0.0));
        (st.cfg.search.pinned, st.cfg.search.all_apps) = (false, false);
        assert_eq!(list_height(&st), 0.0);
    }

    #[test]
    fn all_apps_have_a_page_of_their_own() {
        let mut st = state(Config::default());
        let app = |i: usize| smooth_platform::apps::App { id: format!("app{i}"), name: format!("App {i}"), ..Default::default() };
        st.apps = (0..60).map(app).collect::<Vec<_>>().into();
        st.taskbar_pins = (0..20).map(|i| format!("app{i}")).collect();
        let ctx = Ctx { apps: 0, monitor: 0, w: 1920.0, h: 1080.0 };
        let (pins, short) = (size(&st, ctx), list_height(&st));
        assert!(!all(&st) && apart(&st));
        st.all_apps = true;
        assert!(all(&st) && list_height(&st) == 10.0 * TILE && list_height(&st) > short);
        assert_eq!(size(&st, ctx), pins, "only the list changes, not the panel");
        // Without a page of pins there is nothing to go back to, and without apps nothing to go to.
        (st.cfg.search.pinned, st.cfg.search.recent) = (false, false);
        assert!(all(&st) && !apart(&st));
        (st.cfg.search.pinned, st.cfg.search.all_apps, st.all_apps) = (true, false, true);
        assert!(!all(&st));
    }
    #[test]
    fn start_is_as_high_as_somebody_wants_and_the_screen_allows() {
        let mut st = state(Config::default());
        let on = |h| Ctx { apps: 0, monitor: 0, w: 1920.0, h };
        let ctx = on(1080.0);
        let pin = |st: &mut State, n: usize| st.taskbar_pins = (0..n).map(|i| i.to_string()).collect();
        st.recent = (0..6).map(|i| (format!("{i}.txt"), format!(r"C:\{i}.txt"))).collect();
        // By itself: never flat, however few there are, and no tower, however many.
        let rows = [0, 1, 4, 18, 19, 24, 25, 90].map(|n| {
            pin(&mut st, n);
            shown_rows(&st, ctx)
        });
        assert_eq!(rows, [3, 3, 3, 3, 4, 4, 4, 4]);
        // Asked for: exactly as many. The recent files stay as they are, and the pins that have no room scroll.
        pin(&mut st, 50);
        let height = |st: &State, h| size(st, on(h)).1;
        for n in 1..=5 {
            st.cfg.search.start_rows = n;
            assert_eq!(height(&st, 1080.0), FRAME + n as f32 * TILE + files_height(3), "{n} rows");
            assert!(list_height(&st) == 9.0 * TILE);
        }
        // Never higher than the screen, and down there the files make room before the last row of pins does.
        st.cfg.search.start_rows = 200;
        assert!(shown_rows(&st, on(4000.0)) == MOST);
        for h in [400.0, 480.0, 540.0, 600.0, 720.0, 768.0, 900.0, 1080.0, 1440.0] {
            let (rows, files) = (shown_rows(&st, on(h)), file_rows(&st, on(h)));
            assert!(rows >= 1 && height(&st, h) <= h - margins(&st), "{rows} rows and {files} of files on {h}");
            assert!(FRAME + rows as f32 * TILE + files_height(files) <= h - margins(&st) || rows == 1 && files == 0);
            // Another page is never another size.
            let first = height(&st, h);
            (st.all_apps, st.apps) = (true, vec![Default::default()].into());
            assert_eq!(height(&st, h), first);
            (st.all_apps, st.apps) = (false, vec![].into());
        }
        // Without pins there is only as much as there is to see, and nothing to pull.
        st.cfg.search.pinned = false;
        assert!(height(&st, 1080.0) == FRAME + 3.0 * FILE && !pulls(&st));
    }
    #[test]
    fn pulling_goes_from_row_to_row() {
        assert_eq!([0.0, 40.0, 50.0, 137.0, 140.0, -50.0, -900.0].map(|by| pulled(3, by)), [3, 3, 4, 4, 5, 2, 1]);
    }
    #[test]
    fn each_app_has_its_quarter_of_the_folder() {
        let r = rect(31.5, 72.0, ICON_SIZE, ICON_SIZE);
        let all: Vec<_> = (0..MINIS).map(|i| miniature(r, i)).collect();
        assert!(all[0].right() < all[1].x && all[0].bottom() < all[2].y);
        assert!(all[0].y == all[1].y && all[0].x == all[2].x && all[3].x == all[1].x && all[3].y == all[2].y);
        assert_eq!(((all[0].x + all[3].right()) / 2.0, (all[0].y + all[3].bottom()) / 2.0), (r.cx(), r.cy()));
    }
    #[test]
    fn it_is_only_painted_again_when_something_is_different() {
        let mut st = state(Config::default());
        let app = |n: &str| smooth_platform::apps::App { id: n.into(), name: n.into(), ..Default::default() };
        st.apps = ["Alpha", "Beta", "Calc"].map(app).into();
        st.taskbar_pins = vec!["Alpha".into()];
        let before = stamp(&st);
        // Whoever writes, points at something or gets a picture changes none of it.
        st.drafts.insert(Field::Search, smooth_core::edit::TextBox::new(""));
        st.icons.borrow_mut().insert("Beta".into(), None);
        assert_eq!(stamp(&st), before);
        let changes: [fn(&mut State); 5] = [
            |st| st.apps.retain(|a| a.id != "Calc"),
            |st| st.apps[1].name = "Better".into(),
            |st| st.cfg.search.hidden.push("Beta".into()),
            |st| st.taskbar_pins.push("Beta".into()),
            |st| st.cfg.search.start_size = StartSize::Large,
        ];
        let mut seen = vec![before];
        for change in changes {
            change(&mut st);
            seen.push(stamp(&st));
            assert_ne!(seen[seen.len() - 2], seen[seen.len() - 1], "after change {}", seen.len() - 1);
        }
    }
    #[test]
    fn pictures_are_loaded_from_the_top_down_and_once() {
        let mut st = state(Config::default());
        st.apps = ["Alpha", "Beta", "Calc"].map(|n| smooth_platform::apps::App { id: n.into(), name: n.into(), ..Default::default() }).into();
        st.taskbar_pins = vec!["Calc".into()];
        assert_eq!(pictures(&st), ["Calc", "Alpha", "Beta"]);
        st.icons.borrow_mut().insert("Alpha".into(), None);
        assert_eq!(pictures(&st), ["Calc", "Beta"], "that one is on its way");
        // Only who has seen that it was missing hears that it has come.
        st.missed.borrow_mut().clear();
        assert!(st.icon("Alpha").is_none() && st.icon("Beta").is_none());
        let missed = st.missed.take();
        assert!(missed.len() == 2 && !st.came(&missed));
        st.icons.borrow_mut().insert("Beta".into(), Some(smooth_compose::Bitmap::new(1, 1, vec![0; 4])));
        assert!(st.came(&missed));
    }
}
