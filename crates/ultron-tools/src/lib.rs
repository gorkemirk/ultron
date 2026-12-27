//! What Ultron can do on this PC, from the most reliable way to the least:
//! 1. Windows' own interfaces: programs, windows, files, clipboard, volume
//! 2. PowerShell, judged by a classifier before it runs
//! 3. Elements of a window by number, through UI Automation (`uia`, `screen`)
//! 4. Mouse and keyboard at a point of a picture (`capture`, `input`, `screen`)
//!
//! `registry` judges and runs calls; `guard` and `risk` hold the rules it judges by.

pub mod apps;
pub mod capture;
pub mod catalog;
pub mod cdp;
pub mod displays;
pub mod files;
pub mod guard;
pub mod input;
pub mod ocr;
pub mod registry;
pub mod risk;
pub mod screen;
pub mod shell;
pub mod system;
pub mod uia;
pub mod watch;
pub mod web;
pub mod windows_list;

pub use capture::{EncodedImage, ImageBudget};
pub use catalog::{ToolSpec, belongs_to_app, catalog, uses_screen};
pub use registry::{Assessment, ToolExecution, Toolbox};
