//! What is on a window, by name: buttons, fields, links, list entries, with a number for each.
//!
//! Windows UI Automation describes a window as a tree of elements. Reading it gives the model
//! something far more dependable than pixels: it picks `[12] button "Kaydet"`, and we press
//! exactly that. The whole window is read in one call to the other program.
//!
//! All UI Automation objects live on one thread of their own. A program that hangs would hang
//! whoever asks it, so every request has a time limit; a thread that misses it is abandoned and
//! replaced.

use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;
use ultron_core::Rect;
use windows::Win32::Foundation::{HWND, LPARAM, POINT};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetClassNameW, IsWindowVisible};
use windows::core::{BOOL, BSTR, Interface};

use crate::windows_list::WindowId;

const SNAPSHOT_LIMIT: Duration = Duration::from_secs(6);
const ACTION_LIMIT: Duration = Duration::from_secs(4);
const PROBE_LIMIT: Duration = Duration::from_millis(1500);

/// One element of a window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UiElement {
    /// What the model calls it. Numbers are not reused, so a stale one is noticed.
    pub id: u32,
    pub kind: Kind,
    pub name: String,
    /// Contents of a field, position of a slider.
    pub value: Option<String>,
    pub rect: Rect,
    pub enabled: bool,
    pub focused: bool,
    pub password: bool,
    pub checked: Option<bool>,
    pub selected: bool,
    pub expanded: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Button,
    CheckBox,
    RadioButton,
    ComboBox,
    Edit,
    Link,
    ListItem,
    TreeItem,
    MenuItem,
    Tab,
    Slider,
    Row,
    Document,
    /// Text found by reading the picture, where the program describes nothing.
    SeenText,
    /// A label; context, not something to press.
    Text,
    Heading,
    Other,
}

impl Kind {
    fn from_control_type(kind: UIA_CONTROLTYPE_ID) -> Self {
        #[allow(non_upper_case_globals)]
        match kind {
            UIA_ButtonControlTypeId | UIA_SplitButtonControlTypeId => Kind::Button,
            UIA_CheckBoxControlTypeId => Kind::CheckBox,
            UIA_RadioButtonControlTypeId => Kind::RadioButton,
            UIA_ComboBoxControlTypeId => Kind::ComboBox,
            UIA_EditControlTypeId | UIA_SpinnerControlTypeId => Kind::Edit,
            UIA_HyperlinkControlTypeId => Kind::Link,
            UIA_ListItemControlTypeId => Kind::ListItem,
            UIA_TreeItemControlTypeId => Kind::TreeItem,
            UIA_MenuItemControlTypeId => Kind::MenuItem,
            UIA_TabItemControlTypeId => Kind::Tab,
            UIA_SliderControlTypeId => Kind::Slider,
            UIA_DataItemControlTypeId | UIA_HeaderItemControlTypeId => Kind::Row,
            UIA_DocumentControlTypeId => Kind::Document,
            UIA_TextControlTypeId => Kind::Text,
            _ => Kind::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Button => "button",
            Kind::CheckBox => "checkbox",
            Kind::RadioButton => "radio",
            Kind::ComboBox => "dropdown",
            Kind::Edit => "field",
            Kind::Link => "link",
            Kind::ListItem => "item",
            Kind::TreeItem => "tree item",
            Kind::MenuItem => "menu item",
            Kind::Tab => "tab",
            Kind::Slider => "slider",
            Kind::Row => "row",
            Kind::Document => "document",
            Kind::SeenText => "seen text",
            Kind::Text => "text",
            Kind::Heading => "heading",
            Kind::Other => "element",
        }
    }

    /// Whether the user could do something with it.
    pub fn is_interactive(self) -> bool {
        !matches!(self, Kind::Text | Kind::Heading | Kind::Other)
    }
}

/// How an element was operated, or what is left for the mouse to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pressed {
    /// Done through the program's own accessibility interface; the pointer did not move.
    Directly(&'static str),
    /// Has to be clicked at this desktop pixel.
    WithMouse { x: i32, y: i32 },
}

/// What is known about the element under a point or with the keyboard focus.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Probe {
    pub name: String,
    pub kind: Option<Kind>,
    pub password: bool,
}

type Job = Box<dyn FnOnce(&mut Automation) + Send>;

/// The door to the UI Automation thread.
#[derive(Default)]
pub struct Uia {
    jobs: Mutex<Option<Sender<Job>>>,
}

impl Uia {
    /// Runs `work` on the UI Automation thread and waits for it at most `limit`.
    fn run<T: Send + 'static>(
        &self,
        limit: Duration,
        work: impl FnOnce(&mut Automation) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (reply, answer) = mpsc::channel();
        let mut job: Option<Job> = Some(Box::new(move |automation| {
            let _ = reply.send(work(automation));
        }));

        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(sender) = jobs.as_ref()
            && let Some(ready) = job.take()
            && let Err(unsent) = sender.send(ready)
        {
            // The thread is gone; the job came back.
            job = Some(unsent.0);
        }
        if let Some(ready) = job {
            let sender = spawn_worker()?;
            let _ = sender.send(ready);
            *jobs = Some(sender);
        }
        match answer.recv_timeout(limit) {
            Ok(result) => result,
            Err(_) => {
                // Dropping the sender ends the thread as soon as the other program answers.
                *jobs = None;
                Err("the program did not answer in time".to_owned())
            }
        }
    }

    /// Reads the elements of a window and of the menus and drop-downs it has open. Forgets the
    /// numbers given out before.
    pub fn snapshot(&self, windows: Vec<WindowId>) -> Result<Vec<UiElement>, String> {
        self.run(SNAPSHOT_LIMIT, move |automation| {
            automation.elements.clear();
            let mut found = Vec::new();
            for window in windows {
                match automation.read_window(window) {
                    Ok(elements) => found.extend(elements),
                    Err(error) => tracing::debug!(%error, "a window could not be read"),
                }
            }
            Ok(found)
        })
    }

    /// Presses, ticks, selects or opens an element.
    pub fn press(&self, id: u32) -> Result<Pressed, String> {
        self.run(ACTION_LIMIT, move |automation| automation.press(id))
    }

    /// The desktop pixel to click for an element, after scrolling it into view.
    pub fn locate(&self, id: u32) -> Result<(i32, i32), String> {
        self.run(ACTION_LIMIT, move |automation| {
            let element = automation.element(id)?;
            // SAFETY: calls on a live COM object.
            unsafe { scroll_into_view(&element) };
            clickable_point(&element)
        })
    }

    /// Gives an element the keyboard focus. False when the program refused.
    pub fn focus(&self, id: u32) -> Result<bool, String> {
        self.run(ACTION_LIMIT, move |automation| {
            let element = automation.element(id)?;
            // SAFETY: calls on a live COM object.
            unsafe {
                scroll_into_view(&element);
                let _ = element.SetFocus();
                std::thread::sleep(Duration::from_millis(60));
                Ok(element
                    .CurrentHasKeyboardFocus()
                    .is_ok_and(|focused| focused.as_bool()))
            }
        })
    }

    /// Writes into a field through the program's own interface.
    pub fn set_value(&self, id: u32, text: String) -> Result<(), String> {
        self.run(ACTION_LIMIT, move |automation| {
            let element = automation.element(id)?;
            // SAFETY: calls on live COM objects.
            unsafe {
                let field: IUIAutomationValuePattern = element
                    .GetCurrentPatternAs(UIA_ValuePatternId)
                    .map_err(|_| "this element does not take text".to_owned())?;
                if field.CurrentIsReadOnly().is_ok_and(|only| only.as_bool()) {
                    return Err("this field is read-only".to_owned());
                }
                field
                    .SetValue(&BSTR::from(text.as_str()))
                    .map_err(|error| format!("the field refused the text: {error}"))
            }
        })
    }

    /// What a field contains now.
    pub fn value(&self, id: u32) -> Option<String> {
        self.run(PROBE_LIMIT, move |automation| {
            let element = automation.element(id)?;
            // SAFETY: calls on live COM objects.
            unsafe {
                let field: IUIAutomationValuePattern = element
                    .GetCurrentPatternAs(UIA_ValuePatternId)
                    .map_err(|error| error.to_string())?;
                field
                    .CurrentValue()
                    .map(|value| value.to_string())
                    .map_err(|error| error.to_string())
            }
        })
        .ok()
    }

    /// What is under a desktop point. `None` when nothing can be learned in time.
    pub fn at_point(&self, x: i32, y: i32) -> Option<Probe> {
        self.run(PROBE_LIMIT, move |automation| {
            // SAFETY: calls on a live COM object with a plain point.
            unsafe { automation.client.ElementFromPoint(POINT { x, y }) }
                .map(|element| probe(&element))
                .map_err(|error| error.to_string())
        })
        .ok()
    }

    /// The text the user has selected in the program they are working in.
    pub fn selected_text(&self) -> Option<String> {
        self.run(ACTION_LIMIT, move |automation| {
            // SAFETY: calls on live COM objects; indexes stay below the reported length.
            unsafe {
                let mut element = automation
                    .client
                    .GetFocusedElement()
                    .map_err(|error| error.to_string())?;
                let walker = automation
                    .client
                    .ControlViewWalker()
                    .map_err(|error| error.to_string())?;
                // The selection often belongs to the document around the focused element.
                for _ in 0..6 {
                    if let Some(text) = selection_of(&element) {
                        return Ok(text);
                    }
                    element = walker
                        .GetParentElement(&element)
                        .map_err(|error| error.to_string())?;
                }
                Err("nothing is selected".to_owned())
            }
        })
        .ok()
    }

    /// What has the keyboard focus.
    pub fn focused(&self) -> Option<Probe> {
        self.run(PROBE_LIMIT, move |automation| {
            // SAFETY: calls on a live COM object.
            unsafe { automation.client.GetFocusedElement() }
                .map(|element| probe(&element))
                .map_err(|error| error.to_string())
        })
        .ok()
    }
}

fn spawn_worker() -> Result<Sender<Job>, String> {
    let (sender, jobs) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name("ui-automation".into())
        .spawn(move || {
            // SAFETY: COM is initialised once on this new thread, which ends with the process
            // or when the channel closes; the objects are dropped before that.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            match Automation::new() {
                Ok(mut automation) => {
                    while let Ok(job) = jobs.recv() {
                        job(&mut automation);
                    }
                }
                Err(error) => tracing::warn!(%error, "UI Automation is not available"),
            }
        })
        .map_err(|error| format!("could not start the UI Automation thread: {error}"))?;
    Ok(sender)
}

/// What lives on the UI Automation thread.
struct Automation {
    client: IUIAutomation,
    /// Everything we want to know about an element, fetched together with it.
    wanted: IUIAutomationCacheRequest,
    /// Visible elements a user would notice.
    visible: IUIAutomationCondition,
    elements: HashMap<u32, IUIAutomationElement>,
    next_id: u32,
}

const WANTED: &[UIA_PROPERTY_ID] = &[
    UIA_NamePropertyId,
    UIA_ControlTypePropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_IsEnabledPropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_IsPasswordPropertyId,
    UIA_HelpTextPropertyId,
    UIA_HeadingLevelPropertyId,
    UIA_IsInvokePatternAvailablePropertyId,
    UIA_ValueValuePropertyId,
    UIA_ToggleToggleStatePropertyId,
    UIA_SelectionItemIsSelectedPropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId,
];

impl Automation {
    fn new() -> windows::core::Result<Self> {
        // SAFETY: COM is initialised on this thread and all objects stay on it.
        unsafe {
            let client: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            if let Ok(limits) = client.cast::<IUIAutomation2>() {
                let _ = limits.SetConnectionTimeout(1500);
                let _ = limits.SetTransactionTimeout(4000);
            }
            let wanted = client.CreateCacheRequest()?;
            for property in WANTED {
                wanted.AddProperty(*property)?;
            }
            // Full: we want to press the elements later, not only read them.
            wanted.SetAutomationElementMode(AutomationElementMode_Full)?;
            let on_screen =
                client.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))?;
            let visible = client.CreateAndCondition(&client.ControlViewCondition()?, &on_screen)?;
            Ok(Automation {
                client,
                wanted,
                visible,
                elements: HashMap::new(),
                next_id: 1,
            })
        }
    }

    fn element(&self, id: u32) -> Result<IUIAutomationElement, String> {
        self.elements.get(&id).cloned().ok_or_else(|| {
            format!("there is no element [{id}] any more; look at the screen again for new numbers")
        })
    }

    fn read_window(&mut self, window: WindowId) -> Result<Vec<UiElement>, String> {
        let web = web_view_of(window);
        let mut found = Vec::new();
        // Browsers and Electron programs build their tree only after somebody asked for it.
        for attempt in 0..4 {
            found = self.read_once(window)?;
            let page_is_empty = web.is_some() && count_page_elements(&found) < 3;
            if !page_is_empty || attempt == 3 {
                break;
            }
            if let Some(view) = web {
                // SAFETY: calls on a live COM object with a window handle.
                let _ = unsafe { self.client.ElementFromHandle(view.hwnd()) };
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        Ok(found)
    }

    fn read_once(&mut self, window: WindowId) -> Result<Vec<UiElement>, String> {
        let text = |error: windows::core::Error| error.to_string();
        // SAFETY: calls on live COM objects; indexes stay below the reported length.
        unsafe {
            let root = self.client.ElementFromHandle(window.hwnd()).map_err(text)?;
            let array = root
                .FindAllBuildCache(TreeScope_Descendants, &self.visible, &self.wanted)
                .map_err(text)?;
            let count = array.Length().map_err(text)?;
            let mut found = Vec::with_capacity(count.max(0) as usize);
            for index in 0..count {
                let Ok(element) = array.GetElement(index) else {
                    continue;
                };
                let Some(mut described) = describe(&element) else {
                    continue;
                };
                described.id = self.next_id;
                self.next_id += 1;
                self.elements.insert(described.id, element);
                found.push(described);
            }
            Ok(found)
        }
    }

    fn press(&self, id: u32) -> Result<Pressed, String> {
        let element = self.element(id)?;
        // SAFETY: calls on live COM objects.
        unsafe {
            let kind = element
                .CurrentControlType()
                .map(Kind::from_control_type)
                .map_err(|_| format!("element [{id}] is gone; look at the screen again"))?;
            if element.CurrentIsEnabled().is_ok_and(|on| !on.as_bool()) {
                return Err(format!("element [{id}] is disabled"));
            }
            scroll_into_view(&element);
            // List entries are left to the mouse: their "invoke" means a double click in some
            // programs and a single one in others.
            let done = match kind {
                Kind::Button | Kind::Link | Kind::MenuItem => invoke(&element)
                    .or_else(|| toggle(&element))
                    .or_else(|| expand(&element)),
                Kind::CheckBox => toggle(&element).or_else(|| invoke(&element)),
                Kind::RadioButton | Kind::Tab => select(&element).or_else(|| invoke(&element)),
                Kind::ComboBox => expand(&element),
                _ => None,
            };
            if let Some(how) = done {
                return Ok(Pressed::Directly(how));
            }
        }
        let (x, y) = clickable_point(&element)?;
        Ok(Pressed::WithMouse { x, y })
    }
}

const MAX_SELECTION_CHARS: i32 = 20_000;

/// # Safety
/// COM must be initialised on this thread. The same holds for the functions below.
unsafe fn selection_of(element: &IUIAutomationElement) -> Option<String> {
    // SAFETY: calls on live COM objects; indexes stay below the reported length.
    unsafe {
        let content: IUIAutomationTextPattern =
            element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let ranges = content.GetSelection().ok()?;
        let mut text = String::new();
        for index in 0..ranges.Length().ok()? {
            let part = ranges.GetElement(index).ok()?;
            text.push_str(&part.GetText(MAX_SELECTION_CHARS).ok()?.to_string());
        }
        (!text.trim().is_empty()).then_some(text)
    }
}

unsafe fn invoke(element: &IUIAutomationElement) -> Option<&'static str> {
    // SAFETY: calls on live COM objects.
    unsafe {
        let pattern: IUIAutomationInvokePattern =
            element.GetCurrentPatternAs(UIA_InvokePatternId).ok()?;
        pattern.Invoke().ok().map(|()| "pressed")
    }
}

unsafe fn toggle(element: &IUIAutomationElement) -> Option<&'static str> {
    // SAFETY: calls on live COM objects.
    unsafe {
        let pattern: IUIAutomationTogglePattern =
            element.GetCurrentPatternAs(UIA_TogglePatternId).ok()?;
        pattern.Toggle().ok()?;
        let state = pattern.CurrentToggleState().ok();
        Some(if state == Some(ToggleState_On) {
            "switched on"
        } else if state == Some(ToggleState_Off) {
            "switched off"
        } else {
            "toggled"
        })
    }
}

unsafe fn select(element: &IUIAutomationElement) -> Option<&'static str> {
    // SAFETY: calls on live COM objects.
    unsafe {
        let pattern: IUIAutomationSelectionItemPattern = element
            .GetCurrentPatternAs(UIA_SelectionItemPatternId)
            .ok()?;
        pattern.Select().ok().map(|()| "selected")
    }
}

unsafe fn expand(element: &IUIAutomationElement) -> Option<&'static str> {
    // SAFETY: calls on live COM objects.
    unsafe {
        let pattern: IUIAutomationExpandCollapsePattern = element
            .GetCurrentPatternAs(UIA_ExpandCollapsePatternId)
            .ok()?;
        if pattern.CurrentExpandCollapseState() == Ok(ExpandCollapseState_Expanded) {
            pattern.Collapse().ok().map(|()| "closed")
        } else {
            pattern.Expand().ok().map(|()| "opened")
        }
    }
}

unsafe fn scroll_into_view(element: &IUIAutomationElement) {
    // SAFETY: calls on live COM objects.
    unsafe {
        if element.CurrentIsOffscreen().is_ok_and(|off| off.as_bool())
            && let Ok(pattern) = element
                .GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)
            && pattern.ScrollIntoView().is_ok()
        {
            std::thread::sleep(Duration::from_millis(150));
        }
    }
}

fn clickable_point(element: &IUIAutomationElement) -> Result<(i32, i32), String> {
    // SAFETY: calls on a live COM object, writing into a local variable.
    unsafe {
        let mut point = POINT::default();
        if element
            .GetClickablePoint(&mut point)
            .is_ok_and(|found| found.as_bool())
            && (point.x, point.y) != (0, 0)
        {
            return Ok((point.x, point.y));
        }
        let r = element
            .CurrentBoundingRectangle()
            .map_err(|_| "that element is gone; look at the screen again".to_owned())?;
        if r.right <= r.left || r.bottom <= r.top {
            return Err("that element is not visible right now".to_owned());
        }
        Ok(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
    }
}

fn probe(element: &IUIAutomationElement) -> Probe {
    // SAFETY: calls on a live COM object.
    unsafe {
        Probe {
            name: element
                .CurrentName()
                .map(|name| name.to_string())
                .unwrap_or_default(),
            kind: element
                .CurrentControlType()
                .ok()
                .map(Kind::from_control_type),
            password: element.CurrentIsPassword().is_ok_and(|is| is.as_bool()),
        }
    }
}

/// Reads what was fetched along with an element; asks the other program nothing.
fn describe(element: &IUIAutomationElement) -> Option<UiElement> {
    // SAFETY: calls on a live COM object that was built with `WANTED`.
    unsafe {
        let r = element.CachedBoundingRectangle().ok()?;
        let rect = Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top);
        if rect.width < 3 || rect.height < 3 {
            return None;
        }
        let property = |id| element.GetCachedPropertyValue(id).ok();
        let text = |id| {
            property(id)
                .and_then(|value| BSTR::try_from(&value).ok())
                .map(|value| value.to_string())
                .filter(|value| !value.trim().is_empty())
        };
        let state = |id| property(id).and_then(|value| i32::try_from(&value).ok());
        let flag = |id| property(id).is_some_and(|value| bool::try_from(&value) == Ok(true));

        let mut kind = Kind::from_control_type(element.CachedControlType().ok()?);
        if kind == Kind::Text
            && state(UIA_HeadingLevelPropertyId).is_some_and(|level| level > 80050)
        {
            kind = Kind::Heading;
        }
        if kind == Kind::Other && flag(UIA_IsInvokePatternAvailablePropertyId) {
            kind = Kind::Button;
        }
        let password = element.CachedIsPassword().is_ok_and(|is| is.as_bool());
        let name = element
            .CachedName()
            .map(|name| name.to_string())
            .ok()
            .filter(|name| !name.trim().is_empty())
            .or_else(|| text(UIA_HelpTextPropertyId))
            .unwrap_or_default();
        let takes_value = matches!(
            kind,
            Kind::Edit | Kind::ComboBox | Kind::Slider | Kind::Document
        );
        Some(UiElement {
            id: 0,
            kind,
            name,
            value: (takes_value && !password)
                .then(|| text(UIA_ValueValuePropertyId))
                .flatten(),
            rect,
            enabled: element.CachedIsEnabled().is_ok_and(|on| on.as_bool()),
            focused: element
                .CachedHasKeyboardFocus()
                .is_ok_and(|has| has.as_bool()),
            password,
            checked: matches!(kind, Kind::CheckBox | Kind::Button)
                .then(|| state(UIA_ToggleToggleStatePropertyId))
                .flatten()
                .filter(|state| *state == ToggleState_On.0 || *state == ToggleState_Off.0)
                .map(|state| state == ToggleState_On.0),
            selected: flag(UIA_SelectionItemIsSelectedPropertyId),
            expanded: state(UIA_ExpandCollapseExpandCollapseStatePropertyId)
                .filter(|state| {
                    *state == ExpandCollapseState_Expanded.0
                        || *state == ExpandCollapseState_Collapsed.0
                })
                .map(|state| state == ExpandCollapseState_Expanded.0),
        })
    }
}

/// Elements that belong to a page rather than to the browser's own frame.
fn count_page_elements(elements: &[UiElement]) -> usize {
    let Some(page) = elements
        .iter()
        .filter(|element| element.kind == Kind::Document)
        .max_by_key(|element| i64::from(element.rect.width) * i64::from(element.rect.height))
    else {
        return 0;
    };
    elements
        .iter()
        .filter(|element| element.kind != Kind::Document && contains(page.rect, element.rect))
        .count()
}

/// The visible child window in which a Chromium-based program shows its page.
fn web_view_of(window: WindowId) -> Option<WindowId> {
    let mut view: Option<WindowId> = None;
    // SAFETY: the callback only runs during this call, while `view` is alive.
    unsafe {
        let _ = EnumChildWindows(
            Some(window.hwnd()),
            Some(find_web_view),
            LPARAM(&raw mut view as isize),
        );
    }
    view
}

unsafe extern "system" fn find_web_view(hwnd: HWND, data: LPARAM) -> BOOL {
    let mut class = [0u16; 64];
    // SAFETY: the buffer's length is known to the call, and `data` is the `Option` that
    // `web_view_of` passed in and that outlives the enumeration.
    unsafe {
        let length = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let name = String::from_utf16_lossy(&class[..length]);
        if name == "Chrome_RenderWidgetHostHWND" && IsWindowVisible(hwnd).as_bool() {
            *(data.0 as *mut Option<WindowId>) = Some(WindowId(hwnd.0 as isize));
            return BOOL(0);
        }
    }
    BOOL(1)
}

fn contains(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.width <= outer.x + outer.width
        && inner.y + inner.height <= outer.y + outer.height
}

/// The most elements a model gets to see at once.
const MAX_INTERACTIVE: usize = 140;
const MAX_LABELS: usize = 60;

/// Picks what is worth showing a model and puts it into reading order. Returns the elements and
/// how many usable ones were left out.
pub fn condense(elements: Vec<UiElement>) -> (Vec<UiElement>, usize) {
    let (mut usable, mut labels): (Vec<UiElement>, Vec<UiElement>) = elements
        .into_iter()
        .filter(|element| match element.kind {
            Kind::Other => false,
            Kind::Text | Kind::Heading => !element.name.trim().is_empty(),
            // A page is worth a line only when it takes the keyboard (a text editor).
            Kind::Document => element.focused || element.value.is_some(),
            // Something without any name can still be a field to type into.
            Kind::Edit | Kind::ComboBox | Kind::Slider => true,
            _ => !element.name.trim().is_empty(),
        })
        .partition(|element| element.kind.is_interactive());

    // The label inside a button says what the button already says.
    labels.retain(|label| {
        !usable.iter().any(|element| {
            contains(element.rect, label.rect)
                && element.kind != Kind::Document
                && element.name.contains(label.name.trim())
        })
    });
    // Programs often wrap a control in another one with the same name and place.
    let mut seen: Vec<(String, Rect)> = Vec::new();
    usable.retain(|element| {
        let twin = seen
            .iter()
            .any(|(name, rect)| *name == element.name && *rect == element.rect);
        if !twin {
            seen.push((element.name.clone(), element.rect));
        }
        !twin
    });

    let left_out = usable.len().saturating_sub(MAX_INTERACTIVE);
    if left_out > 0 {
        // Long lists are what overflows; keep the controls around them.
        let is_entry = |element: &UiElement| {
            matches!(element.kind, Kind::ListItem | Kind::TreeItem | Kind::Row)
        };
        usable.sort_by_key(|element| (!element.focused, is_entry(element)));
        usable.truncate(MAX_INTERACTIVE);
    }
    labels.truncate(MAX_LABELS);
    usable.append(&mut labels);
    // Rows of 12 pixels: controls next to each other are rarely aligned to the pixel.
    usable.sort_by_key(|element| {
        (
            (element.rect.y + element.rect.height / 2) / 12,
            element.rect.x,
        )
    });
    (usable, left_out)
}

/// One line per element. `grid` turns the middle of an element into the model's coordinates.
pub fn format_elements(
    elements: &[UiElement],
    grid: impl Fn(i32, i32) -> Option<(i32, i32)>,
) -> String {
    let mut out = String::new();
    for element in elements {
        let name = clip(&element.name, 90);
        if !element.kind.is_interactive() {
            out.push_str(&format!("  {} \"{name}\"\n", element.kind.label()));
            continue;
        }
        out.push_str(&format!("[{}] {}", element.id, element.kind.label()));
        if !name.is_empty() {
            out.push_str(&format!(" \"{name}\""));
        }
        if let Some(value) = &element.value
            && value.trim() != element.name.trim()
        {
            out.push_str(&format!(" = \"{}\"", clip(value, 80)));
        }
        let centre_x = element.rect.x + element.rect.width / 2;
        let centre_y = element.rect.y + element.rect.height / 2;
        if let Some((x, y)) = grid(centre_x, centre_y) {
            out.push_str(&format!(" @{x},{y}"));
        }
        let states = [
            (element.focused, "focused"),
            (!element.enabled, "disabled"),
            (element.password, "password"),
            (element.selected, "selected"),
            (element.checked == Some(true), "on"),
            (element.checked == Some(false), "off"),
            (element.expanded == Some(true), "open"),
            (element.expanded == Some(false), "closed"),
        ];
        for (_, state) in states.into_iter().filter(|(applies, _)| *applies) {
            out.push_str(&format!(" ({state})"));
        }
        out.push('\n');
    }
    out
}

fn clip(text: &str, limit: usize) -> String {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= limit {
        return line;
    }
    line.chars().take(limit - 1).chain(['…']).collect()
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
    fn keeps_what_matters_in_reading_order() {
        let (shown, left_out) = condense(vec![
            element(1, Kind::Button, "Tamam", Rect::new(300, 402, 80, 30)),
            element(2, Kind::Text, "Tamam", Rect::new(320, 408, 40, 16)),
            element(3, Kind::Other, "çerçeve", Rect::new(0, 0, 800, 600)),
            element(4, Kind::Edit, "", Rect::new(100, 100, 200, 30)),
            element(5, Kind::Button, "İptal", Rect::new(200, 400, 80, 30)),
            element(6, Kind::Button, "İptal", Rect::new(200, 400, 80, 30)),
            element(7, Kind::Button, " ", Rect::new(500, 400, 20, 20)),
            element(8, Kind::Text, "Dosya adı", Rect::new(20, 100, 60, 30)),
        ]);
        let ids: Vec<u32> = shown.iter().map(|e| e.id).collect();
        assert_eq!(ids, [8, 4, 5, 1]);
        assert_eq!(left_out, 0);
    }

    #[test]
    fn long_lists_give_way_to_controls() {
        let mut all: Vec<UiElement> = (0..300)
            .map(|n| {
                element(
                    n,
                    Kind::ListItem,
                    &format!("dosya {n}"),
                    Rect::new(0, n as i32 * 20, 100, 18),
                )
            })
            .collect();
        all.push(element(999, Kind::Button, "Aç", Rect::new(0, 9000, 50, 20)));
        let (shown, left_out) = condense(all);
        assert_eq!(shown.len(), MAX_INTERACTIVE);
        assert_eq!(left_out, 301 - MAX_INTERACTIVE);
        assert!(shown.iter().any(|e| e.id == 999));
    }

    #[test]
    fn lines_say_what_an_element_is_and_how_it_stands() {
        let mut field = element(4, Kind::Edit, "Ara", Rect::new(100, 100, 200, 30));
        field.value = Some("merhaba\ndünya".into());
        field.focused = true;
        let mut wifi = element(5, Kind::Button, "Wi-Fi", Rect::new(0, 0, 10, 10));
        wifi.checked = Some(false);
        wifi.enabled = false;
        let label = element(6, Kind::Text, "Ağ", Rect::new(0, 0, 10, 10));
        let text = format_elements(&[field, wifi, label], |x, y| {
            (x > 50).then_some((x / 10, y / 10))
        });
        assert_eq!(
            text,
            "[4] field \"Ara\" = \"merhaba dünya\" @20,11 (focused)\n\
             [5] button \"Wi-Fi\" (disabled) (off)\n  \
               text \"Ağ\"\n"
        );
    }

    #[test]
    fn notices_a_page_that_has_not_been_built_yet() {
        let page = element(1, Kind::Document, "Sayfa", Rect::new(0, 100, 1000, 800));
        let bar = element(2, Kind::Button, "Yenile", Rect::new(0, 0, 30, 30));
        assert_eq!(count_page_elements(&[page.clone(), bar.clone()]), 0);
        let link = element(3, Kind::Link, "Giriş", Rect::new(10, 200, 50, 20));
        assert_eq!(count_page_elements(&[page, bar, link]), 1);
    }

    #[test]
    fn long_names_are_cut_at_whole_characters() {
        assert_eq!(clip("çğış", 4), "çğış");
        assert_eq!(clip("çğışö", 4), "çğı…");
    }
}
