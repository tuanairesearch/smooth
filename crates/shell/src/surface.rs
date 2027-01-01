//! A piece of glass together with what is in it. Painting happens only here; everything that
//! moves is handed to the compositor.
use crate::state::{Act, Field, State, What};
use crate::ui::{draw_sprite, Bit, Ctx, Drawn, Out, Spot, Sprite, Ui};
use crate::views;
use crate::views::home::Leaf;
use smooth_compose::glass::{drive, fade, go, put, scale, zoom};
use smooth_compose::parts::{glide, push, soft_edges, Caret, Frame, Lens, Marquee, Verse, Wave};
use smooth_compose::play;
use smooth_compose::reading::reads_rtl;
use smooth_compose::{Gfx, Glass, GlassStyle, Layer, Shape};
use smooth_core::color::Color;
use smooth_core::config::{Edge, Island};
use smooth_core::date::Date;
use smooth_core::start::{Target, Tile, Zone};
use smooth_core::{rect, Rect};
use smooth_motion::{Animated, Motion, Spring};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

/// What painting needs to know.
pub struct Cx<'a> {
    pub gfx: &'a Rc<Gfx>,
    pub st: &'a State,
    pub motion: Motion,
    pub ctx: Ctx,
    pub scale: f32,
    pub lens: &'a Lens,
}

const TILE: f32 = 480.0;
/// Where strip `i` begins and how high it is. It ends on a whole pixel, or two strips would share one,
/// and what is translucent would show a line there.
fn strip(i: i32, total: f32, k: f32) -> (f32, f32) {
    let tile = tile(k);
    let y = i as f32 * tile;
    // A hair less than whole pixels, as layers round up.
    (y, (tile - 0.01 / k).min(total - y).max(1.0))
}
fn tile(k: f32) -> f32 {
    (TILE * k).round() / k
}
/// A list that takes no more bytes than this is painted as a whole while nobody is waiting: four screens of apps on a fine
/// screen. It goes when it is closed.
const WHOLE: f32 = 48e6;
/// How long a list goes on after a finger has pushed it, in seconds: by then it has lost two thirds of its speed.
const PUSHED: f32 = 0.3;
/// How far a list comes from when it takes the place of another from the side, as a part of its width.
const ASIDE: f32 = 0.3;
/// How far a notch of the wheel goes in Start, whose rows are higher than others.
const NOTCH: f32 = 1.5;
/// How deep the edges of a list are where it fades out. In Start whole rows can be seen, and their names are not to fade.
const SOFT: f32 = 26.0;
const SHORT: f32 = 13.0;
/// How deep the edge is that Start can be pulled by, and the mark that shows there.
const RIM: f32 = 13.0;
const GRIPS: (f32, f32) = (44.0, 4.0);
/// How wide the edge is that a list can be dragged by.
const GRIP: f32 = 8.0;

pub fn px(r: Rect, k: f32) -> Rect {
    let (x, y) = ((r.x * k).round(), (r.y * k).round());
    rect(x, y, (r.right() * k).round() - x, (r.bottom() * k).round() - y)
}

/// One of the clickable places of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Chrome(usize),
    Body(usize),
    /// In the list of the day.
    Day(usize),
}

/// Leave four units around the icon for the folder's shadow.
const DRAG_SIZE: f32 = views::start::ICON_SIZE + 8.0;

/// One small layer follows the pointer without repainting the grid. Losing capture drops it too.
pub struct DragIcon {
    host: ContainerVisual,
    layer: Layer,
}

impl DragIcon {
    /// Over a folder, or an app that becomes one, it gets smaller: half of the way to what it will be in there.
    pub fn grouping(&self, on: bool, motion: Motion) {
        let _ = scale(&self.layer.visual, None, if on { 0.6 } else { 1.0 }, motion.follow(), Duration::ZERO);
    }
    /// Let go: it moves to its place, with its middle at `to`, and gets as large as it is there.
    pub fn land(&self, to: (f32, f32), size: f32, k: f32, motion: Motion) {
        let half = DRAG_SIZE / 2.0;
        let on = motion.follow().map(|s| Spring::new(s.omega, 1.0));
        let v = &self.layer.visual;
        let _ = glide(v, ((to.0 - half) * k).round(), ((to.1 - half) * k).round(), on);
        let _ = scale(v, None, size / views::start::ICON_SIZE, on, Duration::ZERO);
        let _ = fade(v, None, 1.0, motion.content_in(), Duration::ZERO);
    }

    pub fn move_to(&self, x: f32, y: f32, scale: f32) {
        let half = DRAG_SIZE / 2.0;
        let _ = self.layer.visual.SetOffset(Vector3 { X: ((x - half) * scale).round(), Y: ((y - half - 10.0) * scale).round(), Z: 0.0 });
    }
}

impl Drop for DragIcon {
    fn drop(&mut self) {
        let _ = self.host.Children().and_then(|c| c.Remove(&self.layer.visual));
    }
}

/// A tile of the grid while others are moved. Its name and icon travel together.
struct Pinned {
    host: ContainerVisual,
    layer: Layer,
    r: Rect,
    group: bool,
    fold: Option<Fold>,
}
/// An app that becomes a folder: it shrinks into its first quarter, and the folder comes up around it. In parts, so that it can
/// also turn back halfway.
struct Fold {
    plate: Layer,
    app: Layer,
    /// Where the app is by itself, and how far away its quarter is, in pixels.
    at: (f32, f32),
    way: (f32, f32),
}
impl Fold {
    /// In the place of the icon that was painted together with the name so far.
    fn new(cx: &Cx, host: &ContainerVisual, id: &str, cell: Rect) -> Result<Fold> {
        use views::start::{app_alone, cell_icon, folder_plate, miniature, ICON_SIZE};
        let k = cx.scale;
        let icon = cell_icon(rect(0.0, 0.0, cell.w, cell.h));
        let part = |size: f32, draw: &dyn Fn(&Ui)| -> Result<Layer> {
            let l = cx.gfx.layer()?;
            l.paint(size, size, k, |p| draw(&Ui::new(p, cx.st, cx.ctx)))?;
            let r = icon.center(size, size);
            l.visual.SetOffset(Vector3 { X: (r.x * k).round(), Y: (r.y * k).round(), Z: 0.0 })?;
            l.visual.SetCenterPoint(Vector3 { X: size * k / 2.0, Y: size * k / 2.0, Z: 0.0 })?;
            host.Children()?.InsertAtTop(&l.visual)?;
            Ok(l)
        };
        let plate = part(DRAG_SIZE, &|ui| folder_plate(ui, ui.p.area().center(ICON_SIZE, ICON_SIZE)))?;
        plate.visual.SetOpacity(0.0)?;
        scale(&plate.visual, None, 0.7, None, Duration::ZERO)?;
        let app = part(ICON_SIZE, &|ui| app_alone(ui, id))?;
        let first = miniature(icon, 0);
        // Read from right to left, the first one is on the right.
        let side = if cx.st.rtl { -k } else { k };
        Ok(Fold { plate, app, at: ((icon.x * k).round(), (icon.y * k).round()), way: ((first.cx() - icon.cx()) * side, (first.cy() - icon.cy()) * k) })
    }
    fn turn(&self, motion: Motion, on: bool) -> Result<()> {
        use views::start::{ICON_SIZE, MINI};
        // No bounce: it is one movement, from an app to a folder.
        let spring = motion.follow().map(|s| Spring::new(s.omega * 0.85, 1.0));
        let (way, size) = if on { (self.way, MINI / ICON_SIZE) } else { ((0.0, 0.0), 1.0) };
        glide(&self.app.visual, self.at.0 + way.0, self.at.1 + way.1, spring)?;
        scale(&self.app.visual, None, size, spring, Duration::ZERO)?;
        scale(&self.plate.visual, None, if on { 1.0 } else { 0.7 }, spring, Duration::ZERO)?;
        fade(&self.plate.visual, None, on as u8 as f32, if on { motion.content_in() } else { motion.content_out() }, Duration::ZERO)
    }
}

/// How a list goes to where it was scrolled to: when it set out, from where, how fast, and how it comes to rest.
type Way = (Instant, f32, f32, Spring);
/// Where it is on that way right now, and how fast it goes.
fn along(way: Option<Way>, to: f32) -> (f32, f32) {
    way.map_or((to, 0.0), |(since, from, speed, spring)| spring.sample(from, speed, to, since.elapsed().as_secs_f32()))
}

/// The scrolled part. It is painted in strips, and only the ones near the view exist.
struct Tail {
    layer: Layer,
    size: (f32, f32),
    /// Pictures that were not there when it was painted.
    missed: HashSet<String>,
}
struct Body {
    /// The line above it and the window onto the rest, which `scroller` moves behind.
    whole: ContainerVisual,
    window: InsetClip,
    head: Option<Layer>,
    /// What stands below it and does not scroll, on `Page::low`.
    tail: Option<Tail>,
    scroller: ContainerVisual,
    /// With the pictures that were not there yet when they were painted.
    strips: BTreeMap<i32, (Layer, HashSet<String>)>,
    /// What they were painted from, if that can be told.
    stamp: Option<u64>,
    /// Only during a drag. The tile and its label travel together in the scroller.
    pins: HashMap<Tile, Pinned>,
    hover: Frame,
    ring: Option<Frame>,
    focus: Option<Frame>,
    caret: Option<Caret>,
    /// The mark that shows how far down the list is.
    thumb: SpriteVisual,
    /// The pointer is at it, so it stays in sight and can be dragged.
    held: bool,
    area: Rect,
    total: f32,
    scroll: f32,
    /// What was brought into the middle last.
    centre: Option<Rect>,
    /// It is on its way to where it was scrolled to.
    way: Option<Way>,
    /// A finger has pushed it, and can stop it.
    pushed: bool,
    /// Whose list it is, if it is the list of a day.
    day: Option<Date>,
    /// Read from right to left, so its mark is on the left.
    rtl: bool,
    out: Out,
}

/// What shows where the pointer is: a light, or a frame in a contrast theme.
fn hover(cx: &Cx, area: (f32, f32)) -> Result<Frame> {
    let pal = &cx.st.pal;
    match pal.edge {
        Some(_) => Frame::new(cx.gfx, area, (2.0 * cx.scale).round(), pal.accent),
        None => Frame::new(cx.gfx, area, 0.0, pal.glow),
    }
}

impl Tail {
    fn paint(&mut self, cx: &Cx) -> Result<()> {
        cx.st.missed.borrow_mut().clear();
        self.layer.paint(self.size.0, self.size.1, cx.scale, |p| views::tail(&Ui::new(p, cx.st, cx.ctx)))?;
        self.missed = cx.st.missed.take();
        Ok(())
    }
}
impl Body {
    /// `drawer`: what it lies in, if that is not the page.
    fn new(cx: &Cx, page: &ContainerVisual, drawer: Option<&Drawer>, area: Rect, total: f32, day: Option<Date>) -> Result<Body> {
        let c = &cx.gfx.compositor;
        let k = cx.scale;
        let a = px(area, k);
        let (whole, clip) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?);
        whole.SetOffset(Vector3 { X: a.x, Y: a.y, Z: 0.0 })?;
        whole.Children()?.InsertAtTop(&clip)?;
        clip.SetSize(Vector2 { X: a.w, Y: a.h })?;
        let window = c.CreateInsetClip()?;
        clip.SetClip(&window)?;
        let scroller = c.CreateContainerVisual()?;
        clip.Children()?.InsertAtTop(&scroller)?;
        let hover = hover(cx, (a.w, total * k))?;
        scroller.Children()?.InsertAtTop(&hover.visual)?;
        let thumb = c.CreateSpriteVisual()?;
        thumb.SetBrush(&c.CreateColorBrushWithColor(smooth_compose::glass::ui_color(cx.st.pal.faint))?)?;
        thumb.SetOpacity(0.0)?;
        clip.Children()?.InsertAtTop(&thumb)?;
        match drawer {
            Some(d) => d.take(&whole, a.y)?,
            None => page.Children()?.InsertAtTop(&whole)?,
        }
        Ok(Body {
            whole,
            window,
            head: None,
            tail: None,
            scroller,
            strips: BTreeMap::new(),
            stamp: None,
            pins: HashMap::new(),
            hover,
            ring: None,
            focus: None,
            caret: None,
            thumb,
            held: false,
            area,
            total,
            scroll: 0.0,
            centre: None,
            way: None,
            pushed: false,
            day,
            rtl: cx.st.rtl,
            out: Out::default(),
        })
    }
    /// Where it is right now, and how fast it goes.
    fn at(&self) -> (f32, f32) {
        along(self.way, self.scroll)
    }
    /// It can still be seen to move, and `by` is on in the same direction.
    fn rolling(&self, by: f32) -> bool {
        (self.scroll - self.at().0) * by.signum() > 8.0
    }
    /// The number of the last strip.
    fn last(&self, k: f32) -> i32 {
        ((self.total / tile(k)).ceil() as i32 - 1).max(0)
    }
    /// The strips that can be seen, or will be on the way to where it goes.
    fn near(&self, k: f32) -> (i32, i32) {
        let (tile, last, at) = (tile(k), self.last(k), self.at().0);
        let from = (((at.min(self.scroll) - tile * 0.5) / tile).floor() as i32).clamp(0, last);
        let to = (((at.max(self.scroll) + self.area.h + tile * 0.5) / tile).floor() as i32).clamp(0, last);
        (from, to)
    }
    /// Is it short enough to be there as a whole? Then nothing has to be painted while it scrolls.
    fn whole(&self, k: f32) -> bool {
        self.area.w * self.total * k * k * 4.0 < WHOLE
    }
    fn paint(&mut self, cx: &Cx, w: &What, again: bool) -> Result<()> {
        let k = cx.scale;
        let (from, to) = self.near(k);
        let kids = self.scroller.Children()?;
        let whole = self.whole(k);
        self.strips.retain(|i, (l, _)| {
            let keep = (from - !again as i32..=to + !again as i32).contains(i) || whole && !again;
            if !keep {
                let _ = kids.Remove(&l.visual);
            }
            keep
        });
        for i in from..=to {
            if again || !self.strips.contains_key(&i) {
                self.paint_strip(cx, w, i)?;
            }
        }
        if !self.pins.is_empty() || !self.out.pin_cells.is_empty() && cx.st.pin_drag.is_some() {
            self.moving_pins(cx, w)?;
        }
        match self.out.ring {
            Some((r, q)) => {
                if self.ring.is_none() {
                    let f = Frame::new(cx.gfx, (self.area.w * k, self.total * k), (2.0 * k).round(), cx.st.pal.accent)?;
                    kids.InsertAtTop(&f.visual)?;
                    self.ring = Some(f);
                }
                self.ring.as_ref().unwrap().go(px(r, k), q * k, cx.motion.follow(), Duration::ZERO)?;
            }
            None => {
                if let Some(f) = self.ring.take() {
                    kids.Remove(&f.visual)?;
                }
            }
        }
        match (self.out.caret, &self.caret) {
            (Some(r), Some(c)) => c.place(px(r, k))?,
            (Some(r), None) => {
                let c = Caret::new(cx.gfx, cx.st.pal.accent)?;
                kids.InsertAtTop(&c.visual)?;
                c.place(px(r, k))?;
                self.caret = Some(c);
            }
            (None, _) => {
                if let Some(c) = self.caret.take() {
                    kids.Remove(&c.visual)?;
                }
            }
        }
        Ok(())
    }
    fn paint_strip(&mut self, cx: &Cx, w: &What, i: i32) -> Result<()> {
        let k = cx.scale;
        let (y, h) = strip(i, self.total, k);
        let fresh = !self.strips.contains_key(&i);
        if fresh {
            self.strips.insert(i, (cx.gfx.layer()?, HashSet::new()));
        }
        cx.st.missed.borrow_mut().clear();
        let l = &self.strips[&i].0;
        let out = &mut self.out;
        l.paint(self.area.w, h, k, |p| {
            p.inner(rect(0.0, -y, self.area.w, self.total), |p| {
                let mut ui = Ui::new(p, cx.st, cx.ctx);
                if self.day.is_some() {
                    views::day(&mut ui);
                } else {
                    views::body(&mut ui, w);
                }
                *out = ui.done();
            })
        })?;
        if fresh {
            let top = (y * k).round();
            l.visual.SetOffset(Vector3 { X: 0.0, Y: top, Z: 0.0 })?;
            if self.limit() > 0.0 {
                soft_edges(cx.gfx, l, &self.scroller.cast()?, top, self.area.h * k, self.total * k, if *w == What::Start { SHORT } else { SOFT } * k)?;
            }
            self.scroller.Children()?.InsertAtBottom(&l.visual)?;
        }
        self.strips.get_mut(&i).unwrap().1 = cx.st.missed.take();
        Ok(())
    }
    /// Some pictures have come. Only where one of them was missing has to be painted again, and out of sight not now.
    fn fill_in(&mut self, cx: &Cx, w: &What) -> Result<()> {
        let (from, to) = self.near(cx.scale);
        let kids = self.scroller.Children()?;
        let late: Vec<i32> = self.strips.iter().filter(|(_, s)| cx.st.came(&s.1)).map(|s| *s.0).collect();
        for i in late {
            if (from..=to).contains(&i) {
                self.paint_strip(cx, w, i)?;
            } else if let Some((l, _)) = self.strips.remove(&i) {
                kids.Remove(&l.visual)?;
            }
        }
        self.tail.as_mut().filter(|t| cx.st.came(&t.missed)).map_or(Ok(()), |t| t.paint(cx))
    }
    fn remove(&self) {
        let _ = self.whole.Parent().and_then(|p| p.Children()).and_then(|c| c.Remove(&self.whole));
    }
    /// All of it that comes and goes as one.
    fn sides(&self) -> Result<Vec<Visual>> {
        self.tail.iter().map(|t| t.layer.visual.cast()).chain([self.whole.cast()]).collect()
    }
    /// Paint one more strip before anybody scrolls there. Returns whether there are others.
    fn ahead(&mut self, cx: &Cx, w: &What) -> Result<bool> {
        if !self.whole(cx.scale) {
            return Ok(false);
        }
        let (from, to) = self.near(cx.scale);
        let far = |i: &i32| (from - i).max(i - to);
        let mut left: Vec<i32> = (0..=self.last(cx.scale)).filter(|i| !self.strips.contains_key(i)).collect();
        left.sort_by_key(far);
        if let Some(i) = left.first() {
            self.paint_strip(cx, w, *i)?;
        }
        Ok(left.len() > 1)
    }
    /// Come up into its place.
    fn rise(&self, cx: &Cx, after: Duration) -> Result<()> {
        let (y, on) = (px(self.area, cx.scale).y, cx.motion.panel());
        fade(&self.whole, Some(0.0), 1.0, cx.motion.content_in(), after)?;
        go(&self.whole, h!("Offset.Y"), on.map(|_| y + 12.0 * cx.scale), y, on, after)
    }
    /// Come in from that side, see `views::side`.
    fn come(&self, cx: &Cx, side: f32) -> Result<()> {
        let on = cx.motion.follow().filter(|_| side != 0.0).map(|s| Spring::new(s.omega, 1.0));
        let x = px(self.area, cx.scale).x;
        for v in self.sides()? {
            fade(&v, Some(0.0), 1.0, cx.motion.content_in(), Duration::ZERO)?;
            go(&v, h!("Offset.X"), on.map(|_| x + self.aside(cx, side)), x, on, Duration::ZERO)?;
        }
        Ok(())
    }
    /// Leave to the other side. Returns how long it can still be seen.
    fn part(&self, cx: &Cx, side: f32) -> Result<Duration> {
        let on = cx.motion.follow().filter(|_| side != 0.0).map(|s| Spring::new(s.omega, 1.0));
        let time = if on.is_some() { cx.motion.content_in() } else { cx.motion.content_out() };
        for v in self.sides()? {
            fade(&v, None, 0.0, time, Duration::ZERO)?;
            if on.is_some() {
                go(&v, h!("Offset.X"), None, px(self.area, cx.scale).x - self.aside(cx, side), on, Duration::ZERO)?;
            }
        }
        Ok(time)
    }
    fn aside(&self, cx: &Cx, side: f32) -> f32 {
        (self.area.w * ASIDE * cx.scale).round() * if self.rtl { -side } else { side }
    }
    /// The line above it, which stays where it is while the rest scrolls. `at`: on the page.
    fn title(&mut self, cx: &Cx, w: &What, at: Rect) -> Result<()> {
        let l = match self.head.take() {
            Some(l) => l,
            None => {
                let l = cx.gfx.layer()?;
                let (a, r) = (px(self.area, cx.scale), px(at, cx.scale));
                l.visual.SetOffset(Vector3 { X: r.x - a.x, Y: r.y - a.y, Z: 0.0 })?;
                self.whole.Children()?.InsertAtTop(&l.visual)?;
                l
            }
        };
        l.paint(at.w, at.h, cx.scale, |p| views::head(&Ui::new(p, cx.st, cx.ctx), w))?;
        self.head = Some(l);
        Ok(())
    }
    /// The same below it. `low`: what that lies on, `at`: on the page.
    fn below(&mut self, cx: &Cx, low: &ContainerVisual, at: Option<Rect>) -> Result<()> {
        let was = self.tail.take();
        let Some(at) = at else {
            return was.map_or(Ok(()), |t| low.Children()?.Remove(&t.layer.visual));
        };
        let layer = match was {
            Some(t) => t.layer,
            None => {
                let l = cx.gfx.layer()?;
                low.Children()?.InsertAtTop(&l.visual)?;
                l
            }
        };
        let r = px(at, cx.scale);
        glide(&layer.visual, r.x, r.y, None)?;
        self.tail.insert(Tail { layer, size: (at.w, at.h), missed: HashSet::new() }).paint(cx)
    }
    /// Keep in the middle what belongs there. A list that has only just come begins with it.
    fn middle(&mut self, cx: &Cx, w: &What) -> Result<()> {
        let before = std::mem::replace(&mut self.centre, self.out.centre);
        let Some(r) = self.centre.filter(|_| before != self.centre) else { return Ok(()) };
        let to = (r.cy() - self.area.h / 2.0).clamp(0.0, self.limit());
        if to == self.scroll {
            return Ok(());
        }
        (self.scroll, self.way) = (to, None);
        self.paint(cx, w, false)?;
        let spring = cx.motion.follow().filter(|_| before.is_some()).map(|s| Spring::new(s.omega * 0.6, 1.0));
        glide(&self.scroller, 0.0, -(to * cx.scale).round(), spring)?;
        self.mark(cx.scale, spring, 0.0)
    }
    fn moving_pins(&mut self, cx: &Cx, w: &What) -> Result<()> {
        let kids = self.scroller.Children()?;
        let mut old = std::mem::take(&mut self.pins);
        if let Some(d) = cx.st.pin_drag.as_ref().filter(|d| d.folder.is_some() == matches!(w, What::StartFolder(_))) {
            for (i, tile) in d.tiles.iter().enumerate() {
                if i == d.from {
                    continue;
                }
                let Some(&cell) = self.out.pin_cells.get(d.position(i)) else { continue };
                if cell.bottom() < self.scroll - cell.h || cell.y > self.scroll + self.area.h + cell.h {
                    continue;
                }
                let r = px(cell, cx.scale);
                // Once it is let go, the app below has become the folder.
                let new = d.landing.as_ref().filter(|l| l.at == i).and_then(|l| l.was.as_ref());
                let group = d.target == Target::Group(i) || new.is_some();
                let previous = old.remove(new.unwrap_or(tile));
                let fresh = previous.is_none();
                let mut p = match previous {
                    Some(p) => p,
                    None => {
                        let (host, layer) = (cx.gfx.compositor.CreateContainerVisual()?, cx.gfx.layer()?);
                        host.Children()?.InsertAtTop(&layer.visual)?;
                        kids.InsertAtTop(&host)?;
                        let start = px(self.out.pin_cells.get(i).copied().unwrap_or(cell), cx.scale);
                        glide(&host, start.x, start.y, None)?;
                        layer.visual.SetCenterPoint(Vector3 { X: r.w / 2.0, Y: r.h / 2.0, Z: 0.0 })?;
                        Pinned { host, layer, r: start, group: false, fold: None }
                    }
                };
                let same = p.r.w == r.w && p.r.h == r.h && !p.layer.stale();
                match new.unwrap_or(tile) {
                    // What it shows by itself: its name changes with it, and the rest are layers of their own from then on.
                    Tile::App(id) if group != p.group || p.fold.is_some() => {
                        if p.fold.is_none() || !same {
                            if let Some(f) = p.fold.take() {
                                p.host.Children()?.Remove(&f.plate.visual)?;
                                p.host.Children()?.Remove(&f.app.visual)?;
                            }
                            p.fold = Some(Fold::new(cx, &p.host, id, cell)?);
                        }
                        if group != p.group || !same {
                            p.layer.paint(cell.w, cell.h, cx.scale, |p| {
                                let ui = Ui::new(p, cx.st, cx.ctx);
                                match tile {
                                    Tile::Folder(_) => views::start::folder_name(&ui, tile),
                                    Tile::App(_) => views::start::label(&ui, id, group),
                                }
                            })?;
                            fade(&p.layer.visual, Some(0.0), 1.0, cx.motion.content_in(), Duration::ZERO)?;
                            p.fold.as_ref().unwrap().turn(cx.motion, group)?;
                        }
                    }
                    _ => {
                        if fresh || !same {
                            p.layer.paint(cell.w, cell.h, cx.scale, |p| {
                                let ui = Ui::new(p, cx.st, cx.ctx);
                                views::start::paint_tile(&ui, ui.p.area(), tile, None);
                            })?;
                        }
                        // A folder comes towards what is about to go into it.
                        if group != p.group {
                            scale(&p.layer.visual, None, if group { 1.08 } else { 1.0 }, cx.motion.follow(), Duration::ZERO)?;
                        }
                    }
                }
                if p.r != r {
                    glide(&p.host, r.x, r.y, cx.motion.follow())?;
                }
                (p.r, p.group) = (r, group);
                self.pins.insert(tile.clone(), p);
            }
        }
        for p in old.into_values() {
            kids.Remove(&p.host)?;
        }
        Ok(())
    }

    /// Scroll no further than it takes to see all of `r`.
    fn show(&mut self, cx: &Cx, w: &What, r: Rect) -> Result<()> {
        let spring = cx.motion.follow().map(|s| Spring::new(s.omega, 1.0));
        // Clear of the edges, where everything fades. At the top the heading above it comes along.
        const EDGE: f32 = 24.0;
        if r.y < 60.0 {
            self.go(cx, w, 0.0, spring)
        } else if r.y - EDGE < self.scroll {
            self.go(cx, w, r.y - EDGE, spring)
        } else if r.bottom() + EDGE > self.scroll + self.area.h {
            self.go(cx, w, r.bottom() + EDGE - self.area.h, spring)
        } else {
            Ok(())
        }
    }
    fn limit(&self) -> f32 {
        (self.total - self.area.h).max(0.0)
    }
    /// Put the mark on the edge where lines end, as far down as the scrolling has got to. `speed`: of the list, which it goes along with.
    fn mark(&self, k: f32, spring: Option<Spring>, speed: f32) -> Result<()> {
        let (y, h) = self.marked();
        let w = if self.held { 6.0 } else { 3.0 };
        self.thumb.SetSize(Vector2 { X: (w * k).round(), Y: h * k })?;
        let x = if self.rtl { 1.0 } else { self.area.w - w - 1.0 };
        match spring {
            // To the side it only moves when it gets wider, and that is at once.
            Some(s) => push(&self.thumb, y * k, speed * (self.area.h - h) / self.limit().max(1.0) * k, s),
            None => glide(&self.thumb, (x * k).round(), y * k, None),
        }
    }
    /// Where the mark is, and how long.
    fn marked(&self) -> (f32, f32) {
        let h = (self.area.h * self.area.h / self.total.max(1.0)).max(24.0);
        ((self.area.h - h) * self.scroll / self.limit().max(1.0), h)
    }
    fn go(&mut self, cx: &Cx, w: &What, to: f32, spring: Option<Spring>) -> Result<()> {
        let to = to.clamp(0.0, self.limit());
        if to == self.scroll {
            return Ok(());
        }
        let (was, before) = (self.way, self.scroll);
        // Everything from where it is to where it goes will be seen.
        let set_out = |(at, speed)| spring.map(|s| (Instant::now(), at, speed, s));
        self.way = set_out(self.at());
        (self.scroll, self.pushed) = (to, false);
        self.paint(cx, w, false)?;
        // It has gone on meanwhile, and keeps the speed it has by now.
        let now = along(was, before);
        self.way = set_out(now);
        let (y, speed) = (-(to * cx.scale).round(), now.1);
        match spring {
            Some(s) => push(&self.scroller, y, -speed * cx.scale, s)?,
            None => put(&self.scroller, h!("Offset.Y"), y)?,
        }
        self.mark(cx.scale, spring, speed)?;
        self.glimpse(cx)
    }
    /// Go on as fast as a finger has pushed it, slower and slower, and no further than there is.
    fn push(&mut self, cx: &Cx, w: &What, speed: f32) -> Result<()> {
        let was = self.scroll;
        let to = (was + speed * PUSHED).clamp(0.0, self.limit());
        if (to - was).abs() < 1.0 || cx.motion.reduced {
            return Ok(());
        }
        // With this one it neither jerks when the finger lifts nor runs over the end.
        let spring = Spring::new(speed / (to - was), 1.0);
        (self.scroll, self.way, self.pushed) = (to, Some((Instant::now(), was, speed, spring)), true);
        self.paint(cx, w, false)?;
        push(&self.scroller, -(to * cx.scale).round(), -speed * cx.scale, spring)?;
        self.mark(cx.scale, Some(spring), speed)?;
        self.glimpse(cx)
    }
    /// A finger has come down on it. If it is still on its way, it stays where it is.
    fn stop(&mut self, cx: &Cx, w: &What) -> Result<bool> {
        if !self.pushed {
            return Ok(false);
        }
        let at = self.at().0;
        let far = (at - self.scroll).abs() > 2.0;
        if far {
            self.go(cx, w, at, None)?;
        }
        (self.way, self.pushed) = (None, false);
        Ok(far)
    }
    /// Show for a moment where we are.
    fn glimpse(&self, cx: &Cx) -> Result<()> {
        if self.held {
            return Ok(());
        }
        let a = cx.gfx.compositor.CreateScalarKeyFrameAnimation()?;
        for (t, v) in [(0.1, 1.0), (0.6, 1.0), (1.0, 0.0)] {
            a.InsertKeyFrame(t, v)?;
        }
        a.SetDuration(smooth_compose::glass::span(Duration::from_millis(900)))?;
        self.thumb.StartAnimation(h!("Opacity"), &a)
    }
    /// Begin where the page before this one had got to.
    fn resume(&mut self, cx: &Cx, w: &What, at: f32) -> Result<()> {
        (self.scroll, self.way) = (at.clamp(0.0, self.limit()), None);
        self.paint(cx, w, false)?;
        glide(&self.scroller, 0.0, -(self.scroll * cx.scale).round(), None)?;
        self.mark(cx.scale, None, 0.0)
    }
}

/// Two lists in one place: one is pulled out from under what is above them and pushes the other down and out of sight. Both
/// hang on one number, so they never cover each other, and somebody can change their mind at any moment.
struct Drawer {
    window: ContainerVisual,
    /// `p`: how far it is out, from 0 to 1. `h`: how high the place is.
    props: CompositionPropertySet,
    out: Animated,
    open: bool,
    /// In pixels of the page.
    at: Rect,
    /// The list that was pushed out, and how long it can still be seen.
    gone: Option<(Body, Instant)>,
}

impl Drawer {
    fn new(cx: &Cx, page: &ContainerVisual, at: Rect, open: bool) -> Result<Drawer> {
        let c = &cx.gfx.compositor;
        let (window, props) = (c.CreateContainerVisual()?, c.CreatePropertySet()?);
        window.SetClip(&c.CreateInsetClip()?)?;
        page.Children()?.InsertAtTop(&window)?;
        let out = open as u8 as f32;
        props.InsertScalar(h!("p"), out)?;
        let mut d = Drawer { window, props, out: Animated::new(out), open, at: Rect::default(), gone: None };
        d.place(at)?;
        Ok(d)
    }
    fn place(&mut self, at: Rect) -> Result<()> {
        if self.at == at {
            return Ok(());
        }
        self.at = at;
        self.window.SetOffset(Vector3 { X: at.x, Y: at.y, Z: 0.0 })?;
        self.window.SetSize(Vector2 { X: at.w, Y: at.h })?;
        self.props.InsertScalar(h!("h"), at.h)
    }
    /// Take in the list that is on show now. `y`: where it is on the page when nothing moves.
    fn take(&self, list: &ContainerVisual, y: f32) -> Result<()> {
        let (x, y) = (list.Offset()?.X - self.at.x, y - self.at.y);
        list.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
        // The one below is almost gone before it gets to the edge, or it would look cut off.
        let (way, seen) = if self.open { ("(d.p - 1)", "d.p * 1.5 - 0.25") } else { ("d.p", "1 - d.p * 1.5") };
        for (name, e) in [(h!("Offset.Y"), format!("{y} + {way} * d.h")), (h!("Opacity"), format!("Clamp({seen}, 0, 1)"))] {
            let e = self.props.Compositor()?.CreateExpressionAnimationWithExpression(&HSTRING::from(e))?;
            e.SetReferenceParameter(h!("d"), &self.props)?;
            list.StartAnimation(name, &e)?;
        }
        self.window.Children()?.InsertAtTop(list)
    }
    /// Pull it out or push it back, from wherever it is. `shown`: the list that has to go. Returns the one that comes, if it
    /// has not been out of sight yet.
    fn turn(&mut self, cx: &Cx, open: bool, shown: Option<Body>) -> Result<Option<Body>> {
        let (back, now) = (self.gone.take(), Instant::now());
        self.open = open;
        drive(&cx.gfx.compositor, &self.props, h!("p"), &mut self.out, open as u8 as f32, cx.motion.drawer(), now)?;
        // Until less than half a pixel is missing.
        let left = self.out.left(now, 0.5 / self.at.h.max(1.0));
        self.gone = shown.map(|b| (b, now + left));
        self.tick(now);
        Ok(back.map(|b| b.0))
    }
    /// Returns when to call again.
    fn tick(&mut self, now: Instant) -> Option<Instant> {
        if let Some((b, _)) = self.gone.take_if(|g| now >= g.1) {
            b.remove();
        }
        self.gone.as_ref().map(|g| g.1)
    }
}

/// What is on its way out: from where to take it, and when.
type Gone = Vec<(ContainerVisual, Visual, Instant)>;

/// How far around the days they can still be seen, for the mark when it goes a little too far.
const OVER: f32 = 4.0;
/// A week of the calendar.
struct Week {
    /// How many places it is below the first one that was ever shown.
    slot: i64,
    first: Date,
    host: ContainerVisual,
    days: Layer,
}
/// The mark of the chosen day, and the day on it. It has its place on the strip, so it rolls away with its day and comes back
/// with it.
struct Stamp {
    host: ContainerVisual,
    /// The first of the weeks it can go to, and how many there are.
    home: (i64, usize),
    mark: Frame,
    day: Option<(Date, Layer)>,
}
/// The days of the calendar: one long strip of weeks behind a window. From month to month it rolls up and down, and the
/// mark of the chosen day glides over it.
struct Leaves {
    at: Leaf,
    /// Where on the strip its first week is.
    slot: i64,
    window: ContainerVisual,
    strip: ContainerVisual,
    weeks: Vec<Week>,
    stamp: Stamp,
    chosen: Date,
    head: ContainerVisual,
    title: (String, Layer),
    /// When it has stopped, and the weeks that are out of sight can go.
    rests: Option<Instant>,
}
fn paint_part(cx: &Cx, l: &Layer, w: f32, h: f32, view: impl Fn(&mut Ui)) -> Result<()> {
    l.paint(w, h, cx.scale, |p| {
        let mut ui = Ui::new(p, cx.st, cx.ctx);
        view(&mut ui);
        ui.done();
    })
}
impl Leaves {
    /// `below`: what it goes right above.
    fn new(cx: &Cx, root: &ContainerVisual, below: &Visual, at: Leaf) -> Result<Leaves> {
        let c = &cx.gfx.compositor;
        let (window, strip, head) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?, c.CreateContainerVisual()?);
        window.SetClip(&c.CreateInsetClip()?)?;
        window.Children()?.InsertAtTop(&strip)?;
        let title = cx.gfx.layer()?;
        head.Children()?.InsertAtTop(&title.visual)?;
        for v in [&window, &head] {
            root.Children()?.InsertAbove(v, below)?;
        }
        let stamp = Self::stamp(cx, &strip, &at, 0)?;
        let mut new = Leaves { at, slot: 0, window, strip, weeks: vec![], stamp, chosen: cx.st.day, head, title: (String::new(), title), rests: None };
        new.place(cx)?;
        glide(&new.strip, Self::over(cx), new.up(cx), None)?;
        new.fill(cx, 0, at.weeks as i64, false)?;
        new.name(cx, 0.0, &mut vec![])?;
        new.choose(cx, &mut vec![], false)?;
        Ok(new)
    }
    /// From one week to the next. Whole pixels, or some of them would be blurred.
    fn pitch(cx: &Cx) -> f32 {
        (views::home::WEEK * cx.scale).round()
    }
    fn over(cx: &Cx) -> f32 {
        (OVER * cx.scale).round()
    }
    /// Where the strip has to be for the leaf to be in the window.
    fn up(&self, cx: &Cx) -> f32 {
        Self::over(cx) - self.slot as f32 * Self::pitch(cx)
    }
    fn stamp(cx: &Cx, strip: &ContainerVisual, at: &Leaf, slot: i64) -> Result<Stamp> {
        let (a, over) = (px(at.area, cx.scale), Self::over(cx));
        let host = cx.gfx.compositor.CreateContainerVisual()?;
        host.SetOffset(Vector3 { X: 0.0, Y: slot as f32 * Self::pitch(cx), Z: 0.0 })?;
        let mark = Frame::new(cx.gfx, (a.w + 2.0 * over, a.h + 2.0 * over), 0.0, cx.st.pal.accent)?;
        mark.visual.SetOffset(Vector3 { X: -over, Y: -over, Z: 0.0 })?;
        host.Children()?.InsertAtTop(&mark.visual)?;
        strip.Children()?.InsertAtTop(&host)?;
        Ok(Stamp { host, home: (slot, at.weeks), mark, day: None })
    }
    /// The buttons beside the title come and go, and what is above it can become larger.
    fn place(&self, cx: &Cx) -> Result<()> {
        let (a, t, over) = (px(self.at.area, cx.scale), px(self.at.title, cx.scale), Self::over(cx));
        self.window.SetOffset(Vector3 { X: a.x - over, Y: a.y - over, Z: 0.0 })?;
        self.window.SetSize(Vector2 { X: a.w + 2.0 * over, Y: a.h + 2.0 * over })?;
        self.head.SetOffset(Vector3 { X: t.x, Y: t.y, Z: 0.0 })
    }
    /// See to it that there is a week at each place from `from` to `to`. `soft`: in sight, so it must not simply be there.
    fn fill(&mut self, cx: &Cx, from: i64, to: i64, soft: bool) -> Result<()> {
        let (r, at) = (self.at.row(0), self.at);
        for slot in from..to {
            let first = at.first.add((slot - self.slot) * 7);
            if let Some(k) = self.weeks.iter().position(|w| w.slot == slot) {
                if self.weeks[k].first == first {
                    continue;
                }
                let _ = self.strip.Children()?.Remove(&self.weeks.remove(k).host);
            }
            let (host, days) = (cx.gfx.compositor.CreateContainerVisual()?, cx.gfx.layer()?);
            glide(&host, 0.0, slot as f32 * Self::pitch(cx), None)?;
            host.Children()?.InsertAtTop(&days.visual)?;
            self.strip.Children()?.InsertAtBottom(&host)?;
            paint_part(cx, &days, r.w, r.h, |ui| views::home::leaf_week(ui, &at, first))?;
            if soft {
                fade(&host, Some(0.0), 1.0, cx.motion.content_in(), Duration::ZERO)?;
            }
            self.weeks.push(Week { slot, first, host, days });
        }
        Ok(())
    }
    /// Write what it is called. `from`: how far away the new name starts when it is another one.
    fn name(&mut self, cx: &Cx, from: f32, gone: &mut Gone) -> Result<()> {
        let (at, name) = (self.at, cx.st.month_year(cx.st.on_show()));
        let (time, on) = (cx.motion.content_in(), cx.motion.roll());
        if from != 0.0 && self.title.0 != name {
            let new = cx.gfx.layer()?;
            self.head.Children()?.InsertAtTop(&new.visual)?;
            fade(&new.visual, Some(0.0), 1.0, time, Duration::ZERO)?;
            go(&new.visual, h!("Offset.Y"), on.map(|_| from), 0.0, on, Duration::ZERO)?;
            let old = std::mem::replace(&mut self.title.1, new);
            fade(&old.visual, None, 0.0, cx.motion.content_out(), Duration::ZERO)?;
            go(&old.visual, h!("Offset.Y"), None, -from, on, Duration::ZERO)?;
            gone.push((self.head.clone(), old.visual.cast()?, Instant::now() + cx.motion.content_out()));
        }
        self.title.0 = name;
        paint_part(cx, &self.title.1, at.title.w, at.title.h, |ui| views::home::leaf_title(ui, &at))
    }
    /// The same days, but another one of them may be chosen, or there is something else to do on them.
    fn stay(&mut self, cx: &Cx, at: Leaf, gone: &mut Gone) -> Result<()> {
        let was = std::mem::replace(&mut self.at, at);
        self.place(cx)?;
        let r = at.row(0);
        for w in &self.weeks {
            paint_part(cx, &w.days, r.w, r.h, |ui| views::home::leaf_week(ui, &at, w.first))?;
        }
        self.name(cx, 0.0, gone)?;
        let other = std::mem::replace(&mut self.chosen, cx.st.day) != cx.st.day;
        let sized = (was.area.w, was.area.h) != (at.area.w, at.area.h);
        if sized || other && self.stamp.home != (self.slot, at.weeks) {
            self.renew(cx)?;
            if let Some(from) = was.chosen.filter(|_| other && !sized) {
                // It sets out from the day before.
                self.mark(cx, from.offset(at.area.x - was.area.x, at.area.y - was.area.y), None)?;
            }
        }
        if !other && !sized {
            // It is where it was, in sight or not.
            let cell = self.stamp.day.as_ref().zip(at.chosen);
            return cell.map_or(Ok(()), |((_, l), r)| paint_part(cx, l, r.w, r.h, views::home::leaf_day));
        }
        let from_afar = was.chosen.is_none();
        self.choose(cx, gone, !sized && !from_afar)?;
        if from_afar && !sized {
            self.press(cx, Duration::ZERO)?;
        }
        Ok(())
    }
    /// A mark for the place where the leaf is now, instead of the old one.
    fn renew(&mut self, cx: &Cx) -> Result<()> {
        let new = Self::stamp(cx, &self.strip, &self.at, self.slot)?;
        let old = std::mem::replace(&mut self.stamp, new);
        self.strip.Children()?.Remove(&old.host)
    }
    /// Roll to other days.
    fn turn(&mut self, cx: &Cx, at: Leaf, gone: &mut Gone) -> Result<()> {
        let m = cx.motion;
        let (was, from) = (std::mem::replace(&mut self.at, at), self.slot);
        let near = was.weeks_to(&at);
        let way = if at.first < was.first { -1 } else { 1 };
        // What is far away comes right after what is there.
        self.slot += near.unwrap_or(way * (was.weeks.max(at.weeks) as i64 + 1));
        self.place(cx)?;
        let (start, end) = (self.slot, self.slot + at.weeks as i64);
        // Who turns on and on leaves many weeks behind.
        const NEAR: i64 = 16;
        for w in self.weeks.extract_if(.., |w| w.slot < start.min(from) - NEAR || w.slot > end.max(from) + NEAR) {
            self.strip.Children()?.Remove(&w.host)?;
        }
        // Other days are those of the month now.
        let r = at.row(0);
        for w in &mut self.weeks {
            let other = was.outside(w.first) != at.outside(w.first);
            if !other && !(start..end).contains(&w.slot) {
                continue;
            }
            if other {
                let new = cx.gfx.layer()?;
                w.host.Children()?.InsertAtTop(&new.visual)?;
                fade(&new.visual, Some(0.0), 1.0, m.content_in(), Duration::ZERO)?;
                let old = std::mem::replace(&mut w.days, new);
                fade(&old.visual, None, 0.0, m.content_in(), Duration::ZERO)?;
                gone.push((w.host.clone(), old.visual.cast()?, Instant::now() + m.content_in()));
            }
            paint_part(cx, &w.days, r.w, r.h, |ui| views::home::leaf_week(ui, &at, w.first))?;
        }
        match near {
            // Also what comes by on the way.
            Some(_) => self.fill(cx, start.min(from), end.max(from + was.weeks as i64), was.whole != at.whole)?,
            None => self.fill(cx, start, end, false)?,
        }
        glide(&self.strip, Self::over(cx), self.up(cx), m.roll())?;
        self.rests = Some(Instant::now() + m.rolls());
        self.name(cx, way as f32 * (14.0 * cx.scale).round(), gone)?;
        let other = std::mem::replace(&mut self.chosen, cx.st.day) != cx.st.day;
        if near.is_some() && !other {
            // The days are only looked through: the mark stays on its own, and comes into sight with it.
            if self.stamp.day.is_none() && at.chosen.is_some() {
                self.renew(cx)?;
                self.choose(cx, gone, false)?;
            }
            return Ok(());
        }
        // The old one rolls away with its day.
        let new = Self::stamp(cx, &self.strip, &at, self.slot)?;
        let old = std::mem::replace(&mut self.stamp, new);
        fade(&old.host, None, 0.0, m.content_in(), Duration::ZERO)?;
        gone.push((self.strip.clone(), old.host.cast()?, Instant::now() + m.content_in()));
        self.choose(cx, gone, false)?;
        if other {
            self.press(cx, m.content_in())?;
        }
        Ok(())
    }
    /// Bring the mark to a cell of the leaf.
    fn mark(&self, cx: &Cx, cell: Rect, on: Option<Spring>) -> Result<()> {
        let (k, over) = (cx.scale, Self::over(cx));
        let a = px(self.at.area, k);
        let q = px(cell.center(views::home::DAY, views::home::DAY), k).offset(over - a.x, over - a.y);
        self.stamp.mark.go(q, 12.0 * k, on, Duration::ZERO)
    }
    /// Put the mark on the chosen day.
    fn choose(&mut self, cx: &Cx, gone: &mut Gone, glides: bool) -> Result<()> {
        let Some(cell) = self.at.chosen else { return Ok(()) };
        self.mark(cx, cell, cx.motion.panel().filter(|_| glides))?;
        let a = px(self.at.area, cx.scale);
        let r = px(cell, cx.scale).offset(-a.x, -a.y);
        let out = cx.motion.content_out();
        let s = &mut self.stamp;
        if let Some((_, old)) = s.day.take_if(|d| d.0 != cx.st.day) {
            fade(&old.visual, None, 0.0, out, Duration::ZERO)?;
            gone.push((s.host.clone(), old.visual.cast()?, Instant::now() + out));
        }
        if s.day.is_none() {
            let l = cx.gfx.layer()?;
            glide(&l.visual, r.x, r.y, None)?;
            s.host.Children()?.InsertAtTop(&l.visual)?;
            if glides {
                // Not before the mark is there: on it the day is written in another colour.
                fade(&l.visual, Some(0.0), 1.0, cx.motion.content_in(), out)?;
            }
            s.day = Some((cx.st.day, l));
        }
        s.day.as_ref().map_or(Ok(()), |(_, l)| paint_part(cx, l, cell.w, cell.h, views::home::leaf_day))
    }
    /// The mark is only put on its day after that time.
    fn press(&self, cx: &Cx, after: Duration) -> Result<()> {
        let Some(cell) = self.at.chosen else { return Ok(()) };
        let (m, c) = (cx.motion, cell.offset(-self.at.area.x, -self.at.area.y).center_point());
        self.stamp.host.SetCenterPoint(Vector3 { X: c.0 * cx.scale, Y: c.1 * cx.scale, Z: 0.0 })?;
        fade(&self.stamp.host, Some(0.0), 1.0, m.content_in(), after)?;
        scale(&self.stamp.host, m.bounce().map(|_| 0.6), 1.0, m.bounce(), after)
    }
    /// The panel opens: one week after the other comes up into its place.
    fn come(&self, cx: &Cx) -> Result<()> {
        let (m, on) = (cx.motion, cx.motion.panel());
        for w in &self.weeks {
            let (y, after) = (w.slot as f32 * Self::pitch(cx), m.turning(w.slot.max(0) as usize));
            fade(&w.host, Some(0.0), 1.0, m.content_in().mul_f32(1.4), after)?;
            go(&w.host, h!("Offset.Y"), on.map(|_| y + 14.0 * cx.scale), y, on, after)?;
        }
        self.press(cx, m.turning(self.weeks.len()) + m.content_out())
    }
    /// Let go of the weeks that have rolled out of sight. Returns when to call again.
    fn tick(&mut self, now: Instant) -> Option<Instant> {
        let t = self.rests?;
        if now < t {
            return Some(t);
        }
        self.rests = None;
        let shown = self.slot..self.slot + self.at.weeks as i64;
        for w in self.weeks.extract_if(.., |w| !shown.contains(&w.slot)) {
            let _ = self.strip.Children().and_then(|c| c.Remove(&w.host));
        }
        None
    }
}

/// A sprite on screen. A picture has two parts: the outer one glides to its place and grows under
/// the pointer, the picture inside gives way and hops.
struct Live {
    sprite: Sprite,
    pic: Option<(ContainerVisual, Layer)>,
    dot: Option<Frame>,
    /// On the picture, and a part of it, so it grows and hops along. Painted apart, for it reaches over the edge.
    badge: Option<Layer>,
}
impl Live {
    fn wear(&mut self, cx: &Cx, s: &Sprite) -> Result<()> {
        let Some((_, l)) = &self.pic else { return Ok(()) };
        let Some(b) = &s.badge else {
            return self.badge.take().map_or(Ok(()), |old| l.visual.Children()?.Remove(&old.visual));
        };
        let new = self.badge.is_none();
        if new {
            let v = cx.gfx.layer()?;
            l.visual.Children()?.InsertAtTop(&v.visual)?;
            self.badge = Some(v);
        }
        let Some(v) = &self.badge else { return Ok(()) };
        if new || self.sprite.badge != s.badge || self.sprite.r.w != s.r.w || v.stale() {
            let (k, at) = (cx.scale, b.place(s.r));
            v.paint(at.w, at.h, k * 2.0, |p| b.draw(p, p.area()))?;
            v.stretch()?;
            v.visual.SetSize(Vector2 { X: at.w * k, Y: at.h * k })?;
            v.visual.SetOffset(Vector3 { X: ((at.x - s.r.x) * k).round(), Y: ((at.y - s.r.y) * k).round(), Z: 0.0 })?;
        }
        Ok(())
    }
}

/// What a finger does to a list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pull {
    /// It has come down.
    Stop,
    By(f32),
    /// Lifted while it was moving this fast.
    Push(f32),
}

/// What can happen to a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Poke {
    Down,
    Up,
    /// So many units high.
    Hop(f32),
    Dip,
}
/// How far a hop goes when something opens, and when it only comes to the front.
pub const LEAP: f32 = 15.0;
pub const STEP: f32 = 6.0;

/// A part of the pill that has a place of its own. There is one of each kind.
struct Held {
    kind: std::mem::Discriminant<Bit>,
    host: ContainerVisual,
    layer: Layer,
    look: String,
    w: f32,
}

/// One content of the glass. Another panel is a new page fading in; another list under the
/// same chrome keeps this page and cross-fades only the list.
pub struct Page {
    root: ContainerVisual,
    above: ContainerVisual,
    chrome: Layer,
    /// Holds what belongs to the lower edge when the page is pulled taller, and the part of the chrome there.
    low: Option<(ContainerVisual, Layer)>,
    /// Is that so just now? Otherwise all of it is tied to the point that stays.
    apart: Cell<bool>,
    /// The mark at the edge it can be pulled by, and whether that is the lower one.
    grip: Option<(Layer, bool)>,
    /// Pictures that were not there when that was painted.
    missed: HashSet<String>,
    size: Rect,
    body: Option<Body>,
    /// What that lies in, where it takes turns with another one.
    drawer: Option<Drawer>,
    /// The list of the day, which scrolls apart from the other one.
    day: Option<Body>,
    leaves: Option<Leaves>,
    /// It only takes the place of the same page, so nothing is to come in.
    again: bool,
    /// How the glass around it moves and grows.
    with: Option<Spring>,
    hover: Option<Frame>,
    ring: Option<Frame>,
    focus: Option<Frame>,
    caret: Option<Caret>,
    wave: Option<(Rect, Color, Wave)>,
    marquee: Option<(Rect, String, Marquee)>,
    verse: Option<(Rect, String, Verse)>,
    /// Holds what glides when the page becomes larger or smaller: places on it count from the point that stays where it is,
    /// so nothing on it jumps.
    still: ContainerVisual,
    rest: (f32, f32),
    pieces: Vec<Held>,
    sprites: HashMap<String, Live>,
    gone: Gone,
    turned: bool,
    /// Follows the pointer, so it is not told where to be.
    pub held: Option<String>,
    pub out: Out,
}

/// Live window pictures are drawn above our visuals, so a gliding ring would pass behind them.
fn ring_spring(follow: Option<Spring>, has_thumbs: bool) -> Option<Spring> {
    follow.filter(|_| !has_thumbs)
}

impl Page {
    fn new(cx: &Cx, glass: &Glass) -> Result<Page> {
        let c = &cx.gfx.compositor;
        let (root, above) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?);
        let chrome = cx.gfx.layer()?;
        root.Children()?.InsertAtTop(&chrome.visual)?;
        let still = c.CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&still)?;
        glass.content.Children()?.InsertAtTop(&root)?;
        glass.above.Children()?.InsertAtTop(&above)?;
        Ok(Page {
            root,
            above,
            chrome,
            low: None,
            apart: Cell::new(false),
            grip: None,
            missed: HashSet::new(),
            size: Rect::default(),
            body: None,
            drawer: None,
            day: None,
            leaves: None,
            again: false,
            with: None,
            hover: None,
            ring: None,
            focus: None,
            caret: None,
            wave: None,
            marquee: None,
            verse: None,
            still,
            rest: (0.0, 0.0),
            pieces: vec![],
            sprites: HashMap::new(),
            gone: vec![],
            turned: false,
            held: None,
            out: Out::default(),
        })
    }

    fn drop_part(&self, v: &impl Interface) {
        if let Ok(v) = v.cast::<Visual>() {
            let _ = self.root.Children().and_then(|c| c.Remove(&v));
        }
    }

    /// The scrolled part a place is in.
    fn part(&self, p: Place) -> Option<&Body> {
        match p {
            Place::Chrome(_) => None,
            Place::Body(_) => self.body.as_ref(),
            Place::Day(_) => self.day.as_ref(),
        }
    }
    /// Put a scrolled part where the chrome has left room for it. It stays where it was scrolled to,
    /// unless it shows something else now.
    fn lay(&mut self, cx: &Cx, w: &What, was: Option<Body>, room: Option<(Rect, f32)>, day: Option<Date>, swap: bool) -> Result<Option<Body>> {
        let Some((area, total)) = room else {
            match was {
                Some(b) if swap || b.day.is_some() => self.retire(cx, b, 0.0)?,
                Some(b) => b.remove(),
                None => {}
            }
            return Ok(None);
        };
        let mut b = match was {
            Some(b) if !swap && b.area == area && b.total == total && b.day == day => b,
            was => {
                let mut b = Body::new(cx, &self.root, self.drawer.as_ref().filter(|_| day.is_none()), area, total, day)?;
                if swap {
                    b.scroll = 0.0;
                    let side = views::side(cx.st, w);
                    if let Some((low, _)) = &self.low {
                        b.below(cx, low, self.out.tail)?;
                    }
                    b.come(cx, side)?;
                    if let Some(old) = was {
                        self.retire(cx, old, side)?;
                    }
                } else if let Some(mut old) = was {
                    b.tail = old.tail.take();
                    // What moves there goes on, although the list has become shorter.
                    for (t, p) in std::mem::take(&mut old.pins) {
                        old.scroller.Children()?.Remove(&p.host)?;
                        b.scroller.Children()?.InsertAtTop(&p.host)?;
                        b.pins.insert(t, p);
                    }
                    b.scroll = if old.day == day { old.scroll.clamp(0.0, b.limit()) } else { 0.0 };
                    // There is room for more of it now, which comes down from above.
                    let from = Some(old.scroll).filter(|s| *s != b.scroll && *w == What::Start && old.day == day);
                    if old.day == day {
                        old.remove();
                    } else {
                        self.retire(cx, old, 0.0)?;
                    }
                    let on = self.with.filter(|_| from.is_some());
                    b.way = from.zip(on).map(|(s, on)| (Instant::now(), s, 0.0, on));
                    glide(&b.scroller, 0.0, -(from.unwrap_or(b.scroll) * cx.scale).round(), None)?;
                    if from.is_some() {
                        go(&b.scroller, h!("Offset.Y"), from.map(|s| -(s * cx.scale).round()), -(b.scroll * cx.scale).round(), on, Duration::ZERO)?;
                    }
                }
                // It must be in its place before it is seen for the first time.
                b.mark(cx.scale, None, 0.0)?;
                if *w == What::Start && b.limit() > 0.0 {
                    // Nothing is cut off there, so one would not know that there is more.
                    b.glimpse(cx)?;
                }
                b
            }
        };
        // A bubble has come or gone, somebody writes, the list of apps was read again: mostly nothing here is different.
        let stamp = views::stamp(cx.st, w);
        let same = stamp.is_some() && b.stamp == stamp && !b.strips.is_empty() && b.strips.values().map(|s| &s.0).chain(&b.head).chain(b.tail.iter().map(|t| &t.layer)).all(|l| !l.stale());
        b.stamp = stamp;
        if let Some(at) = self.out.head.filter(|_| day.is_none() && !same) {
            b.title(cx, w, at)?;
        }
        if let Some((low, _)) = self.low.as_ref().filter(|_| day.is_none() && !same && !swap) {
            b.below(cx, low, self.out.tail)?;
        }
        if same {
            b.fill_in(cx, w)?;
        }
        b.paint(cx, w, !same)?;
        b.middle(cx, w)?;
        Ok(Some(b))
    }

    /// Paint what stays at the lower edge, and tie it to that.
    fn bottom(&mut self, cx: &Cx, glass: &Glass, sized: bool) -> Result<()> {
        let Some(at) = self.out.foot else { return Ok(()) };
        if self.low.is_none() {
            let (low, l) = (cx.gfx.compositor.CreateContainerVisual()?, cx.gfx.layer()?);
            low.Children()?.InsertAtTop(&l.visual)?;
            self.root.Children()?.InsertAtTop(&low)?;
            self.low = Some((low, l));
        }
        let (low, l) = self.low.as_ref().unwrap();
        let r = px(at, cx.scale);
        glide(&l.visual, r.x, r.y, None)?;
        l.paint(at.w, at.h, cx.scale, |p| views::foot(&Ui::new(p, cx.st, cx.ctx)))?;
        if self.apart.get() && sized {
            glass.lag(low, h!("Offset.Y"), self.size.h, 1)?;
        }
        self.place_grip(cx.scale)
    }
    /// Tie all of it to the point that stays while the glass grows, as it was before it was pulled. Nothing moves, since the
    /// glass is as large as the page.
    fn join(&self, glass: &Glass) -> Result<()> {
        if !self.apart.replace(false) {
            return Ok(());
        }
        glass.pin(&self.root, self.size.w, self.size.h)?;
        if let Some((low, _)) = &self.low {
            put(low, h!("Offset.Y"), 0.0)?;
        }
        self.body.as_ref().map_or(Ok(()), |b| put(&b.window, h!("BottomInset"), 0.0))
    }
    /// The pointer is where the page can be pulled, at the lower edge or at the upper one, or no longer.
    pub fn grip(&mut self, cx: &Cx, lower: Option<bool>) -> Result<()> {
        let Some(lower) = lower else {
            return self.grip.as_ref().map_or(Ok(()), |(l, _)| fade(&l.visual, None, 0.0, cx.motion.content_out(), Duration::ZERO));
        };
        if self.grip.is_none() {
            let l = cx.gfx.layer()?;
            l.paint(GRIPS.0, GRIPS.1, cx.scale, |p| p.fill(p.area(), GRIPS.1 / 2.0, cx.st.pal.faint))?;
            self.root.Children()?.InsertAtTop(&l.visual)?;
            fade(&l.visual, None, 0.0, Duration::ZERO, Duration::ZERO)?;
            self.grip = Some((l, lower));
        }
        let Some((l, side)) = &mut self.grip else { return Ok(()) };
        *side = lower;
        fade(&l.visual, None, 1.0, cx.motion.content_in(), Duration::ZERO)?;
        self.place_grip(cx.scale)
    }
    fn place_grip(&self, k: f32) -> Result<()> {
        let Some((l, lower)) = &self.grip else { return Ok(()) };
        let y = if *lower { self.size.h - (GRIPS.1 + 6.0) * k } else { 6.0 * k };
        glide(&l.visual, ((self.size.w - GRIPS.0 * k) / 2.0).round(), y.round(), None)
    }

    /// The list that was there fades out under the new one, then goes. `side`: where that comes from.
    fn retire(&mut self, cx: &Cx, old: Body, side: f32) -> Result<()> {
        let out = old.part(cx, side)?;
        self.gone.push((self.root.clone(), old.whole.cast()?, Instant::now() + out));
        if let Some(((low, _), t)) = self.low.as_ref().zip(old.tail.as_ref()) {
            self.gone.push((low.clone(), t.layer.visual.cast()?, Instant::now() + out));
        }
        Ok(())
    }

    /// `at`: the glass' target in units of the interface. `swap`: another list under the same
    /// chrome, so the list cross-fades and starts at its top, however alike the two lists are.
    fn paint(&mut self, cx: &Cx, glass: &Glass, w: &What, at: Rect, swap: bool) -> Result<()> {
        let k = cx.scale;
        let (p, was) = (px(at, k), self.size);
        let sized = (p.w, p.h) != (was.w, was.h);
        // The same way as the glass around it.
        let on = self.with.filter(|_| was.w > 0.0);
        let pill = *w == What::Island(Island::Pill);
        let lit = pill && self.hover.as_ref().and_then(|f| f.at()).is_some_and(|r| (r.w, r.h) == (was.w, was.h));
        let (ax, ay) = glass.anchor();
        if self.rest != (p.w * ax, p.h * ay) {
            self.rest = (p.w * ax, p.h * ay);
            self.still.SetOffset(Vector3 { X: self.rest.0, Y: self.rest.1, Z: 0.0 })?;
        }
        let (wider, higher) = if was.w > 0.0 { (p.w - was.w, p.h - was.h) } else { (0.0, 0.0) };
        if sized {
            self.size = p;
            self.apart.set(*w == What::Start && was.w > 0.0);
            if self.apart.get() {
                glass.hang(&self.root, p.w, p.h)?;
            } else {
                glass.pin(&self.root, p.w, p.h)?;
            }
            glass.pin(&self.above, p.w, p.h)?;
            // These are as large as the page.
            for f in [self.hover.take(), self.ring.take(), self.focus.take()].into_iter().flatten() {
                self.drop_part(&f.visual);
            }
        }
        // An island a little different: only what is new on it changes. What is in both has a place of its own, see `settle`.
        let soft = swap && matches!(w, What::Island(_)) && !cx.motion.content_in().is_zero();
        if soft {
            let new = cx.gfx.layer()?;
            self.root.Children()?.InsertAbove(&new.visual, &self.chrome.visual)?;
            let old = std::mem::replace(&mut self.chrome, new);
            Self::soften(cx, &self.chrome.visual)?;
            glide(&old.visual, wider * ax, higher * ay, None)?;
            self.part_out(cx, self.root.clone(), old.visual.cast()?, true)?;
        }
        let mut out = Out::default();
        cx.st.missed.borrow_mut().clear();
        self.chrome.paint(at.w, at.h, k, |p| {
            let mut ui = Ui::new(p, cx.st, cx.ctx);
            views::draw(&mut ui, w);
            out = ui.done();
        })?;
        self.out = out;
        self.bottom(cx, glass, sized)?;
        self.missed = cx.st.missed.take();
        if sized && pill && !self.out.pieces.is_empty() {
            // What has no place of its own is at the end or at the lower edge, and stays there.
            let from = (if cx.st.rtl { wider * ax } else { -wider * (1.0 - ax) }, -higher * (1.0 - ay));
            // Something new only appears, where it belongs.
            let moves = on.filter(|_| !soft);
            for (side, from) in [(h!("Offset.X"), from.0), (h!("Offset.Y"), from.1)] {
                go(&self.chrome.visual, side, moves.map(|_| from), 0.0, moves, Duration::ZERO)?;
            }
        }
        self.parts(cx, soft, on)?;
        self.sprites(cx)?;
        let (mut body, day) = (self.body.take(), self.day.take());
        if let Some((at, open)) = self.out.drawer {
            let at = px(at, k);
            match &mut self.drawer {
                Some(d) => {
                    d.place(at)?;
                    if d.open != open {
                        body = d.turn(cx, open, body)?;
                    }
                }
                None => self.drawer = Some(Drawer::new(cx, &self.root, at, open)?),
            }
        }
        // In a drawer they change places by themselves.
        self.body = self.lay(cx, w, body, self.out.body, None, swap && self.drawer.is_none())?;
        if let Some(b) = self.body.as_ref().filter(|_| self.apart.get()) {
            // Until there is room for all of it, it ends above what is at the lower edge.
            glass.lag(&b.window, h!("BottomInset"), p.h, -1)?;
        }
        let listed = day.as_ref().map(|b| b.day);
        self.day = self.lay(cx, w, day, self.out.day, Some(cx.st.day), false)?;
        if let Some(b) = self.day.as_ref().filter(|b| listed != Some(b.day)) {
            match &self.leaves {
                Some(_) => b.rise(cx, cx.motion.content_out())?,
                // It comes last, below the days.
                None if !self.again => b.rise(cx, cx.motion.turning(self.out.leaf.map_or(0, |l| l.weeks)))?,
                None => {}
            }
        }
        self.leaf(cx)?;
        self.again = false;
        if swap {
            // Places have new numbers: no frame may stay on the place it had.
            self.hover(cx, None)?;
            self.focus(cx, w, None)?;
        } else if sized && lit {
            // The pointer has not moved, and the whole of the pill is still under it.
            self.hover(cx, Some(Place::Chrome(0)))?;
        }
        Ok(())
    }

    /// Show the days of the calendar that are asked for.
    fn leaf(&mut self, cx: &Cx) -> Result<()> {
        let Some(at) = self.out.leaf else {
            if let Some(l) = self.leaves.take() {
                self.drop_part(&l.window);
                self.drop_part(&l.head);
            }
            return Ok(());
        };
        if let Some(l) = &mut self.leaves {
            return if l.at.same(&at) { l.stay(cx, at, &mut self.gone) } else { l.turn(cx, at, &mut self.gone) };
        }
        // The light of the pointer stays under the days.
        let below: Visual = match &self.hover {
            Some(f) => f.visual.cast()?,
            None => self.chrome.visual.cast()?,
        };
        let new = Leaves::new(cx, &self.root, &below, at)?;
        if !self.again {
            new.come(cx)?;
        }
        self.leaves = Some(new);
        Ok(())
    }

    /// Something else is said in the pill: it comes when what was there is almost gone, or one could read both at once.
    fn soften(cx: &Cx, v: &impl Interface) -> Result<()> {
        fade(v, Some(0.0), 1.0, cx.motion.content_in(), cx.motion.content_out().mul_f32(0.6))
    }
    /// Take a part away. `soft`: while another one comes in its place.
    fn part_out(&mut self, cx: &Cx, host: ContainerVisual, v: Visual, soft: bool) -> Result<()> {
        if !soft {
            return host.Children()?.Remove(&v);
        }
        let time = cx.motion.content_out();
        fade(&v, None, 0.0, time, Duration::ZERO)?;
        self.gone.push((host, v, Instant::now() + time));
        Ok(())
    }

    /// Bring the parts that have places of their own there.
    fn settle(&mut self, cx: &Cx, soft: bool, on: Option<Spring>) -> Result<()> {
        let (time, k) = (cx.motion.content_in(), cx.scale);
        let mut was = std::mem::take(&mut self.pieces);
        for x in &self.out.pieces {
            let (kind, look) = (std::mem::discriminant(&x.shows), views::piece_look(cx.st, &x.shows));
            let r = px(x.r, k).offset(-self.rest.0, -self.rest.1);
            let at = was.iter().position(|h| h.kind == kind);
            let mut h = match at {
                Some(i) => {
                    let h = was.remove(i);
                    // The middle of a text stays where it is, however wide its place is.
                    if matches!(x.shows, Bit::Words(_)) && h.w != r.w {
                        put(&h.host, h!("Offset.X"), r.x)?;
                    } else {
                        go(&h.host, h!("Offset.X"), None, r.x, on, Duration::ZERO)?;
                    }
                    go(&h.host, h!("Offset.Y"), None, r.y, on, Duration::ZERO)?;
                    h
                }
                None => {
                    let (host, layer) = (cx.gfx.compositor.CreateContainerVisual()?, cx.gfx.layer()?);
                    glide(&host, r.x, r.y, None)?;
                    host.Children()?.InsertAtTop(&layer.visual)?;
                    self.still.Children()?.InsertAtTop(&host)?;
                    host.SetCenterPoint(Vector3 { X: r.w / 2.0, Y: r.h / 2.0, Z: 0.0 })?;
                    if soft && matches!(x.shows, Bit::Words(_)) {
                        Self::soften(cx, &host)?;
                    } else if soft {
                        fade(&host, Some(0.0), 1.0, time, Duration::ZERO)?;
                        scale(&host, cx.motion.bounce().map(|_| 0.5), 1.0, cx.motion.bounce(), Duration::ZERO)?;
                    }
                    Held { kind, host, layer, look: look.clone(), w: r.w }
                }
            };
            if h.look != look && !time.is_zero() {
                let new = cx.gfx.layer()?;
                h.host.Children()?.InsertAtTop(&new.visual)?;
                let old = std::mem::replace(&mut h.layer, new).visual;
                if matches!(x.shows, Bit::Words(_)) {
                    Self::soften(cx, &h.layer.visual)?;
                    let out = cx.motion.content_out();
                    fade(&old, None, 0.0, out, Duration::ZERO)?;
                    self.gone.push((h.host.clone(), old.cast()?, Instant::now() + out));
                } else {
                    // One picture in the place of another.
                    fade(&h.layer.visual, Some(0.0), 1.0, time, Duration::ZERO)?;
                    fade(&old, None, 0.0, time, Duration::ZERO)?;
                    self.gone.push((h.host.clone(), old.cast()?, Instant::now() + time));
                }
            }
            (h.look, h.w) = (look, r.w);
            paint_part(cx, &h.layer, x.r.w, x.r.h, |ui| views::piece(ui, &x.shows))?;
            self.pieces.push(h);
        }
        for h in was {
            if soft && h.kind != std::mem::discriminant(&Bit::Words(String::new())) {
                scale(&h.host, None, 0.5, cx.motion.retreat(), Duration::ZERO)?;
            }
            self.part_out(cx, self.still.clone(), h.host.cast()?, soft)?;
        }
        Ok(())
    }

    /// `on`: how those move that have a place of their own.
    fn parts(&mut self, cx: &Cx, soft: bool, on: Option<Spring>) -> Result<()> {
        let (k, pal, kids) = (cx.scale, &cx.st.pal, self.root.Children()?);
        let area = (self.size.w, self.size.h);
        let (still, rest) = (self.still.clone(), self.rest);
        let own = |r: Rect| px(r, k).offset(-rest.0, -rest.1);
        match self.out.ring {
            Some((r, q)) => {
                if self.ring.is_none() {
                    let f = Frame::new(cx.gfx, area, (2.0 * k).round(), pal.accent)?;
                    kids.InsertAtTop(&f.visual)?;
                    self.ring = Some(f);
                }
                let spring = ring_spring(cx.motion.follow(), !self.out.thumbs.is_empty());
                self.ring.as_ref().unwrap().go(px(r, k), q * k, spring, Duration::ZERO)?;
            }
            None => {
                if let Some(f) = self.ring.take() {
                    self.drop_part(&f.visual);
                }
            }
        }
        match self.out.wave {
            Some((r, c)) => {
                let r = own(r);
                match &mut self.wave {
                    Some((at, col, w)) if (at.w, at.h) == (r.w, r.h) => {
                        if *at != r {
                            *at = r;
                            glide(&w.visual, r.x, r.y, on)?;
                        }
                        if *col != c {
                            *col = c;
                            w.color(cx.gfx, c)?;
                        }
                    }
                    _ => {
                        if let Some(w) = self.wave.take() {
                            self.part_out(cx, still.clone(), w.2.visual.cast()?, soft)?;
                        }
                        let w = Wave::new(cx.gfx, r, c)?;
                        if soft {
                            Self::soften(cx, &w.visual)?;
                        }
                        still.Children()?.InsertAtTop(&w.visual)?;
                        self.wave = Some((r, c, w));
                    }
                }
            }
            None => {
                if let Some(w) = self.wave.take() {
                    self.part_out(cx, still.clone(), w.2.visual.cast()?, soft)?;
                }
            }
        }
        match self.out.marquee.clone() {
            Some((r, t, s)) => {
                let r = px(r, k);
                if self.marquee.as_ref().is_none_or(|m| m.0 != r || m.1 != t) {
                    if let Some(m) = self.marquee.take() {
                        self.part_out(cx, self.root.clone(), m.2.visual.cast()?, soft)?;
                    }
                    let m = Marquee::new(cx.gfx, r, k, &t, s, cx.st.rtl && reads_rtl(&t))?;
                    if soft {
                        Self::soften(cx, &m.visual)?;
                    }
                    kids.InsertAtTop(&m.visual)?;
                    self.marquee = Some((r, t, m));
                }
            }
            None => {
                if let Some(m) = self.marquee.take() {
                    self.part_out(cx, self.root.clone(), m.2.visual.cast()?, soft)?;
                }
            }
        }
        match self.out.verse.clone() {
            Some((r, t, s)) => {
                let r = own(r);
                // Another theme writes the same words anew.
                let now = format!("{t}\n{:?}", s.color);
                if let Some(v) = self.verse.as_mut().filter(|v| v.0 != r && (v.0.w, v.0.h) == (r.w, r.h)) {
                    // Only what is beside it has changed.
                    glide(&v.2.visual, r.x, r.y, on)?;
                    v.0 = r;
                }
                if self.verse.as_ref().is_none_or(|v| v.0 != r) {
                    let old = self.verse.take();
                    // The next line has more rows or fewer: the one before gives way as it always does.
                    let follows = !soft && old.as_ref().is_some_and(|v| v.1 != now);
                    if let Some(v) = old {
                        if follows {
                            let (on, time) = cx.motion.verse();
                            v.2.leave(on, time)?;
                            self.gone.push((still.clone(), v.2.visual.cast()?, Instant::now() + time));
                        } else {
                            self.part_out(cx, still.clone(), v.2.visual.cast()?, soft)?;
                        }
                    }
                    let v = Verse::new(cx.gfx, r, follows)?;
                    if soft {
                        Self::soften(cx, &v.visual)?;
                    }
                    still.Children()?.InsertAtTop(&v.visual)?;
                    self.verse = Some((r, String::new(), v));
                }
                if let Some(v) = self.verse.as_mut().filter(|v| v.1 != now) {
                    let (on, time) = cx.motion.verse();
                    v.2.show(cx.gfx, k, &t, s, cx.st.rtl, on, time)?;
                    v.1 = now;
                }
            }
            None => {
                if let Some(v) = self.verse.take() {
                    self.part_out(cx, still.clone(), v.2.visual.cast()?, soft)?;
                }
            }
        }
        self.settle(cx, soft, on)?;
        match self.out.caret {
            Some(r) => {
                if self.caret.is_none() {
                    let c = Caret::new(cx.gfx, pal.accent)?;
                    kids.InsertAtTop(&c.visual)?;
                    self.caret = Some(c);
                }
                self.caret.as_ref().unwrap().place(px(r, k))?;
            }
            None => {
                if let Some(c) = self.caret.take() {
                    self.drop_part(&c.visual);
                }
            }
        }
        Ok(())
    }

    /// Match the sprites on screen with the ones the view declared: move, change, add, remove.
    fn sprites(&mut self, cx: &Cx) -> Result<()> {
        let k = cx.scale;
        let kids = self.above.Children()?;
        let edge = cx.st.cfg.bar.edge;
        let (long, deep) = edge.turn((self.size.w, self.size.h));
        let list = std::mem::take(&mut self.out.sprites);
        let first = self.sprites.is_empty();
        let mut old = std::mem::take(&mut self.sprites);
        for s in &list {
            let r = px(s.r, k);
            let was = old.remove(&s.key);
            let fresh = was.is_none();
            let mut live = was.unwrap_or(Live { sprite: s.clone(), pic: None, dot: None, badge: None });
            let q = r.h / 2.0;
            match &s.draw {
                Drawn::Dot(col) => {
                    if live.dot.is_none() {
                        let f = Frame::new(cx.gfx, edge.turn((long * 4.0, deep * 2.0)), 0.0, *col)?;
                        kids.InsertAtBottom(&f.visual)?;
                        live.dot = Some(f);
                    }
                    let d = live.dot.as_ref().unwrap();
                    if live.sprite.draw != s.draw {
                        d.color(cx.gfx, *col)?;
                    }
                    d.go(r, q, cx.motion.follow(), cx.motion.content_in())?;
                }
                _ => {
                    let changed = live.sprite.draw != s.draw || live.sprite.r.w != s.r.w;
                    if live.pic.is_none() {
                        let (holder, l) = (cx.gfx.compositor.CreateContainerVisual()?, cx.gfx.layer()?);
                        holder.Children()?.InsertAtTop(&l.visual)?;
                        kids.InsertAtTop(&holder)?;
                        live.pic = Some((holder, l));
                    }
                    let (holder, l) = live.pic.as_ref().unwrap();
                    if fresh || changed || l.stale() {
                        // Twice the pixels where the picture may grow.
                        let more = if s.magnify { 2.0 } else { 1.0 };
                        l.paint(s.r.w, s.r.h, k * more, |p| {
                            let a = p.area();
                            draw_sprite(p, &cx.st.pal, &s.draw, a)
                        })?;
                        l.stretch()?;
                        l.visual.SetSize(Vector2 { X: r.w, Y: r.h })?;
                        holder.SetSize(Vector2 { X: r.w, Y: r.h })?;
                    }
                    if fresh {
                        // It stands on the edge of the screen; the mark turns around its middle.
                        let ground = if s.draw.turns() { (0.5, 0.5) } else { edge.anchor() };
                        l.visual.SetCenterPoint(Vector3 { X: r.w * ground.0, Y: r.h * ground.1, Z: 0.0 })?;
                    }
                    if fresh && s.magnify {
                        let ground = edge.anchor();
                        holder.SetCenterPoint(Vector3 { X: r.w * ground.0, Y: r.h * ground.1, Z: 0.0 })?;
                        if cx.st.cfg.bar.magnify && !cx.motion.reduced {
                            cx.lens.attach(&holder.cast()?, 92.0 * k, cx.st.cfg.bar.grows(), edge.upright())?;
                        }
                    }
                    if self.held.as_deref() != Some(&s.key) {
                        glide(holder, r.x, r.y, cx.motion.follow().filter(|_| !fresh))?;
                    }
                    if fresh && !first {
                        fade(holder, Some(0.0), 1.0, cx.motion.content_in(), Duration::ZERO)?;
                        scale(&l.visual, Some(0.35), 1.0, cx.motion.bounce(), Duration::ZERO)?;
                    }
                }
            }
            live.wear(cx, s)?;
            live.sprite = s.clone();
            self.sprites.insert(s.key.clone(), live);
        }
        let out = cx.motion.popover();
        for (_, l) in old {
            let v: Visual = match (&l.pic, &l.dot) {
                (Some((holder, l)), _) => {
                    zoom(&l.visual, None, 0.4, out)?;
                    holder.cast()?
                }
                (_, Some(d)) => d.visual.cast()?,
                _ => continue,
            };
            fade(&v, None, 0.0, out, Duration::ZERO)?;
            self.gone.push((self.above.clone(), v, Instant::now() + out));
        }
        self.out.sprites = list;
        // New ones came in on top.
        self.raise_held()
    }
    fn raise_held(&self) -> Result<()> {
        if let Some((holder, _)) = self.held.as_ref().and_then(|k| self.sprites.get(k)?.pic.as_ref()) {
            let kids = self.above.Children()?;
            kids.Remove(holder)?;
            kids.InsertAtTop(holder)?;
        }
        Ok(())
    }
    /// Hold a sprite under the pointer, in front of the others. `at`: where along the bar its middle is.
    pub fn carry(&mut self, edge: Edge, key: &str, at: f32, k: f32) -> Result<()> {
        if self.held.as_deref() != Some(key) {
            self.held = Some(key.into());
            self.raise_held()?;
        }
        if let Some((l, s)) = self.sprites.get(key).and_then(|l| Some((l.pic.as_ref()?, &l.sprite))) {
            let r = edge.slide(s.r, at - edge.turn((s.r.w, s.r.h)).0 / 2.0);
            glide(&l.0, (r.x * k).round(), (r.y * k).round(), None)?;
        }
        Ok(())
    }

    /// Let a picture feel what happened to it.
    pub fn poke(&self, cx: &Cx, key: &str, p: Poke) -> Result<()> {
        let Some((_, l)) = self.sprites.get(key).and_then(|l| l.pic.as_ref()) else { return Ok(()) };
        let up = |by: f32| cx.st.cfg.bar.edge.inward(by * cx.scale);
        let v: Visual = l.visual.cast()?;
        match p {
            _ if cx.motion.reduced => Ok(()),
            Poke::Down => scale(&v, None, 0.8, cx.motion.feedback(), Duration::ZERO),
            Poke::Up => scale(&v, None, 1.0, cx.motion.bounce(), Duration::ZERO),
            Poke::Hop(_) if cx.motion.hop().is_zero() => scale(&v, None, 1.0, cx.motion.bounce(), Duration::ZERO),
            // A smaller hop takes less time.
            Poke::Hop(high) => play::hop(&v, up(high), cx.motion.hop().mul_f32((high / LEAP).sqrt().min(1.0))),
            Poke::Dip => play::dip(&v, up(-7.0), cx.motion.bounce()),
        }
    }
    /// The pictures come out one after another, starting at the pointer. `at` is where along the page that is.
    pub fn emerge(&self, cx: &Cx, at: f32, after: Duration) -> Result<()> {
        let edge = cx.st.cfg.bar.edge;
        let (x, y) = edge.inward(-30.0 * cx.scale);
        for l in self.sprites.values().filter(|l| l.sprite.magnify) {
            let Some((_, p)) = &l.pic else { continue };
            let far = (edge.turn(l.sprite.r.center_point()).0 - at).abs();
            let after = after + cx.motion.wave(far * 2.2);
            let on = cx.motion.emerge((1.0 - far / 400.0).max(0.0));
            let (offset, from) = if edge.upright() { (h!("Offset.X"), x) } else { (h!("Offset.Y"), y) };
            go(&p.visual, offset, on.map(|_| from), 0.0, on, after)?;
            scale(&p.visual, on.map(|_| 0.3), 1.0, on, after)?;
        }
        Ok(())
    }
    /// The mark lies on its side while Start is open.
    pub fn turn(&mut self, cx: &Cx, on: bool) -> Result<()> {
        if std::mem::replace(&mut self.turned, on) == on {
            return Ok(());
        }
        match self.sprites.values().find(|l| l.sprite.draw.turns()).and_then(|l| l.pic.as_ref()) {
            Some((_, l)) => go(&l.visual, h!("RotationAngleInDegrees"), None, if on { 90.0 } else { 0.0 }, cx.motion.panel(), Duration::ZERO),
            None => Ok(()),
        }
    }

    /// A place gives way under the finger and lights up from there; `None` when it is let go.
    pub fn press(&mut self, cx: &Cx, p: Place, at: Option<(f32, f32)>) -> Result<()> {
        let k = cx.scale;
        let frame = match p {
            Place::Chrome(_) => self.hover.as_ref(),
            _ => self.part(p).map(|b| &b.hover),
        };
        if let Some(f) = frame {
            let (by, on) = if at.is_some() { (2.0 * k, cx.motion.feedback()) } else { (0.0, cx.motion.bounce()) };
            f.squeeze(by, on)?;
        }
        let time = cx.motion.bloom();
        let Some(((x, y), (r, q))) = at.zip(self.spot(p).and_then(|s| Some((s.r, s.glow?)))).filter(|_| !time.is_zero()) else { return Ok(()) };
        let c = cx.st.pal.glow;
        let light = c.alpha((c.a * 3.2).min(0.5));
        // Above what is painted, below what moves.
        let (host, above, x, y): (_, Visual, _, _) = match self.part(p) {
            Some(b) => (b.scroller.clone(), b.hover.visual.cast()?, x - b.area.x, y - b.area.y + b.scroll),
            _ => (self.root.clone(), self.chrome.visual.cast()?, x, y),
        };
        let v = play::bloom(cx.gfx, px(r, k), q * k, (x * k, y * k), light, time)?;
        host.Children()?.InsertAbove(&v, &above)?;
        self.gone.push((host, v.cast()?, Instant::now() + time));
        Ok(())
    }

    pub fn drag_icon(&self, cx: &Cx, tile: &smooth_core::start::Tile) -> Result<DragIcon> {
        let layer = cx.gfx.layer()?;
        layer.paint(DRAG_SIZE, DRAG_SIZE, cx.scale, |p| views::start::drag_icon(&Ui::new(p, cx.st, cx.ctx), tile))?;
        layer.visual.SetOpacity(0.85)?;
        let half = DRAG_SIZE * cx.scale / 2.0;
        layer.visual.SetCenterPoint(Vector3 { X: half, Y: half, Z: 0.0 })?;
        self.above.Children()?.InsertAtTop(&layer.visual)?;
        Ok(DragIcon { host: self.above.clone(), layer })
    }
    /// The middle of the place a pin comes to on this page, and how large its icon is there.
    pub fn pin_place(&self, l: &smooth_core::start::Landing) -> Option<((f32, f32), f32)> {
        use views::start::{cell_icon, miniature, ICON_SIZE, MINI, MINIS};
        let b = self.body.as_ref()?;
        let icon = cell_icon(*b.out.pin_cells.get(l.at)?).offset(b.area.x, b.area.y - b.scroll);
        Some(match l.slot {
            None => (icon.center_point(), ICON_SIZE),
            Some(i) if i < MINIS => {
                let (x, y) = miniature(icon, i).center_point();
                ((if b.rtl { 2.0 * icon.cx() - x } else { x }, y), MINI)
            }
            // There is no room to show it.
            Some(_) => (icon.center_point(), 1.0),
        })
    }
    /// Is there something of the list that `ahead` would paint?
    pub fn unpainted(&self, k: f32) -> bool {
        self.body.as_ref().is_some_and(|b| b.whole(k) && b.strips.len() <= b.last(k) as usize)
    }
    /// Paint a part of the list that nobody has scrolled to yet. Returns whether there is more of it.
    pub fn ahead(&mut self, cx: &Cx, w: &What) -> Result<bool> {
        self.body.as_mut().map_or(Ok(false), |b| b.ahead(cx, w))
    }

    pub fn levels(&self, v: &[f32; 5], time: Duration) {
        if let Some(w) = &self.wave {
            let _ = w.2.set(v, time);
        }
    }
    pub fn has_wave(&self) -> bool {
        self.wave.is_some()
    }

    /// What is at a point of the page. Later spots lie on top of earlier ones.
    pub fn hit(&self, x: f32, y: f32) -> Option<Place> {
        for (b, place) in [(&self.body, Place::Body as fn(usize) -> Place), (&self.day, Place::Day)] {
            if let Some(b) = b.as_ref().filter(|b| b.area.contains(x, y)) {
                let (bx, by) = (x - b.area.x, y - b.area.y + b.scroll);
                return b.out.spots.iter().rposition(|s| s.r.contains(bx, by)).map(place);
            }
        }
        self.out.spots.iter().rposition(|s| s.r.contains(x, y)).map(Place::Chrome)
    }
    /// Grid position including the gutters, in the same coordinates as the painted cells.
    pub fn pin_cell(&self, x: f32, y: f32) -> Option<Zone> {
        let b = self.body.as_ref().filter(|b| b.area.contains(x, y))?;
        let (x, y) = (x - b.area.x, y - b.area.y + b.scroll);
        let Some((i, r)) = b.out.pin_cells.iter().enumerate().find(|(_, r)| r.contains(x, y)) else {
            // Below the last row there is only room for more: it goes to the end.
            return b.out.pin_cells.last().filter(|r| y >= r.bottom()).map(|_| Zone::Over(b.out.pin_cells.len()));
        };
        let along = (x - r.x) / r.w;
        Some(Zone::at(i, if b.rtl { 1.0 - along } else { along }, (y - r.y) / r.h))
    }
    /// Whether a pin that is held at `y` is at the end of what can be seen, and there is more that way.
    pub fn nudges(&self, y: f32) -> Option<f32> {
        const DEEP: f32 = 26.0;
        let b = self.body.as_ref().filter(|b| b.limit() > 0.0)?;
        match y - b.area.y {
            d if d < DEEP && d > -2.0 * DEEP && b.scroll > 0.0 => Some(-1.0),
            d if d > b.area.h - DEEP && d < b.area.h + DEEP && b.scroll < b.limit() => Some(1.0),
            _ => None,
        }
    }
    pub fn nudge(&mut self, cx: &Cx, w: &What, way: f32) -> Result<()> {
        let Some(b) = &mut self.body else { return Ok(()) };
        b.go(cx, w, b.scroll + way * views::start::TILE, cx.motion.scroll(b.rolling(way)))
    }
    pub fn spot(&self, p: Place) -> Option<&Spot> {
        match p {
            Place::Chrome(i) => self.out.spots.get(i),
            Place::Body(i) | Place::Day(i) => self.part(p)?.out.spots.get(i),
        }
    }
    /// Where a spot is on the page, scrolling included.
    pub fn place(&self, p: Place) -> Option<Rect> {
        let r = self.spot(p)?.r;
        Some(self.part(p).map_or(r, |b| r.offset(b.area.x, b.area.y - b.scroll)))
    }
    /// Whether a place can be seen, or has been scrolled away. `r` is where it is on the page.
    pub fn in_view(&self, p: Place, r: Rect) -> bool {
        self.part(p).is_none_or(|b| r.bottom() > b.area.y + 2.0 && r.y < b.area.bottom() - 2.0)
    }
    /// All places in reading order: what is above a scrolled part, the part itself, the rest.
    pub fn order(&self) -> Vec<Place> {
        let mut chrome: Vec<usize> = (0..self.out.spots.len()).collect();
        let mut all = vec![];
        for (b, place) in [(&self.body, Place::Body as fn(usize) -> Place), (&self.day, Place::Day)] {
            let Some(b) = b else { continue };
            let (top, bottom) = chrome.into_iter().partition(|i| self.out.spots[*i].r.y < b.area.y);
            chrome = bottom;
            all.extend(Vec::into_iter(top).map(Place::Chrome).chain((0..b.out.spots.len()).map(place)));
        }
        all.extend(chrome.into_iter().map(Place::Chrome));
        all
    }
    /// The place of a field's text on the page and the size of its letters.
    pub fn edit(&self, f: Field) -> Option<(Rect, f32)> {
        let find = |o: &Out| o.edits.iter().find(|e| e.0 == f).map(|e| (e.1, e.2));
        find(&self.out).or_else(|| {
            let b = self.body.as_ref()?;
            find(&b.out).map(|(r, s)| (r.offset(b.area.x, b.area.y - b.scroll), s))
        })
    }
    /// The caret on the page, for input methods.
    pub fn caret(&self) -> Option<Rect> {
        self.out.caret.or_else(|| {
            let b = self.body.as_ref()?;
            b.out.caret.map(|r| r.offset(b.area.x, b.area.y - b.scroll))
        })
    }

    pub fn hover(&mut self, cx: &Cx, p: Option<Place>) -> Result<()> {
        let k = cx.scale;
        let glow = p.and_then(|p| self.spot(p).and_then(|s| Some((p, s.r, s.glow?))));
        let (time, spring) = (cx.motion.content_in().mul_f32(0.6), cx.motion.feedback());
        // Within a list the highlight slides, across the page it does not.
        let near = |f: &Frame, r: Rect| spring.filter(|_| f.seen().is_some_and(|a| hover_neighbors(a, r)));
        match glow {
            Some((Place::Chrome(_), r, q)) => {
                if self.hover.is_none() {
                    let f = hover(cx, (self.size.w, self.size.h))?;
                    self.root.Children()?.InsertAbove(&f.visual, &self.chrome.visual)?;
                    self.hover = Some(f);
                }
                let f = self.hover.as_ref().unwrap();
                let r = px(r, k);
                f.go(r, q * k, near(f, r), time)?;
            }
            Some((p, r, q)) => {
                if let Some(b) = self.part(p) {
                    let r = px(r, k);
                    b.hover.go(r, q * k, near(&b.hover, r), time)?;
                }
            }
            None => {}
        }
        let on = glow.map(|g| g.0);
        // Over nothing it may only be on its way to the next one.
        let wait = if on.is_some() { Duration::ZERO } else { time.mul_f32(0.5) };
        if let Some(f) = self.hover.as_ref().filter(|_| !matches!(on, Some(Place::Chrome(_)))) {
            f.hide_after(time, wait)?;
        }
        if let Some(b) = self.body.as_ref().filter(|_| !matches!(on, Some(Place::Body(_)))) {
            b.hover.hide_after(time, wait)?;
        }
        if let Some(b) = self.day.as_ref().filter(|_| !matches!(on, Some(Place::Day(_)))) {
            b.hover.hide_after(time, wait)?;
        }
        Ok(())
    }

    /// The frame that shows where the keyboard is.
    pub fn focus(&mut self, cx: &Cx, w: &What, p: Option<Place>) -> Result<()> {
        if let Some(f) = &self.focus {
            f.hide(Duration::ZERO)?;
        }
        for f in [&self.body, &self.day].into_iter().flatten().filter_map(|b| b.focus.as_ref()) {
            f.hide(Duration::ZERO)?;
        }
        let Some((p, r, q)) = p.and_then(|p| self.spot(p).map(|s| (p, s.r, s.glow.unwrap_or(10.0)))) else { return Ok(()) };
        let k = cx.scale;
        let make = |w: f32, h: f32| Frame::new(cx.gfx, (w, h), (2.0 * k).round(), cx.st.pal.text);
        match p {
            Place::Chrome(_) => {
                if self.focus.is_none() {
                    let f = make(self.size.w, self.size.h)?;
                    self.root.Children()?.InsertAtTop(&f.visual)?;
                    self.focus = Some(f);
                }
                self.focus.as_ref().unwrap().go(px(r, k), q * k, None, Duration::ZERO)
            }
            Place::Body(_) | Place::Day(_) => {
                let Some(b) = (if matches!(p, Place::Day(_)) { &mut self.day } else { &mut self.body }) else { return Ok(()) };
                if b.focus.is_none() {
                    let f = make(b.area.w * k, b.total * k)?;
                    b.scroller.Children()?.InsertAtTop(&f.visual)?;
                    b.focus = Some(f);
                }
                b.focus.as_ref().unwrap().go(px(r, k), q * k, None, Duration::ZERO)?;
                b.show(cx, w, r)
            }
        }
    }

    /// Bring what is selected in the scrolled part into view.
    pub fn reveal(&mut self, cx: &Cx, w: &What) -> Result<()> {
        match self.body.as_mut().and_then(|b| Some((b.out.ring?.0, b))) {
            Some((r, b)) => b.show(cx, w, r),
            None => Ok(()),
        }
    }
    /// Scroll to a height in the list. Returns the first app from there on.
    pub fn jump(&mut self, cx: &Cx, w: &What, y: f32) -> Result<Option<Place>> {
        let Some(b) = &mut self.body else { return Ok(None) };
        b.go(cx, w, y, cx.motion.follow().map(|s| Spring::new(s.omega, 1.0)))?;
        Ok(b.out.spots.iter().position(|s| s.r.y >= y && matches!(s.act, Act::Launch(_) | Act::AppFolder(_))).map(Place::Body))
    }
    /// Bring row `i` of the list of the day into view.
    pub fn reveal_event(&mut self, cx: &Cx, w: &What, i: usize) -> Result<()> {
        match &mut self.day {
            Some(b) => b.show(cx, w, views::day_row(b.area.w, i)),
            None => Ok(()),
        }
    }
    /// Returns whether there was anything to scroll. The list of the day scrolls when the pointer is on it,
    /// the other one from anywhere on the page.
    pub fn scroll(&mut self, cx: &Cx, w: &What, at: Option<(f32, f32)>, turn: crate::win::Wheel) -> Result<bool> {
        let Some(b) = self.list(at) else { return Ok(false) };
        let by = turn.distance(crate::win::wheel_lines(), b.area.h);
        // A touchpad brings its own momentum, and with a slower spring the list would trail behind the fingers.
        let (spring, far) = match *w == What::Start {
            _ if turn.fine => (cx.motion.trail(), 1.0),
            start => (cx.motion.scroll(b.rolling(by)), if start { NOTCH } else { 1.0 }),
        };
        b.go(cx, w, b.scroll + by * far, spring).map(|_| true)
    }
    fn list(&mut self, at: Option<(f32, f32)>) -> Option<&mut Body> {
        let day = self.day.as_mut().filter(|b| b.limit() > 0.0 && at.is_some_and(|(x, y)| b.area.contains(x, y)));
        day.or(self.body.as_mut()).filter(|b| b.limit() > 0.0)
    }
    /// The same with a finger that came down at `at`.
    pub fn finger(&mut self, cx: &Cx, w: &What, at: Option<(f32, f32)>, does: Pull) -> Result<bool> {
        match (self.list(at), does) {
            (None, _) => Ok(false),
            (Some(b), Pull::Stop) => b.stop(cx, w),
            (Some(b), Pull::By(d)) => b.go(cx, w, b.scroll + d, None).map(|_| true),
            (Some(b), Pull::Push(speed)) => b.push(cx, w, speed).map(|_| true),
        }
    }
    /// The edge a list is dragged by, if that is where the point is: how far down the mark it is held.
    pub fn edge(&self, x: f32, y: f32) -> Option<f32> {
        let b = self.body.as_ref().filter(|b| b.limit() > 0.0)?;
        let ((top, h), down) = (b.marked(), y - b.area.y);
        let on = rect(if b.rtl { b.area.x } else { b.area.right() - GRIP }, b.area.y, GRIP, b.area.h).contains(x, y);
        on.then(|| if (top..=top + h).contains(&down) { down - top } else { h / 2.0 })
    }
    /// The pointer has come to that edge, or left it.
    pub fn hold(&mut self, cx: &Cx, on: bool) -> Result<()> {
        let Some(b) = &mut self.body else { return Ok(()) };
        b.held = on;
        b.mark(cx.scale, None, 0.0)?;
        fade(&b.thumb, None, on as u8 as f32, cx.motion.content_in(), Duration::ZERO)
    }
    /// Scroll until the mark is at `top`.
    pub fn drag(&mut self, cx: &Cx, w: &What, top: f32) -> Result<()> {
        let Some(b) = &mut self.body else { return Ok(()) };
        let room = (b.area.h - b.marked().1).max(1.0);
        b.go(cx, w, (top - b.area.y) / room * b.limit(), cx.motion.trail())
    }

    /// Let the glass start opening before revealing its contents.
    fn enter(&self, motion: Motion, (ax, ay): (f32, f32)) -> Result<()> {
        let into = motion.content_in();
        if !into.is_zero() {
            for v in [&self.root, &self.above] {
                fade(v, Some(0.0), 1.0, into, motion.content_out() / 2)?;
                v.SetCenterPoint(Vector3 { X: self.size.w * ax, Y: self.size.h * ay, Z: 0.0 })?;
                zoom(v, Some(0.95), 1.0, into * 3)?;
            }
        }
        Ok(())
    }
    fn leave(&self, time: Duration) -> Result<()> {
        fade(&self.root, None, 0.0, time, Duration::ZERO)?;
        fade(&self.above, None, 0.0, time, Duration::ZERO)
    }
    fn remove(&self, glass: &Glass) {
        let _ = glass.content.Children().and_then(|c| c.Remove(&self.root));
        let _ = glass.above.Children().and_then(|c| c.Remove(&self.above));
    }
    fn tick(&mut self, now: Instant) -> Option<Instant> {
        // Touching the compositor without need would wake this thread again, forever.
        self.gone.retain(|(host, v, t)| {
            if now >= *t {
                let _ = host.Children().and_then(|c| c.Remove(v));
            }
            now < *t
        });
        let rolls = self.leaves.as_mut().and_then(|l| l.tick(now));
        let pushed = self.drawer.as_mut().and_then(|d| d.tick(now));
        self.gone.iter().map(|g| g.2).chain(rolls).chain(pushed).min()
    }
}

pub struct Surface {
    pub what: What,
    key: views::Key,
    /// The list under the chrome changed since anyone asked: places have new numbers.
    pub swapped: bool,
    pub glass: Glass,
    pub page: Page,
    old: Vec<(Page, Instant)>,
    /// Where it is or is heading, in units of the interface.
    pub rect: Rect,
}

impl Surface {
    /// `anchor`: the point that stays while the glass grows.
    pub fn new(cx: &Cx, style: &GlassStyle, overlay: (f32, f32), what: &What, r: Rect, anchor: (f32, f32)) -> Result<Surface> {
        let glass = Glass::new(cx.gfx, overlay)?;
        if matches!(what, What::Menu(_) | What::StartFolder(_)) {
            glass.over()?;
        }
        glass.style(style, &cx.st.pal)?;
        glass.set_anchor(anchor.0, anchor.1)?;
        let mut s = Surface { what: what.clone(), key: views::key(cx.st, what, cx.ctx.monitor), swapped: false, page: Page::new(cx, &glass)?, glass, old: vec![], rect: r };
        s.glass.move_to(s.shape(cx, r), None)?;
        s.page.paint(cx, &s.glass, what, r, false)?;
        Ok(s)
    }
    fn shape(&self, cx: &Cx, r: Rect) -> Shape {
        Shape { rect: px(r, cx.scale), radius: views::radius(cx.st, &self.what, (r.w, r.h)) * cx.scale }
    }
    /// Find the icon on the current page, including its scroll offset and monitor scale.
    pub fn folder_icon(&self, id: u32, scale: f32) -> Option<Shape> {
        let body = self.page.body.as_ref()?;
        let index = body.out.spots.iter().position(|s| matches!(s.act, Act::StartTile(Tile::Folder(f)) if f == id))?;
        let at = Place::Body(index);
        let icon = views::start::tile_icon(self.page.place(at)?);
        self.page.in_view(at, icon).then(|| Shape { rect: px(icon.offset(self.rect.x, self.rect.y), scale), radius: views::start::FOLDER_RADIUS * scale })
    }
    pub fn unfold(&self, cx: &Cx, icon: Option<Shape>) -> Result<()> {
        if self.glass.leaving() {
            // Reverse both fades and the shape spring without jumping back to the icon.
            for v in [&self.page.root, &self.page.above] {
                fade(v, None, 1.0, cx.motion.content_in(), Duration::ZERO)?;
            }
        } else {
            if let Some(from) = icon.filter(|_| !cx.motion.reduced) {
                self.glass.move_to(from, None)?;
            }
            self.page.enter(cx.motion, self.glass.anchor())?;
        }
        self.glass.move_to(self.shape(cx, self.rect), cx.motion.panel())?;
        self.glass.fade_in(cx.motion.content_in())
    }
    pub fn fold(&self, motion: Motion, icon: Option<Shape>) -> Result<()> {
        let out = motion.content_out();
        // When Start itself is going away, the icon is no longer there.
        let Some(to) = icon else { return self.glass.fade_out(out) };
        self.page.join(&self.glass)?;
        self.page.leave(out)?;
        self.glass.move_to(to, motion.retreat())?;
        self.glass.fade_out(self.glass.left(Instant::now()))
    }
    /// Go into something small, and be seen on the way there.
    pub fn sink(&self, motion: Motion, to: Shape) -> Result<()> {
        self.page.join(&self.glass)?;
        self.page.leave(motion.content_out())?;
        self.glass.move_to(to, motion.retreat())?;
        // The last pixels take long, and nobody sees them.
        self.glass.fade_out_late(self.glass.left(Instant::now()).mul_f32(0.85))
    }
    /// Show `what` at `r`. Paints only when `dirty` touches what is shown.
    pub fn update(&mut self, cx: &Cx, what: &What, r: Rect, dirty: u32, spring: Option<Spring>) -> Result<()> {
        let key = views::key(cx.st, what, cx.ctx.monitor);
        let mut change = views::change(&self.key, &key);
        let other = self.what != *what;
        // The words of a bubble that stays where it is simply change.
        let stays = matches!(what, What::Tip(_)) && (self.rect.cx() - r.cx()).abs() < 1.0 && self.rect.y == r.y;
        if change == views::Change::InPlace && other && !stays && !views::flows(&self.what, what) {
            change = views::Change::Page;
        }
        self.what = what.clone();
        let sized = (px(r, cx.scale).w, px(r, cx.scale).h) != (self.page.size.w, self.page.size.h);
        self.page.with = spring;
        if change == views::Change::Content {
            // The chrome is painted again where it stands; only the list cross-fades.
            self.key = key;
            self.swapped = true;
            self.page.paint(cx, &self.glass, what, r, true)?;
        } else if change == views::Change::Page {
            self.key = key;
            let ring = self.page.ring.as_ref().and_then(|f| f.at());
            let mut next = Page::new(cx, &self.glass)?;
            let mut fill = || -> Result<()> {
                // The selection frame crosses over from the old page.
                if let Some(at) = ring {
                    let f = Frame::new(cx.gfx, (px(r, cx.scale).w, px(r, cx.scale).h), (2.0 * cx.scale).round(), cx.st.pal.accent)?;
                    f.go(at, 12.0 * cx.scale, None, Duration::ZERO)?;
                    next.root.Children()?.InsertAtTop(&f.visual)?;
                    next.size = px(r, cx.scale);
                    self.glass.pin(&next.root, next.size.w, next.size.h)?;
                    self.glass.pin(&next.above, next.size.w, next.size.h)?;
                    next.ring = Some(f);
                }
                next.paint(cx, &self.glass, what, r, false)
            };
            // Half a page must not stay behind.
            fill().inspect_err(|_| next.remove(&self.glass))?;
            let out = cx.motion.content_out();
            // The pages change places even if they do not move: one of them would stay for good.
            let entered = next.enter(cx.motion, self.glass.anchor());
            let was = std::mem::replace(&mut self.page, next);
            let left = was.join(&self.glass).and(was.leave(out));
            self.old.push((was, Instant::now() + out));
            entered.and(left)?;
        } else if !sized && !other && dirty & views::topics(what) == views::topic::ICONS && *what == What::Start && !cx.st.came(&self.page.missed) {
            // They come one after the other while somebody scrolls.
            if let Some(b) = &mut self.page.body {
                b.fill_in(cx, what)?;
            }
        } else if sized || other || dirty & views::topics(what) != 0 {
            self.page.paint(cx, &self.glass, what, r, false)?;
        }
        self.rect = r;
        self.glass.move_to(self.shape(cx, r), spring)
    }
    /// Colours or sizes changed: start over, without a transition.
    pub fn redo(&mut self, cx: &Cx, style: &GlassStyle) -> Result<()> {
        self.glass.style(style, &cx.st.pal)?;
        for (p, _) in self.old.drain(..) {
            p.remove(&self.glass);
        }
        let mut next = Page::new(cx, &self.glass)?;
        next.again = true;
        next.paint(cx, &self.glass, &self.what, self.rect, false).inspect_err(|_| next.remove(&self.glass))?;
        if let (Some(b), Some(old)) = (&mut next.body, &self.page.body) {
            b.resume(cx, &self.what, old.scroll).inspect_err(|_| next.remove(&self.glass))?;
        }
        if let (Some(b), Some(old)) = (&mut next.day, &self.page.day) {
            b.resume(cx, &self.what, old.scroll)?;
        }
        std::mem::replace(&mut self.page, next).remove(&self.glass);
        Ok(())
    }
    /// Whether it can be pulled taller at a point of the page: by its lower edge or by the upper one, and how much taller it
    /// gets with every step down. In the middle of the screen both edges move.
    pub fn pull(&self, x: f32, y: f32) -> Option<(bool, f32)> {
        pull_at((self.rect.w, self.rect.h), self.glass.anchor().1, (x, y)).filter(|_| self.what == What::Start && self.page.out.pull)
    }
    /// A point of the overlay as a point of the page, if it is on this glass.
    pub fn local(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        self.rect.contains(x, y).then_some((x - self.rect.x, y - self.rect.y))
    }
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        let glass = &self.glass;
        self.old.retain(|(p, t)| {
            if now >= *t {
                p.remove(glass);
            }
            now < *t
        });
        let a = self.glass.tick(now).ok().flatten();
        let b = self.page.tick(now);
        self.old.iter().map(|o| o.1).chain(a).chain(b).min()
    }
}

fn pull_at((w, h): (f32, f32), stays: f32, (x, y): (f32, f32)) -> Option<(bool, f32)> {
    if !(RIM..w - RIM).contains(&x) {
        return None;
    }
    match () {
        _ if stays > 0.0 && (0.0..RIM).contains(&y) => Some((false, -1.0 / stays)),
        _ if stays < 1.0 && (h - RIM..h).contains(&y) => Some((true, 1.0 / (1.0 - stays))),
        _ => None,
    }
}

fn hover_neighbors(a: Rect, r: Rect) -> bool {
    // Rounding both edges in px can give equal logical slots widths one pixel apart.
    let dx = (a.cx() - r.cx()).abs();
    let dy = (a.cy() - r.cy()).abs();
    (a.w - r.w).abs() <= 1.0 && dx.min(dy) < 1.0 && dx.hypot(dy) < r.w.max(r.h) * 1.6
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tray_hover_slides_in_both_directions_at_110_dpi() {
        let [a, b, c] = [5.0, 37.0, 69.0].map(|x| px(rect(x, 0.0, 32.0, 32.0), 110.0 / 96.0));
        for (from, to) in [(a, b), (b, a), (b, c), (c, b)] {
            assert!(hover_neighbors(from, to));
        }
        assert!(!hover_neighbors(a, c));
        assert!(!hover_neighbors(a, b.offset(0.0, 2.0)));
        assert!(!hover_neighbors(a, rect(b.x, b.y, a.w + 2.0, b.h)));
    }
    #[test]
    fn start_is_pulled_by_the_edges_that_can_move() {
        let at = |stays, y| pull_at((640.0, 700.0), stays, (320.0, y));
        assert_eq!((at(1.0, 3.0), at(1.0, 698.0), at(1.0, 30.0)), (Some((false, -1.0)), None, None), "above the bar");
        assert_eq!((at(0.0, 3.0), at(0.0, 698.0)), (None, Some((true, 1.0))), "below a bar at the top");
        assert_eq!((at(0.5, 3.0), at(0.5, 698.0)), (Some((false, -2.0)), Some((true, 2.0))), "in the middle");
        assert_eq!(pull_at((640.0, 700.0), 1.0, (4.0, 3.0)), None, "a corner is no edge");
    }
    #[test]
    fn strips_meet_without_sharing_a_pixel() {
        for screen in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 3.0] {
            for size in [0.88, 1.0, 1.14, 1.3] {
                let k: f32 = screen * size;
                for i in 0..20 {
                    let (y, h) = strip(i, 1e5, k);
                    let next = strip(i + 1, 1e5, k).0;
                    assert_eq!((y * k).round() + (h * k).ceil(), (next * k).round(), "strip {i} at {k}");
                    assert!(((y * k) - (y * k).round()).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn ring_skips_glide_when_live_thumbnails_are_present() {
        let s = Some(Spring::new(18.0, 0.9));
        assert_eq!(ring_spring(s, false), s);
        assert_eq!(ring_spring(s, true), None);
        assert_eq!(ring_spring(None, false), None);
        assert_eq!(ring_spring(None, true), None);
    }
}
