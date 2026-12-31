//! Zalo tells who has written in a pop-up of its own, and Windows hears nothing of it. That is a small page in a window that
//! is kept for the next message. It can be read the way a screen reader does, and stays out of sight meanwhile.
use crate::image::{self, Pixels};
use crate::util::{data_dir, file_stem, hwnd, id, process_path};
use crate::wins::{class, pid};
use crate::Post;
use std::io::Write;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The class of its windows, as of all that are made with Electron.
pub(crate) const CLASS: &str = "Chrome_WidgetWin_1";
/// Marks a pop-up that is kept out of sight, with what it was like before.
const MARK: PCWSTR = w!("Smooth.Unseen");
const UNSEEN: u32 = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
/// What the page calls its card, the cross on it, and buttons if it has any.
const CARD: &str = "zbg";
const CROSS: &str = "closebtn";
const BUTTONS: &str = "znbutton";

/// How often to look at a pop-up, while it is new and later.
const SOON: Duration = Duration::from_millis(60);
const LATER: Duration = Duration::from_millis(300);
const NEW: Duration = Duration::from_millis(1000);
/// For so long the page may still have the words of the time before.
const STALE: Duration = Duration::from_millis(400);
/// For so long the second line may be missing.
const HALF: Duration = Duration::from_millis(500);
/// After that it is to be seen, since it cannot be read.
const PATIENCE: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub pid: u32,
    /// The program, by its path.
    pub exe: String,
    pub title: String,
    pub body: String,
    pub face: Option<Pixels>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Said(Message),
    /// The picture of the one with that name has come later than the words.
    Face(String, Pixels),
    /// The pop-up is gone, so nobody takes the click.
    Gone,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Shown(isize),
    /// It has put a badge on its button, or taken it off.
    Badge(bool),
    /// A click on the pop-up, or on its cross.
    Open,
    Close,
    Stop,
}

/// Where to report pop-ups to, while somebody reads them.
static TO: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);
/// Small windows that turned out to be something else.
static OTHERS: Mutex<Vec<isize>> = Mutex::new(vec![]);
/// How far from the top of the screen to put what cannot be read, in units of the interface. 0: it stays where it is.
pub static BELOW: AtomicI32 = AtomicI32::new(0);

/// Is this the size and the kind of a pop-up: on top of all, without a title bar, and no larger than a card?
fn looks(style: u32, ex: u32, (w, h): (i32, i32), dpi: i32) -> bool {
    let within = |v: i32, least: i32, most: i32| v * 96 >= least * dpi && v * 96 <= most * dpi;
    ex & WS_EX_TOPMOST.0 != 0 && style & WS_CAPTION.0 != WS_CAPTION.0 && within(w, 200, 480) && within(h, 50, 240)
}
fn place(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r) }.ok().map(|_| r)
}
/// Is this a window of Zalo?
pub fn owns(h: isize) -> bool {
    process_path(pid(hwnd(h))).is_some_and(|p| file_stem(&p).eq_ignore_ascii_case("zalo"))
}
fn is_popup(h: HWND) -> bool {
    let Some(r) = place(h) else { return false };
    let (style, ex, dpi) = unsafe { (GetWindowLongW(h, GWL_STYLE) as u32, GetWindowLongW(h, GWL_EXSTYLE) as u32, GetDpiForWindow(h) as i32) };
    looks(style, ex, (r.right - r.left, r.bottom - r.top), dpi.max(96)) && class(h) == CLASS && owns(id(h))
}

/// A window of that class has come up, says the hook. What it is about to show is not to be seen even for a moment.
pub(crate) fn shown(h: HWND) {
    let to = TO.lock().unwrap().clone();
    if let Some(to) = to.filter(|_| is_popup(h) && !OTHERS.lock().unwrap().contains(&id(h))) {
        hide(h);
        let _ = to.send(Cmd::Shown(id(h)));
    }
}
/// A badge has come for that window. Only noted in the log, as this is how one sees whether Zalo talks to us at all.
pub(crate) fn badge(h: isize, on: bool) {
    let to = TO.lock().unwrap().clone();
    if let Some(to) = to.filter(|_| owns(h)) {
        let _ = to.send(Cmd::Badge(on));
    }
}
/// Keep it where it is, but let everything through: light and clicks. A page outside of the screen would go to sleep.
fn hide(h: HWND) {
    unsafe {
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if GetPropW(h, MARK).is_invalid() {
            let _ = SetPropW(h, MARK, Some(HANDLE((ex & UNSEEN | 1) as _)));
        }
        if ex & UNSEEN != UNSEEN {
            SetWindowLongW(h, GWL_EXSTYLE, (ex | UNSEEN) as i32);
        }
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA);
    }
}
fn unhide(h: HWND) {
    unsafe {
        let was = GetPropW(h, MARK);
        if was.is_invalid() {
            return;
        }
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        SetWindowLongW(h, GWL_EXSTYLE, (ex & !UNSEEN | was.0 as usize as u32 & UNSEEN) as i32);
        let _ = RemovePropW(h, MARK);
    }
}
/// Give Zalo its pop-ups back. Safe to call at any time, from any process.
pub fn release() {
    *TO.lock().unwrap() = None;
    crate::wins::all().into_iter().for_each(unhide);
}
/// Where it is easier to see than in the corner: in the middle, below the pill.
fn lift(h: HWND) {
    let below = BELOW.load(Relaxed);
    let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        if let Some(r) = place(h).filter(|_| below > 0 && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool()) {
            let s = m.rcMonitor;
            put(h, (s.left + s.right - (r.right - r.left)) / 2, s.top + below * GetDpiForWindow(h) as i32 / 96);
        }
    }
}
fn put(h: HWND, x: i32, y: i32) {
    let _ = unsafe { SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
}

/// A part of the page, in pixels of the window.
#[derive(Clone, Debug, Default, PartialEq)]
struct Node {
    text: bool,
    id: String,
    name: String,
    r: RECT,
}
#[derive(Clone, Debug, PartialEq)]
struct Words {
    title: String,
    body: String,
    /// Where the words begin and where the middle of the card is, which tells where the picture is.
    at: (i32, i32),
}
#[derive(Clone, Debug, PartialEq)]
enum Page {
    Words(Words),
    /// It waits for an answer, which only itself can take.
    Asks,
}
/// What the page says: who in the first line, and the rest below that. `None` while it is not there yet.
fn page(nodes: &[Node]) -> Option<Page> {
    let named = |n: &str| nodes.iter().find(|x| x.id == n);
    let (card, cross) = (named(CARD)?, named(CROSS)?);
    if nodes.iter().any(|n| n.id.starts_with(BUTTONS)) {
        return Some(Page::Asks);
    }
    let mid = |r: &RECT| (r.top + r.bottom) / 2;
    let within = |r: &RECT, o: &RECT| r.left >= o.left && r.right <= o.right && r.top >= o.top && r.bottom <= o.bottom;
    let mut all: Vec<&Node> = nodes.iter().filter(|n| n.text && !n.name.trim().is_empty() && !within(&n.r, &cross.r)).collect();
    all.sort_by_key(|n| mid(&n.r));
    let mut lines: Vec<Vec<&Node>> = vec![];
    for n in all {
        match lines.last_mut() {
            Some(l) if (mid(&l[0].r) - mid(&n.r)).abs() * 2 < (n.r.bottom - n.r.top).min(l[0].r.bottom - l[0].r.top) => l.push(n),
            _ => lines.push(vec![n]),
        }
    }
    let at = (lines.first()?.iter().map(|n| n.r.left).min()?, mid(&card.r));
    let mut lines = lines.into_iter().map(|mut l| {
        l.sort_by_key(|n| n.r.left);
        l.iter().map(|n| n.name.as_str()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
    });
    Some(Page::Words(Words { title: lines.next()?, body: lines.collect::<Vec<_>>().join(" "), at }))
}

#[derive(Debug, PartialEq)]
enum Step {
    Wait,
    Tell(Words),
    /// Nothing to be made of it.
    GiveUp,
}
/// What one pop-up has said so far.
#[derive(Debug, Default)]
struct Story {
    last: Option<Words>,
    told: Option<Words>,
    /// The last words of the pop-up before, in the same window.
    before: Option<Words>,
}
impl Story {
    /// `age`: how long the pop-up is there. Words count once they are the same twice, as the page is not written at once.
    fn hears(&mut self, now: Option<Words>, age: Duration) -> Step {
        let same = |a: &Option<Words>, b: &Words| a.as_ref().is_some_and(|a| (&a.title, &a.body) == (&b.title, &b.body));
        let Some(now) = now else { return if self.told.is_none() && age > PATIENCE { Step::GiveUp } else { Step::Wait } };
        let twice = same(&self.last, &now);
        self.last = Some(now.clone());
        let old = self.told.is_none() && same(&self.before, &now) && age < STALE;
        if same(&self.told, &now) || !twice || old || now.body.is_empty() && age < HALF {
            return Step::Wait;
        }
        self.told = Some(now.clone());
        Step::Tell(now)
    }
    /// Is something on its way?
    fn unsure(&self) -> bool {
        self.last != self.told
    }
}

/// The picture of whoever wrote, left of the words. `None` if there is nothing to be seen.
fn face(p: &Pixels, at: (i32, i32), dpi: i32) -> Option<Pixels> {
    let gap = 8 * dpi / 96;
    let side = at.0 - 2 * gap;
    let (x, y) = (gap, at.1 - side / 2);
    if side < 16 || y < 0 || x + side > p.w as i32 || y + side > p.h as i32 {
        return None;
    }
    let mut out = Vec::with_capacity((side * side * 4) as usize);
    for row in y..y + side {
        let from = ((row * p.w as i32 + x) * 4) as usize;
        out.extend_from_slice(&p.bgra[from..from + (side * 4) as usize]);
    }
    let (mut least, mut most) = ([255u8; 3], [0u8; 3]);
    for q in out.as_chunks_mut::<4>().0 {
        q[3] = 255;
        for i in 0..3 {
            (least[i], most[i]) = (least[i].min(q[i]), most[i].max(q[i]));
        }
    }
    (0..3).any(|i| most[i] - least[i] > 12).then_some(Pixels { w: side as u32, h: side as u32, bgra: out })
}
/// What a window shows, whether it can be seen or not.
fn picture(h: HWND) -> Option<Pixels> {
    windows_core::link!("user32.dll" "system" fn PrintWindow(h: HWND, dc: HDC, how: u32) -> BOOL);
    /// Also what is drawn by the graphics card.
    const ALL: u32 = 2;
    let r = place(h)?;
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let map = CreateCompatibleBitmap(screen, r.right - r.left, r.bottom - r.top);
        let old = SelectObject(dc, map.into());
        let ok = PrintWindow(h, dc, ALL).as_bool();
        SelectObject(dc, old);
        let out = ok.then(|| image::from_hbitmap(map)).flatten();
        let _ = DeleteObject(map.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        out
    }
}
/// If Windows shows nothing of a window that lets all light through, it gets some for a moment, below every screen.
fn face_of(h: HWND, at: (i32, i32), log: &mut Log) -> Option<Pixels> {
    let dpi = unsafe { GetDpiForWindow(h) }.max(96) as i32;
    let look = || face(&picture(h)?, at, dpi);
    if let Some(f) = look() {
        log.say("face: seen through");
        return Some(f);
    }
    let r = place(h)?;
    put(h, r.left, 30_000);
    let _ = unsafe { SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA) };
    std::thread::sleep(Duration::from_millis(50));
    let f = look();
    hide(h);
    put(h, r.left, r.top);
    log.say(if f.is_some() { "face: seen below the screen" } else { "face: none" });
    f
}

/// How the pop-ups were read, without a word of what they said. Starts over with the program.
struct Log(Option<std::fs::File>, Instant, u32);
impl Log {
    fn new() -> Log {
        Log(std::fs::File::create(data_dir().join("zalo.log")).ok(), Instant::now(), 0)
    }
    fn say(&mut self, what: &str) {
        self.2 += 1;
        if let Some(f) = self.0.as_mut().filter(|_| self.2 < 2000) {
            let _ = writeln!(f, "{:9.2} {what}", self.1.elapsed().as_secs_f64());
        }
    }
}

struct Reader {
    uia: IUIAutomation,
    all: IUIAutomationCondition,
    what: IUIAutomationCacheRequest,
}
impl Reader {
    fn new() -> Result<Reader> {
        unsafe {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            if let Ok(u) = uia.cast::<IUIAutomation2>() {
                // One that hangs must not hang us for long.
                let _ = u.SetConnectionTimeout(1000);
                let _ = u.SetTransactionTimeout(1000);
            }
            let what = uia.CreateCacheRequest()?;
            for p in [UIA_NamePropertyId, UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId] {
                what.AddProperty(p)?;
            }
            Ok(Reader { all: uia.CreateTrueCondition()?, uia, what })
        }
    }
    fn parts(&self, h: HWND) -> Result<Vec<(Node, IUIAutomationElement)>> {
        unsafe {
            let o = place(h).unwrap_or_default();
            let found = self.uia.ElementFromHandle(h)?.FindAllBuildCache(TreeScope_Descendants, &self.all, &self.what)?;
            let one = |i| -> Result<(Node, IUIAutomationElement)> {
                let e = found.GetElement(i)?;
                let r = e.CachedBoundingRectangle()?;
                let r = RECT { left: r.left - o.left, top: r.top - o.top, right: r.right - o.left, bottom: r.bottom - o.top };
                Ok((Node { text: e.CachedControlType()? == UIA_TextControlTypeId, id: e.CachedAutomationId()?.to_string(), name: e.CachedName()?.to_string(), r }, e))
            };
            Ok((0..found.Length()?.min(200)).filter_map(|i| one(i).ok()).collect())
        }
    }
    fn page(&self, h: HWND) -> Option<Page> {
        page(&self.parts(h).ok()?.into_iter().map(|p| p.0).collect::<Vec<_>>())
    }
    /// Click on a part, wherever the window is.
    fn press(&self, h: HWND, part: &str) -> Result<()> {
        let e = self.parts(h)?.into_iter().find(|p| p.0.id == part).ok_or(E_FAIL)?.1;
        unsafe { e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke() }
    }
}

struct Open {
    h: HWND,
    at: Instant,
    story: Story,
    /// When to look for the picture again, and the one it had.
    again: Option<(Instant, Option<Pixels>)>,
}

fn run(rx: Receiver<Cmd>, post: Post<Event>) {
    let mut log = Log::new();
    let reader = match Reader::new() {
        Ok(r) => r,
        Err(e) => {
            log.say(&format!("cannot read: {e}"));
            return release();
        }
    };
    // The one for the next message is there already. Whoever is asked once by a screen reader has an answer ready later.
    for h in crate::wins::all().into_iter().filter(|h| is_popup(*h)) {
        hide(h);
        let n = reader.parts(h).map_or(0, |p| p.len());
        log.say(&format!("found one, {n} parts"));
    }
    let mut open: Option<Open> = None;
    let mut before: Option<(isize, Words)> = None;
    loop {
        let cmd = match &open {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(o) => rx.recv_timeout(if o.at.elapsed() < NEW || o.story.unsure() { SOON } else { LATER }),
        };
        match cmd {
            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Cmd::Badge(on)) => log.say(if on { "badge: on" } else { "badge: off" }),
            Ok(Cmd::Shown(h)) => {
                if let Some(o) = open.take() {
                    before = o.story.told.map(|w| (id(o.h), w)).or(before);
                }
                let ex = unsafe { GetWindowLongW(hwnd(h), GWL_EXSTYLE) } as u32;
                log.say(&format!("shown, unseen: {}", ex & UNSEEN == UNSEEN));
                let story = Story { before: before.as_ref().filter(|b| b.0 == h).map(|b| b.1.clone()), ..Default::default() };
                open = Some(Open { h: hwnd(h), at: Instant::now(), story, again: None });
            }
            Ok(c @ (Cmd::Open | Cmd::Close)) => {
                let Some(h) = open.as_ref().map(|o| o.h).filter(|h| unsafe { IsWindowVisible(*h) }.as_bool()) else {
                    log.say(&format!("{c:?}: gone"));
                    if c == Cmd::Open {
                        post(Event::Gone);
                    }
                    continue;
                };
                if c == Cmd::Open {
                    // It may come to the front.
                    let _ = unsafe { AllowSetForegroundWindow(pid(h)) };
                }
                let done = reader.press(h, if c == Cmd::Open { CARD } else { CROSS });
                log.say(&format!("{c:?}: {done:?}"));
                if c == Cmd::Open && done.is_err() {
                    post(Event::Gone);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        let Some(o) = &mut open else { continue };
        if !unsafe { IsWindowVisible(o.h) }.as_bool() {
            log.say(&format!("gone after {:.1} s", o.at.elapsed().as_secs_f32()));
            before = open.take().and_then(|o| Some((id(o.h), o.story.told?))).or(before);
            continue;
        }
        let began = Instant::now();
        let words = match reader.page(o.h) {
            Some(Page::Asks) => {
                log.say("asks something");
                unhide(o.h);
                lift(o.h);
                open = None;
                continue;
            }
            Some(Page::Words(w)) => Some(w),
            None => None,
        };
        match o.story.hears(words, o.at.elapsed()) {
            Step::Wait => {}
            Step::Tell(w) => {
                log.say(&format!("read in {} ms, {} ms after it came", began.elapsed().as_millis(), o.at.elapsed().as_millis()));
                let face = face_of(o.h, w.at, &mut log);
                // It comes from the network when it is seen for the first time.
                o.again = Some((Instant::now() + HALF, face.clone()));
                let pid = pid(o.h);
                post(Event::Said(Message { pid, exe: process_path(pid).unwrap_or_default(), title: w.title, body: w.body, face }));
            }
            Step::GiveUp => {
                let n = reader.parts(o.h).map_or(0, |p| p.iter().filter(|p| p.0.text).count());
                log.say(&format!("cannot be read, {n} texts"));
                unhide(o.h);
                if n >= 2 {
                    lift(o.h);
                } else {
                    OTHERS.lock().unwrap().push(id(o.h));
                }
                open = None;
                continue;
            }
        }
        if let (Some((when, had)), Some(w)) = (&o.again, &o.story.told) {
            if Instant::now() >= *when {
                let now = face_of(o.h, w.at, &mut log);
                if let Some(f) = now.filter(|f| Some(f) != had.as_ref()) {
                    post(Event::Face(w.title.clone(), f));
                }
                o.again = None;
            }
        }
    }
    log.say("stopped");
}

/// Read what comes, until told to stop. Nothing happens in between.
pub fn start(post: Post<Event>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    *TO.lock().unwrap() = Some(tx.clone());
    crate::util::thread("zalo", move || run(rx, post));
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(text: bool, id: &str, name: &str, x: i32, y: i32, w: i32, h: i32) -> Node {
        Node { text, id: id.into(), name: name.into(), r: RECT { left: x, top: y, right: x + w, bottom: y + h } }
    }
    /// A pop-up as it was read on a screen without scaling.
    fn said(body: &[Node]) -> Vec<Node> {
        let mut v = vec![part(false, "RootWebArea", "", 0, 0, 352, 82), part(false, CARD, "", 0, 0, 350, 80), part(true, "", "Mai Anh", 68, 17, 91, 21)];
        v.extend_from_slice(body);
        v.extend([part(false, CROSS, "", 328, 2, 20, 20), part(true, "", "b", 333, 7, 10, 10)]);
        v
    }
    fn hello() -> Vec<Node> {
        said(&[part(true, "", "Hello", 68, 44, 33, 19)])
    }
    fn words(title: &str, body: &str) -> Words {
        Words { title: title.into(), body: body.into(), at: (68, 40) }
    }

    #[test]
    fn tells_who_has_written_and_what() {
        assert_eq!(page(&hello()), Some(Page::Words(words("Mai Anh", "Hello"))));
        // In a group its members come with their names, and a face in between is a text of its own.
        let group = said(&[part(true, "", "xin chào ", 110, 44, 50, 19), part(true, "", "Lan: ", 68, 44, 42, 19), part(true, "", "👋", 160, 45, 17, 17)]);
        assert_eq!(page(&group), Some(Page::Words(words("Mai Anh", "Lan: xin chào 👋"))));
        // Half of it, as it was seen the very first time.
        assert_eq!(page(&hello()[2..4]), None);
        let mut asks = hello();
        asks.push(part(false, "znbutton-left", "", 200, 50, 60, 24));
        assert_eq!(page(&asks), Some(Page::Asks));
    }
    #[test]
    fn a_message_is_told_once() {
        let ms = Duration::from_millis;
        let (a, b) = (words("A", "Hello"), words("A", "[Sticker]"));
        let mut s = Story::default();
        assert_eq!(s.hears(None, ms(60)), Step::Wait);
        assert_eq!(s.hears(Some(a.clone()), ms(120)), Step::Wait, "it may still be writing");
        assert!(s.unsure());
        assert_eq!(s.hears(Some(a.clone()), ms(180)), Step::Tell(a.clone()));
        assert_eq!(s.hears(Some(a.clone()), ms(240)), Step::Wait);
        // The next one takes its place without the window going away.
        assert_eq!((s.hears(Some(b.clone()), ms(1500)), s.hears(Some(b.clone()), ms(1560))), (Step::Wait, Step::Tell(b.clone())));
        assert_eq!(s.hears(None, ms(9000)), Step::Wait, "it was read, so it is no riddle");
        // The next time the old words are there for a moment, unless somebody really wrote the same again.
        let mut s = Story { before: Some(b.clone()), ..Default::default() };
        assert!([60, 120, 180].iter().all(|t| s.hears(Some(b.clone()), ms(*t)) == Step::Wait));
        assert_eq!(s.hears(Some(b.clone()), ms(420)), Step::Tell(b));
        // A name alone waits for its words.
        let (mut s, half) = (Story::default(), words("A", ""));
        assert!([60, 120, 180].iter().all(|t| s.hears(Some(half.clone()), ms(*t)) == Step::Wait));
        assert_eq!((s.hears(Some(a.clone()), ms(240)), s.hears(Some(a.clone()), ms(300))), (Step::Wait, Step::Tell(a)));
        assert_eq!(Story::default().hears(None, ms(1600)), Step::GiveUp);
    }
    #[test]
    fn a_pop_up_is_small_and_on_top() {
        let is = |style, ex, size, dpi| looks(style, ex, size, dpi);
        assert!(is(0x14020000, 0x200008, (352, 82), 96) && is(0x14020000, 0x200008, (704, 164), 192));
        assert!(!is(0x14020000, 0x200000, (352, 82), 96), "below others");
        assert!(!is(0x16CF0000, 0x200108, (700, 400), 96), "the window itself");
        assert!(!is(0x14020000, 0x200008, (352, 82), 240), "too small for this screen");
    }
    #[test]
    fn the_picture_is_left_of_the_words() {
        let mut p = Pixels { w: 352, h: 82, bgra: vec![200; 352 * 82 * 4] };
        assert_eq!(face(&p, (68, 40), 96), None, "nothing to be seen there");
        for (x, y) in [(8usize, 14usize), (59, 65)] {
            p.bgra[(y * 352 + x) * 4] = 10;
        }
        let f = face(&p, (68, 40), 96).unwrap();
        assert_eq!((f.w, f.h, f.bgra[0], f.bgra[f.bgra.len() - 4], f.bgra[3]), (52, 52, 10, 10, 255));
        assert!(face(&p, (68, 10), 96).is_none() && face(&p, (20, 40), 96).is_none() && face(&p, (400, 40), 96).is_none());
    }
    #[test]
    fn what_was_put_out_of_sight_comes_back_as_it_was() {
        unsafe {
            let h = CreateWindowExW(WS_EX_TOPMOST, w!("Static"), None, WS_POPUP, 10, 10, 352, 82, None, None, None, None).unwrap();
            let ex = || GetWindowLongW(h, GWL_EXSTYLE) as u32;
            let before = ex();
            hide(h);
            hide(h);
            assert_eq!(ex() & UNSEEN, UNSEEN);
            unhide(h);
            assert_eq!(ex(), before);
            // One that never was hidden stays what it is.
            unhide(h);
            assert_eq!(ex(), before);
            let _ = DestroyWindow(h);
        }
    }
}
