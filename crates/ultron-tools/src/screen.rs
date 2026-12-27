//! Looking at the screen and acting on it.
//!
//! A look gives the model a picture and a numbered list of what can be pressed. Actions name an
//! element by its number, or a point of the last picture. Every action is followed by a new
//! look, so the model always sees what its action did before it decides on the next one.
//!
//! The user has priority: when they use the mouse or keyboard after the model looked, and the
//! screen changed because of it, the action is not carried out and the model gets to look again.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use ultron_core::Rect;

use crate::capture::{self, EncodedImage, Fingerprint, ImageBudget, MonitorArea, ScreenTransform};
use crate::displays;
use crate::input::{self, ComputerAction, MouseButton};
use crate::ocr;
use crate::risk::{self, Judgement, Program};
use crate::uia::{self, Kind, Pressed, Probe, UiElement, Uia};
use crate::watch::{self, Moment};
use crate::windows_list::{self, WindowId, WindowInfo};

/// Elements found by reading the picture get numbers from here on.
const FIRST_READ_ID: u32 = 9001;
/// With fewer elements than this a program is taken to describe nothing (games, canvases).
const FEW_ELEMENTS: usize = 8;
/// How long the mouse and keyboard stay watched after the last screen tool.
const WATCH_FOR: Duration = Duration::from_secs(90);
/// The user has stopped using the PC after this long without input.
const HANDS_OFF: Duration = Duration::from_millis(700);
/// Smaller changes of the picture are a blinking caret or a clock.
const SAME_PICTURE: f32 = 0.004;

/// What a look returns.
#[derive(Debug, Clone)]
pub struct View {
    pub text: String,
    pub image: EncodedImage,
}

/// What an action did and what the screen looks like now.
#[derive(Debug, Clone)]
pub struct Acted {
    pub report: String,
    pub view: Option<View>,
}

#[derive(Debug, Clone, Default)]
pub struct Look {
    /// Which screen; the one with the active window when missing.
    pub monitor: Option<String>,
    /// Zoom: `[left, top, right, bottom]` on the grid of the whole screen.
    pub region: Option<[f64; 4]>,
}

/// How to press an element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Press {
    /// Through the program's own interface when it has one, else with the mouse.
    Best,
    /// Always with the mouse.
    Mouse {
        button: MouseButton,
        count: u8,
        holding: Vec<String>,
    },
}

#[derive(Default)]
struct Seen {
    transform: Option<ScreenTransform>,
    /// The window the elements came from and the actions are meant for.
    window: Option<WindowId>,
    looked_at: Option<Moment>,
    picture: Option<Fingerprint>,
    elements: Vec<UiElement>,
    /// Desktop rectangles of text found by reading the picture.
    read: HashMap<u32, Rect>,
}

/// What must not have changed since the last look for an action to make sense.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needs {
    /// For coordinates.
    SamePicture,
    /// For numbered elements and the keyboard.
    SameWindow,
}

type PointHandler = Box<dyn Fn(i32, i32) + Send + Sync>;

/// Eyes and hands. One per process: the numbers of the elements belong to the last look. All
/// methods block and belong on a blocking thread.
#[derive(Default)]
pub struct Screen {
    uia: Uia,
    seen: Mutex<Seen>,
    on_point: Mutex<Option<PointHandler>>,
}

impl Screen {
    pub fn new() -> Self {
        Self::default()
    }

    /// Called with the desktop pixel that is about to be clicked, to show it to the user.
    pub fn on_point(&self, handler: impl Fn(i32, i32) + Send + Sync + 'static) {
        *self.on_point.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(handler));
    }

    fn announce(&self, (x, y): (i32, i32)) {
        let handler = self.on_point.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(handler) = handler.as_ref() {
            handler(x, y);
        }
    }

    fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The user just used the mouse because we asked them to (a confirmation): that is not a
    /// sign that they took over.
    pub fn excuse_user_activity(&self) {
        let mut seen = self.seen();
        if seen.looked_at.is_some() {
            seen.looked_at = Some(watch::moment());
        }
    }

    /// The text the user has selected.
    pub fn selected_text(&self) -> Option<String> {
        self.uia.selected_text()
    }

    /// Forgets the last look, at the end of a task.
    pub fn forget(&self) {
        *self.seen() = Seen::default();
    }

    /// Looks at a screen.
    pub fn look(&self, look: &Look, budget: ImageBudget) -> Result<View, String> {
        watch::arm(WATCH_FOR);
        let monitors = capture::monitors();
        let front = windows_list::target();
        let current = front
            .as_ref()
            .and_then(|window| capture::monitor_of_window(window.id));
        let monitor = match look.monitor.as_deref().map(str::trim) {
            Some(wanted) if !wanted.is_empty() => displays::pick(&monitors, wanted, current)?,
            // A zoom refers to the picture the model already has.
            _ => {
                let rect = look
                    .region
                    .and_then(|_| self.seen().transform)
                    .map(|transform| transform.monitor_rect)
                    .or(current);
                monitors
                    .iter()
                    .find(|m| Some(m.rect) == rect)
                    .or_else(|| monitors.iter().find(|m| m.primary))
                    .or_else(|| monitors.first())
                    .copied()
                    .ok_or("no screen is connected")?
            }
        };
        let windows = windows_list::user_windows();
        // On another screen the frontmost window there is what the model wants to work with.
        let window = if current == Some(monitor.rect) {
            front
        } else {
            windows
                .iter()
                .find(|window| {
                    !window.minimized && capture::monitor_of_window(window.id) == Some(monitor.rect)
                })
                .cloned()
        };

        let looked_at = watch::moment();
        let pixels = capture::grab(monitor.rect, true)?;
        let picture = Fingerprint::of(&pixels);
        let transform = ScreenTransform {
            monitor_rect: monitor.rect,
        };

        let (elements, left_out, read) = self.read_elements(window.as_ref(), &monitor, &pixels);

        let (image, zoomed) = match look.region {
            Some(region) => {
                let area = transform.region_to_desktop(region);
                (capture::encode(&capture::grab(area, true)?, budget)?, true)
            }
            None => (capture::encode(&pixels, budget)?, false),
        };

        let text = describe_view(&ViewFacts {
            monitors: &monitors,
            monitor: &monitor,
            window: window.as_ref(),
            windows: &windows,
            elements: &elements,
            left_out,
            transform,
            zoomed: look.region.filter(|_| zoomed),
        });

        *self.seen() = Seen {
            transform: Some(transform),
            window: window.map(|window| window.id),
            looked_at: Some(looked_at),
            picture: Some(picture),
            elements,
            read,
        };
        Ok(View { text, image })
    }

    /// What can be pressed: from the program itself, and by reading the picture where the
    /// program tells nothing.
    fn read_elements(
        &self,
        window: Option<&WindowInfo>,
        monitor: &MonitorArea,
        pixels: &capture::Pixels,
    ) -> (Vec<UiElement>, usize, HashMap<u32, Rect>) {
        let Some(window) = window else {
            return Default::default();
        };
        let mut parts = windows_list::popups_of(window);
        parts.push(window.id);
        let raw = self.uia.snapshot(parts).unwrap_or_else(|error| {
            tracing::debug!(%error, "no elements from the program");
            Vec::new()
        });
        let on_monitor: Vec<UiElement> = raw
            .into_iter()
            .filter(|element| overlaps(element.rect, monitor.rect))
            .collect();
        let (mut elements, left_out) = uia::condense(on_monitor);
        let mut read = HashMap::new();
        let usable = elements
            .iter()
            .filter(|element| element.kind.is_interactive())
            .count();
        if usable < FEW_ELEMENTS {
            let lines = ocr::read(pixels).unwrap_or_else(|error| {
                tracing::debug!(%error, "the picture could not be read");
                Vec::new()
            });
            for (index, line) in lines.into_iter().take(80).enumerate() {
                let rect = Rect::new(
                    line.rect.x + monitor.rect.x,
                    line.rect.y + monitor.rect.y,
                    line.rect.width,
                    line.rect.height,
                );
                if !overlaps(rect, window.rect) {
                    continue;
                }
                let id = FIRST_READ_ID + index as u32;
                read.insert(id, rect);
                elements.push(UiElement {
                    id,
                    kind: Kind::SeenText,
                    name: line.text,
                    value: None,
                    rect,
                    enabled: true,
                    focused: false,
                    password: false,
                    checked: None,
                    selected: false,
                    expanded: None,
                });
            }
        }
        (elements, left_out, read)
    }

    /// Mouse and keyboard on the grid of the last look.
    pub fn computer(&self, action: &ComputerAction, budget: ImageBudget) -> Result<Acted, String> {
        if let ComputerAction::Wait { ms } = action {
            std::thread::sleep(Duration::from_millis(*ms));
            return Ok(self.after(format!("waited {ms} ms"), budget));
        }
        let needs_point = matches!(
            action,
            ComputerAction::Click { .. }
                | ComputerAction::Move { .. }
                | ComputerAction::Drag { .. }
                | ComputerAction::Scroll { at: Some(_), .. }
        );
        let transform = self.seen().transform;
        let transform = match transform {
            Some(transform) => transform,
            None if needs_point => {
                let view = self.look(&Look::default(), budget)?;
                return Ok(Acted {
                    report: "NOT DONE: you have not looked at the screen yet, so the coordinates \
                             were a guess. Here it is; choose again."
                        .to_owned(),
                    view: Some(view),
                });
            }
            None => ScreenTransform {
                monitor_rect: Rect::default(),
            },
        };
        let needs = if needs_point {
            Needs::SamePicture
        } else {
            Needs::SameWindow
        };
        if let Some(refused) = self.stale(needs, budget)? {
            return Ok(refused);
        }
        let to_desktop = |(x, y): (f64, f64)| transform.to_desktop(x, y);
        let report = match action {
            ComputerAction::Click {
                at,
                button,
                count,
                holding,
            } => {
                let (x, y) = to_desktop(*at);
                self.click(x, y, *button, *count, holding)?
            }
            ComputerAction::Move { at } => {
                let (x, y) = to_desktop(*at);
                self.bring_target_to_front(None)?;
                self.announce((x, y));
                input::glide_to(x, y)?;
                "moved the pointer".to_owned()
            }
            ComputerAction::Drag { from, to } => {
                let (from, to) = (to_desktop(*from), to_desktop(*to));
                check_reachable_at(from.0, from.1)?;
                self.announce(from);
                input::drag(from, to)?;
                "dragged".to_owned()
            }
            ComputerAction::Scroll { at, down, right } => {
                let point = match at {
                    Some(at) => to_desktop(*at),
                    // The wheel goes to the window under the pointer.
                    None => self
                        .middle_of_target()
                        .ok_or("there is no window to scroll")?,
                };
                check_reachable_at(point.0, point.1)?;
                input::glide_to(point.0, point.1)?;
                input::scroll(*down, *right)?;
                "scrolled".to_owned()
            }
            ComputerAction::Type { text, submit } => {
                self.bring_target_to_front(None)?;
                self.type_here(text, *submit)?
            }
            ComputerAction::Keys { chord, repeat } => {
                self.bring_target_to_front(None)?;
                input::wait_for_free_modifiers()?;
                input::press_chord(chord, *repeat)?;
                format!("pressed {}", chord.join("+"))
            }
            ComputerAction::Wait { .. } => String::new(),
        };
        Ok(self.after(report, budget))
    }

    /// Presses the element with this number.
    pub fn press(&self, id: u32, how: &Press, budget: ImageBudget) -> Result<Acted, String> {
        let name = self.name_of(id);
        let read = self.seen().read.get(&id).copied();
        let needs = if read.is_some() {
            Needs::SamePicture
        } else {
            Needs::SameWindow
        };
        if let Some(refused) = self.stale(needs, budget)? {
            return Ok(refused);
        }
        let mouse = |x: i32, y: i32| match how {
            Press::Best => self.click(x, y, MouseButton::Left, 1, &[]),
            Press::Mouse {
                button,
                count,
                holding,
            } => self.click(x, y, *button, *count, holding),
        };
        if let Some(rect) = read {
            let report = mouse(rect.x + rect.width / 2, rect.y + rect.height / 2)?;
            return Ok(self.after(format!("{report} on {name}"), budget));
        }
        self.bring_target_to_front(None)?;
        let report = match how {
            Press::Best => {
                if let Some(at) = self.middle_of(id) {
                    self.announce(at);
                }
                match self.uia.press(id)? {
                    Pressed::Directly(what) => format!("{what} {name}"),
                    Pressed::WithMouse { x, y } => format!("{} on {name}", mouse(x, y)?),
                }
            }
            Press::Mouse { .. } => {
                let (x, y) = self.uia.locate(id)?;
                format!("{} on {name}", mouse(x, y)?)
            }
        };
        Ok(self.after(report, budget))
    }

    /// Writes into a field, or where the keyboard focus is when no element is given.
    pub fn write(
        &self,
        id: Option<u32>,
        text: &str,
        replace: bool,
        submit: bool,
        budget: ImageBudget,
    ) -> Result<Acted, String> {
        if let Some(refused) = self.stale(Needs::SameWindow, budget)? {
            return Ok(refused);
        }
        self.bring_target_to_front(None)?;
        let Some(id) = id else {
            if replace {
                input::press_chord(&["Ctrl".to_owned(), "A".to_owned()], 1)?;
            }
            let report = self.type_here(text, submit)?;
            return Ok(self.after(report, budget));
        };

        let name = self.name_of(id);
        if self.seen().read.contains_key(&id) {
            return Err(
                "that is only text in the picture; click the field first and then type \
                        without `id`"
                    .to_owned(),
            );
        }
        // The keyboard is what every program understands: web pages in particular miss text
        // that was put into a field behind their back.
        if !self.uia.focus(id)? {
            let (x, y) = self.uia.locate(id)?;
            self.click(x, y, MouseButton::Left, 1, &[])?;
            std::thread::sleep(Duration::from_millis(80));
        }
        if replace {
            input::wait_for_free_modifiers()?;
            input::press_chord(&["Ctrl".to_owned(), "A".to_owned()], 1)?;
            std::thread::sleep(Duration::from_millis(40));
            if text.is_empty() {
                input::press_chord(&["Delete".to_owned()], 1)?;
            }
        }
        let mut report = self.type_here(text, false)?;
        std::thread::sleep(Duration::from_millis(80));
        let arrived = |value: Option<String>| {
            // Unknown counts as fine: password fields and many editors do not tell.
            value.is_none_or(|value| value.is_empty() && text.is_empty() || holds(&value, text))
        };
        if !arrived(self.uia.value(id)) {
            if replace && self.uia.set_value(id, text.to_owned()).is_ok() {
                report = "wrote the text".to_owned();
            } else {
                report.push_str(" (the field shows something else; check the picture)");
            }
        }
        if submit {
            input::press_chord(&["Enter".to_owned()], 1)?;
            report.push_str(" and pressed Enter");
        }
        Ok(self.after(format!("{report} in {name}"), budget))
    }

    fn type_here(&self, text: &str, submit: bool) -> Result<String, String> {
        input::wait_for_free_modifiers()?;
        let started = watch::moment();
        let panics = watch::panic_count();
        let front = windows_list::foreground();
        input::type_text(text, || {
            if watch::panic_count() != panics {
                return Err("the user pressed Escape twice: stop".to_owned());
            }
            if watch::user_acted_since(started) {
                return Err(
                    "the user started using the mouse or keyboard while I was typing, so \
                            I stopped; look at the screen to see how far it got"
                        .to_owned(),
                );
            }
            // Otherwise the rest would land in whatever popped up.
            let now = windows_list::foreground();
            if let (Some(front), Some(now)) = (front, now)
                && !windows_list::same_root(front, now)
            {
                return Err(
                    "another window came to the front while I was typing, so I stopped; \
                            look at the screen again"
                        .to_owned(),
                );
            }
            Ok(())
        })?;
        if submit {
            input::press_chord(&["Enter".to_owned()], 1)?;
        }
        Ok(format!(
            "typed {} characters{}",
            text.chars().count(),
            if submit { " and pressed Enter" } else { "" }
        ))
    }

    fn click(
        &self,
        x: i32,
        y: i32,
        button: MouseButton,
        count: u8,
        holding: &[String],
    ) -> Result<String, String> {
        // The window under the point may be covered by one of ours or by another program.
        self.bring_target_to_front(Some((x, y)))?;
        check_reachable_at(x, y)?;
        self.announce((x, y));
        input::click_at(x, y, button, count, holding)?;
        Ok(match (button, count) {
            (MouseButton::Right, _) => "right-clicked",
            (MouseButton::Middle, _) => "middle-clicked",
            (_, 1) => "clicked",
            (_, 2) => "double-clicked",
            _ => "triple-clicked",
        }
        .to_owned())
    }

    /// Makes sure the input goes to the window the model looked at: not to one of Ultron's, and
    /// not to a window on the other screen. With a point, only what covers the point matters.
    fn bring_target_to_front(&self, point: Option<(i32, i32)>) -> Result<(), String> {
        let target = self
            .seen()
            .window
            .and_then(windows_list::describe)
            .or_else(windows_list::target);
        let covered =
            |(x, y): (i32, i32)| windows_list::at_point(x, y).is_some_and(|w| is_own(w.id));
        let wrong = match point {
            Some(point) => covered(point),
            None => match windows_list::foreground().and_then(windows_list::describe) {
                None => true,
                Some(front) => match &target {
                    // A dialog of the same program is where its input belongs.
                    Some(target) => front.pid != target.pid,
                    None => is_own(front.id),
                },
            },
        };
        if wrong && let Some(target) = &target {
            windows_list::focus(target.id)?;
            std::thread::sleep(Duration::from_millis(80));
        }
        if point.is_some_and(covered) {
            return Err("one of Ultron's own windows covers that point".to_owned());
        }
        if point.is_none()
            && let Some(front) = windows_list::foreground().and_then(windows_list::describe)
        {
            check_reachable(&front)?;
        }
        Ok(())
    }

    /// Lets the user finish what they are doing, and makes sure the action still means what the
    /// model thinks it does. Otherwise returns a refusal with a new look.
    fn stale(&self, needs: Needs, budget: ImageBudget) -> Result<Option<Acted>, String> {
        watch::arm(WATCH_FOR);
        let (looked_at, transform, picture, window) = {
            let seen = self.seen();
            (
                seen.looked_at,
                seen.transform,
                seen.picture.clone(),
                seen.window,
            )
        };
        if !looked_at.is_some_and(watch::user_acted_since) {
            return Ok(None);
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        while watch::user_idle_for().is_some_and(|idle| idle < HANDS_OFF) {
            if Instant::now() >= deadline {
                return Err(
                    "NOT DONE: the user is using the mouse or keyboard right now. Wait, \
                            or ask whether to go on."
                        .to_owned(),
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        self.excuse_user_activity();
        let unchanged = match needs {
            Needs::SamePicture => match (transform, picture) {
                (Some(transform), Some(before)) => capture::grab(transform.monitor_rect, true)
                    .is_ok_and(|now| Fingerprint::of(&now).difference(&before) < SAME_PICTURE),
                _ => false,
            },
            Needs::SameWindow => match (windows_list::foreground(), window) {
                (Some(front), Some(window)) => {
                    windows_list::same_root(front, window) || is_own(front)
                }
                _ => true,
            },
        };
        if unchanged {
            return Ok(None);
        }
        let view = self.look(&Look::default(), budget)?;
        Ok(Some(Acted {
            report: "NOT DONE: the user used the PC and the screen changed since your last look. \
                     This is what it looks like now; decide again."
                .to_owned(),
            view: Some(view),
        }))
    }

    /// Waits for the screen to come to rest and looks at it.
    fn after(&self, report: String, budget: ImageBudget) -> Acted {
        self.settle();
        // An action often opens a window; follow it, unless it is on a screen that the model
        // is not working on and nothing came to the front.
        let view = match self.look(&Look::default(), budget) {
            Ok(view) => Some(view),
            Err(error) => {
                tracing::warn!(%error, "no picture after the action");
                None
            }
        };
        Acted { report, view }
    }

    fn settle(&self) {
        const STEP: Duration = Duration::from_millis(110);
        let area = self
            .seen()
            .transform
            .map(|transform| transform.monitor_rect)
            .or_else(|| windows_list::target().and_then(|w| capture::monitor_of_window(w.id)));
        let deadline = Instant::now() + Duration::from_millis(1800);
        // Something has to be given the chance to start changing.
        std::thread::sleep(Duration::from_millis(160));
        let Some(area) = area else { return };
        let mut before: Option<Fingerprint> = None;
        while Instant::now() < deadline {
            let Ok(pixels) = capture::grab(area, false) else {
                return;
            };
            let now = Fingerprint::of(&pixels);
            if before.is_some_and(|before| now.difference(&before) < SAME_PICTURE) {
                return;
            }
            before = Some(now);
            std::thread::sleep(STEP);
        }
    }

    fn name_of(&self, id: u32) -> String {
        self.seen()
            .elements
            .iter()
            .find(|element| element.id == id)
            .map_or_else(
                || format!("[{id}]"),
                |element| format!("{} \"{}\"", element.kind.label(), element.name),
            )
    }

    fn middle_of(&self, id: u32) -> Option<(i32, i32)> {
        let seen = self.seen();
        let rect = seen.elements.iter().find(|element| element.id == id)?.rect;
        Some((rect.x + rect.width / 2, rect.y + rect.height / 2))
    }

    fn middle_of_target(&self) -> Option<(i32, i32)> {
        let target = self
            .seen()
            .window
            .and_then(windows_list::describe)
            .or_else(windows_list::target)?;
        Some((
            target.rect.x + target.rect.width / 2,
            target.rect.y + target.rect.height / 2,
        ))
    }

    /// The program that an action on the last look is meant for.
    fn target_program(&self) -> Program {
        let window = self.seen().window;
        window
            .and_then(windows_list::describe)
            .or_else(windows_list::target)
            .map(program_of)
            .unwrap_or_default()
    }

    /// The keyboard focus as the program reports it. While Ultron's own confirmation is in
    /// front that would be ours, so the focus of the last look is used instead.
    fn focus_now(&self) -> Probe {
        let own_in_front = windows_list::foreground()
            .and_then(windows_list::describe)
            .is_none_or(|window| window.pid == std::process::id());
        if !own_in_front && let Some(probe) = self.uia.focused() {
            return probe;
        }
        self.seen()
            .elements
            .iter()
            .find(|element| element.focused)
            .map(probe_of)
            .unwrap_or_default()
    }

    /// How serious an action is, and what it would act on, in words.
    pub fn judge_computer(&self, action: &ComputerAction) -> (Judgement, String) {
        let transform = self.seen().transform;
        let at_point = |at: (f64, f64)| {
            let Some(transform) = transform else {
                return (Probe::default(), Program::default());
            };
            let (x, y) = transform.to_desktop(at.0, at.1);
            let under = windows_list::at_point(x, y);
            let own = under
                .as_ref()
                .is_none_or(|window| window.pid == std::process::id());
            let from_look = || {
                // The smallest element of the last look around this point.
                self.seen()
                    .elements
                    .iter()
                    .filter(|element| contains_point(element.rect, x, y))
                    .min_by_key(|element| {
                        i64::from(element.rect.width) * i64::from(element.rect.height)
                    })
                    .map(probe_of)
                    .unwrap_or_default()
            };
            let mut probe = if own {
                from_look()
            } else {
                self.uia
                    .at_point(x, y)
                    .filter(|probe| !probe.name.is_empty())
                    .unwrap_or_else(from_look)
            };
            // Labels inside a button hide the button; its name is what counts.
            if probe.name.is_empty() {
                probe = from_look();
            }
            let program = match under {
                Some(window) if !own => program_of(window),
                _ => self.target_program(),
            };
            (probe, program)
        };
        match action {
            ComputerAction::Click { at, button, .. } => {
                let (probe, program) = at_point(*at);
                let judged = if *button == MouseButton::Right {
                    Judgement::harmless()
                } else {
                    risk::press(&probe, &program)
                };
                (judged, describe_target(&probe, &program))
            }
            ComputerAction::Type { text, submit } => {
                let (focus, program) = (self.focus_now(), self.target_program());
                (
                    risk::typing(text, *submit, &focus, &program),
                    describe_target(&focus, &program),
                )
            }
            ComputerAction::Keys { chord, .. } => {
                let (focus, program) = (self.focus_now(), self.target_program());
                (
                    risk::keys(chord, &focus, &program),
                    describe_target(&focus, &program),
                )
            }
            ComputerAction::Move { .. }
            | ComputerAction::Scroll { .. }
            | ComputerAction::Drag { .. }
            | ComputerAction::Wait { .. } => (Judgement::harmless(), String::new()),
        }
    }

    pub fn judge_press(&self, id: u32, how: &Press) -> (Judgement, String) {
        let probe = self.probe_by_id(id);
        let program = self.target_program();
        let right = matches!(
            how,
            Press::Mouse {
                button: MouseButton::Right,
                ..
            }
        );
        let judged = if right {
            Judgement::harmless()
        } else {
            risk::press(&probe, &program)
        };
        (judged, describe_target(&probe, &program))
    }

    pub fn judge_write(&self, id: Option<u32>, text: &str, submit: bool) -> (Judgement, String) {
        let focus = match id {
            Some(id) => self.probe_by_id(id),
            None => self.focus_now(),
        };
        let program = self.target_program();
        (
            risk::typing(text, submit, &focus, &program),
            describe_target(&focus, &program),
        )
    }

    fn probe_by_id(&self, id: u32) -> Probe {
        self.seen()
            .elements
            .iter()
            .find(|element| element.id == id)
            .map(probe_of)
            .unwrap_or_default()
    }
}

fn is_own(window: WindowId) -> bool {
    windows_list::describe(window).is_some_and(|window| window.pid == std::process::id())
}

fn probe_of(element: &UiElement) -> Probe {
    Probe {
        name: element.name.clone(),
        kind: Some(element.kind),
        password: element.password,
    }
}

fn program_of(window: WindowInfo) -> Program {
    Program {
        process: window.process,
        title: window.title,
        class: window.class,
    }
}

/// `"Gönder" (WhatsApp)` for the confirmation card.
fn describe_target(probe: &Probe, program: &Program) -> String {
    let place = if program.title.is_empty() {
        &program.process
    } else {
        &program.title
    };
    match (probe.name.trim(), place.as_str()) {
        ("", "") => String::new(),
        ("", place) => place.to_owned(),
        (name, "") => format!("“{name}”"),
        (name, place) => format!("“{name}” ({place})"),
    }
}

fn check_reachable_at(x: i32, y: i32) -> Result<(), String> {
    match windows_list::at_point(x, y) {
        Some(window) => check_reachable(&window),
        None => Ok(()),
    }
}

fn check_reachable(window: &WindowInfo) -> Result<(), String> {
    if windows_list::is_out_of_reach(window.pid) {
        return Err(format!(
            "`{}` runs as administrator, and Windows does not let Ultron click or type there. \
             Tell the user to do this step.",
            window.title
        ));
    }
    Ok(())
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

fn contains_point(rect: Rect, x: i32, y: i32) -> bool {
    x >= rect.x && y >= rect.y && x < rect.x + rect.width && y < rect.y + rect.height
}

/// Whether a field's content has the text in it, apart from line ends and spacing that programs
/// change on their own (phone numbers, code editors).
fn holds(value: &str, text: &str) -> bool {
    let plain = |text: &str| -> String { text.chars().filter(|c| !c.is_whitespace()).collect() };
    plain(value).contains(&plain(text))
}

struct ViewFacts<'a> {
    monitors: &'a [MonitorArea],
    monitor: &'a MonitorArea,
    window: Option<&'a WindowInfo>,
    windows: &'a [WindowInfo],
    elements: &'a [UiElement],
    left_out: usize,
    transform: ScreenTransform,
    zoomed: Option<[f64; 4]>,
}

/// The text that comes with a picture.
fn describe_view(facts: &ViewFacts<'_>) -> String {
    let mut out = String::new();
    match facts.zoomed {
        Some([left, top, right, bottom]) => out.push_str(&format!(
            "The picture is an enlarged part of screen {} (x {left}-{right}, y {top}-{bottom}). \
             Coordinates still refer to the whole screen, 0-999 on both axes.\n",
            facts.monitor.number
        )),
        None => out.push_str(&format!(
            "The picture shows screen {} of {}{}. Coordinates are 0-999 on both axes, from the \
             top left corner of this screen.\n",
            facts.monitor.number,
            facts.monitors.len(),
            if facts.monitor.primary {
                " (the main screen)"
            } else {
                ""
            }
        )),
    }
    match facts.window {
        Some(window) => out.push_str(&format!(
            "Active window: \"{}\" ({})\n",
            window.title, window.process
        )),
        None => out.push_str("No window is open on this screen.\n"),
    }
    let others: Vec<String> = facts
        .windows
        .iter()
        .filter(|window| facts.window.is_none_or(|active| active.id != window.id))
        .take(8)
        .map(|window| {
            let place = if window.minimized {
                "minimized".to_owned()
            } else {
                capture::monitor_of_window(window.id)
                    .and_then(|rect| facts.monitors.iter().find(|m| m.rect == rect))
                    .map_or_else(String::new, |m| format!("screen {}", m.number))
            };
            let title: String = window.title.chars().take(60).collect();
            format!("\"{title}\" ({}, {place})", window.process)
        })
        .collect();
    if !others.is_empty() {
        out.push_str(&format!("Other open windows: {}\n", others.join("; ")));
    }
    if facts.elements.is_empty() {
        out.push_str("The program does not describe its controls; use the picture.\n");
        return out;
    }
    out.push_str(
        "\nControls of the active window. Prefer their numbers (ui_click, ui_type) over \
         coordinates:\n",
    );
    out.push_str(&uia::format_elements(facts.elements, |x, y| {
        facts.transform.to_grid(x, y)
    }));
    if facts.left_out > 0 {
        out.push_str(&format!(
            "({} more controls are not listed; scroll or zoom to get to them)\n",
            facts.left_out
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(id: u32, kind: Kind, name: &str, rect: Rect) -> UiElement {
        UiElement {
            id,
            kind,
            name: name.to_owned(),
            value: None,
            rect,
            enabled: true,
            focused: false,
            password: false,
            checked: None,
            selected: false,
            expanded: None,
        }
    }

    #[test]
    fn the_description_names_the_screen_and_the_controls() {
        let left = MonitorArea {
            number: 2,
            rect: Rect::new(-1080, -383, 1080, 1920),
            primary: false,
        };
        let main = MonitorArea {
            number: 1,
            rect: Rect::new(0, 0, 1920, 1080),
            primary: true,
        };
        let window = WindowInfo {
            id: WindowId(1),
            title: "Adsız - Not Defteri".into(),
            process: "notepad".into(),
            class: "Notepad".into(),
            rect: left.rect,
            minimized: false,
            maximized: true,
            pid: 1,
        };
        let elements = [element(
            7,
            Kind::Button,
            "Kaydet",
            Rect::new(-590, 527, 100, 100),
        )];
        let text = describe_view(&ViewFacts {
            monitors: &[main, left],
            monitor: &left,
            window: Some(&window),
            windows: std::slice::from_ref(&window),
            elements: &elements,
            left_out: 3,
            transform: ScreenTransform {
                monitor_rect: left.rect,
            },
            zoomed: None,
        });
        assert!(text.contains("screen 2 of 2"), "{text}");
        assert!(text.contains("Adsız - Not Defteri"), "{text}");
        assert!(text.contains("[7] button \"Kaydet\" @500,500"), "{text}");
        assert!(text.contains("3 more controls"), "{text}");
        assert!(!text.contains("Other open windows"), "{text}");
    }

    #[test]
    fn typed_text_is_recognised_in_a_field_that_formats_it() {
        assert!(holds("0532 123 45 67", "05321234567"));
        assert!(holds("bir\r\niki", "bir\niki"));
        assert!(!holds("adres çubuğu", "youtube.com"));
    }

    #[test]
    fn elements_on_the_last_look_decide_how_serious_a_press_is() {
        let screen = Screen::new();
        *screen.seen() = Seen {
            elements: vec![
                element(1, Kind::Button, "Gönder", Rect::new(0, 0, 10, 10)),
                element(2, Kind::Button, "Yeni", Rect::new(0, 20, 10, 10)),
            ],
            ..Default::default()
        };
        let (send, target) = screen.judge_press(1, &Press::Best);
        assert_eq!(send.tier, ultron_core::chat::SafetyTier::T3);
        assert!(target.contains("Gönder"));
        let (new, _) = screen.judge_press(2, &Press::Best);
        assert_eq!(new.tier, ultron_core::chat::SafetyTier::T1);
    }
}
