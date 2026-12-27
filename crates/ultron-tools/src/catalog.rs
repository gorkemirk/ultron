//! What the tools are called and how they are explained to a model.
//!
//! The descriptions are instructions: they say when to use a tool and what comes back, because
//! that is all a model knows about it.

use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
    /// Offered in live voice sessions. The rest is reached through `delegate_task`, so that the
    /// voice model has fewer tools to choose from.
    pub voice: bool,
}

const MONITOR: &str = "Which screen: \"left\", \"right\", \"main\", \"other\" or its number";

fn object(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required })
}

fn text(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn integer(description: &str) -> Value {
    json!({ "type": "integer", "description": description })
}

/// All tools, the most used first.
pub fn catalog() -> Vec<ToolSpec> {
    let tool = |name, description, parameters| ToolSpec {
        name,
        description,
        parameters,
        voice: true,
    };
    let long_task = |name, description, parameters| ToolSpec {
        name,
        description,
        parameters,
        voice: false,
    };
    vec![
        tool(
            "open_app",
            "Starts an installed program by the name people use for it, in Turkish or English \
             (\"Chrome\", \"Not Defteri\", \"Ayarlar\"). Waits for its window and tells you its \
             title and screen. With `monitor` the window is put on that screen.",
            object(
                json!({
                    "name": text("Name of the program"),
                    "monitor": text(MONITOR),
                    "arguments": text("Command line arguments; rarely needed"),
                }),
                &["name"],
            ),
        ),
        tool(
            "open_url",
            "Opens a web address in the user's own browser, where they are signed in. To search \
             a site, open its search address directly, for example \
             https://www.youtube.com/results?search_query=... With `monitor` it opens in a new \
             window on that screen.",
            object(
                json!({ "url": text("The address"), "monitor": text(MONITOR) }),
                &["url"],
            ),
        ),
        tool(
            "take_screenshot",
            "Looks at a screen. Returns a picture and a numbered list of the buttons, fields and \
             links of the active window. Use it before you act on something you have not seen \
             yet. Actions return a new look by themselves, so do not call it after one. With \
             `region` it returns an enlarged part of the screen, for small text.",
            object(
                json!({
                    "monitor": text("Which screen: \"left\", \"right\", \"main\", \"other\" or \
                                     its number. The one with the active window when left out"),
                    "region": {
                        "type": "array",
                        "items": { "type": "integer" },
                        "description": "Zoom: [left, top, right, bottom], each 0-999",
                    },
                }),
                &[],
            ),
        ),
        tool(
            "ui_click",
            "Presses an element of the last look by its number. This is the most reliable way to \
             click; prefer it over coordinates. Returns what the screen looks like afterwards.",
            object(
                json!({
                    "id": integer("The number in brackets in the list of controls"),
                    "button": { "type": "string", "enum": ["left", "right"],
                                "description": "Default left" },
                    "count": integer("2 for a double click (opens files and desktop icons)"),
                    "holding": { "type": "array", "items": { "type": "string" },
                                 "description": "Keys held meanwhile, e.g. [\"Ctrl\"]" },
                }),
                &["id"],
            ),
        ),
        tool(
            "ui_type",
            "Writes text into a field by its number, or where the cursor is when `id` is left \
             out. Turkish letters and line breaks work. Returns what the screen looks like \
             afterwards.",
            object(
                json!({
                    "id": integer("The number of the field"),
                    "text": text("The text to write"),
                    "replace": { "type": "boolean",
                                 "description": "Replace what is in the field instead of adding" },
                    "submit": { "type": "boolean", "description": "Press Enter afterwards" },
                }),
                &["text"],
            ),
        ),
        tool(
            "computer_action",
            "Mouse and keyboard by coordinates, for what has no number: games, drawings, \
             pictures, maps, dragging, scrolling, shortcuts. x and y are 0-999 on the screen of \
             the last look. Returns what the screen looks like afterwards.",
            object(
                json!({
                    "action": { "type": "string", "enum": [
                        "click", "double_click", "right_click", "move", "drag", "scroll",
                        "type", "press_key", "wait",
                    ]},
                    "x": integer("0-999 from the left"),
                    "y": integer("0-999 from the top"),
                    "from_x": integer("Start of a drag"),
                    "from_y": integer("Start of a drag"),
                    "to_x": integer("End of a drag"),
                    "to_y": integer("End of a drag"),
                    "direction": { "type": "string", "enum": ["up", "down", "left", "right"],
                                   "description": "For scroll" },
                    "amount": integer("Scroll steps, 1-30; 5 is about half a page"),
                    "text": text("For type"),
                    "keys": { "type": "array", "items": { "type": "string" },
                              "description": "For press_key, pressed together: [\"Ctrl\", \"S\"], \
                                              [\"Enter\"], [\"Win\"]" },
                    "repeat": integer("How often to press the keys"),
                    "ms": integer("For wait, up to 10000"),
                }),
                &["action"],
            ),
        ),
        tool(
            "list_windows",
            "Lists the open windows with the screen each one is on.",
            object(json!({}), &[]),
        ),
        tool(
            "manage_window",
            "Brings a window to the front, minimizes, maximizes, restores or closes it, or moves \
             it to another screen (action \"move\" with `monitor`). Use it for requests such as \
             \"move Chrome to the left screen\".",
            object(
                json!({
                    "window": text("Part of the title or the program name; \"active\" for the \
                                    window in front"),
                    "action": { "type": "string", "enum": [
                        "focus", "minimize", "maximize", "restore", "close", "move",
                    ]},
                    "monitor": text(MONITOR),
                }),
                &["window", "action"],
            ),
        ),
        tool(
            "get_context",
            "What the user is looking at right now: the active window, the text they selected \
             and the text on the clipboard. Use it for \"summarize this\", \"translate this\".",
            object(json!({}), &[]),
        ),
        tool(
            "set_volume",
            "Reads or changes the volume of the PC.",
            object(
                json!({
                    "percent": integer("New volume, 0-100"),
                    "change": integer("Louder or quieter by this many points, e.g. -10"),
                    "mute": { "type": "boolean", "description": "Mute or unmute" },
                }),
                &[],
            ),
        ),
        tool(
            "media_control",
            "Controls whatever is playing music or video.",
            object(
                json!({ "action": { "type": "string",
                                    "enum": ["play_pause", "next", "previous", "stop"] } }),
                &["action"],
            ),
        ),
        tool(
            "get_time",
            "The current local date, day of the week and time.",
            object(json!({}), &[]),
        ),
        tool(
            "system_status",
            "Battery, memory, free disk space, volume and the connected screens.",
            object(json!({}), &[]),
        ),
        tool(
            "web_search",
            "Searches the web for current facts, news, prices or weather, shows the results in \
             the panel and returns a summary.",
            object(json!({ "query": text("What to search for") }), &["query"]),
        ),
        tool(
            "read_web_page",
            "Reads the text of a public web page without opening it on the screen, for example \
             a result of web_search.",
            object(json!({ "url": text("The address") }), &["url"]),
        ),
        tool(
            "show_in_panel",
            "Shows text to the user in Ultron's panel: lists, tables, code, links, anything \
             that is better read than heard. The text is Markdown.",
            object(
                json!({
                    "title": text("Short heading"),
                    "markdown": text("The content"),
                    "sources": {
                        "type": "array",
                        "description": "Links to the sources",
                        "items": object(
                            json!({ "title": text("Name"), "url": text("Address") }),
                            &["title", "url"],
                        ),
                    },
                }),
                &["markdown"],
            ),
        ),
        tool(
            "hide_ultron",
            "Hides Ultron until it is called again. For \"kendini gizle\", \"kapan\", \"arka \
             plana geç\", \"hide yourself\".",
            object(json!({}), &[]),
        ),
        tool(
            "search_files",
            "Finds files and folders by words of their name, newest first. Without `folder` it \
             searches the desktop, downloads, documents, pictures, music and videos.",
            object(
                json!({
                    "query": text("Words of the name; may be empty with `extension`"),
                    "extension": text("For example pdf"),
                    "folder": text("Where to search, e.g. İndirilenler or C:\\Projeler"),
                }),
                &[],
            ),
        ),
        tool(
            "open_file",
            "Opens a file with its program, or a folder in File Explorer. With `monitor` the \
             window is put on that screen.",
            object(
                json!({ "path": text("Path; may start with Masaüstü, İndirilenler, Belgeler"),
                        "monitor": text(MONITOR) }),
                &["path"],
            ),
        ),
        tool(
            "list_folder",
            "Lists what is in a folder, newest first.",
            object(json!({ "path": text("The folder") }), &["path"]),
        ),
        tool(
            "create_folder",
            "Creates a folder. A name without a path is created on the desktop.",
            object(json!({ "path": text("The folder") }), &["path"]),
        ),
        tool(
            "clipboard_write",
            "Puts text on the clipboard.",
            object(json!({ "text": text("The text") }), &["text"]),
        ),
        long_task(
            "read_file",
            "Reads a text file.",
            object(
                json!({ "path": text("The file"), "from_line": integer("First line, from 1") }),
                &["path"],
            ),
        ),
        long_task(
            "write_file",
            "Writes a text file, creating its folder when needed. Replaces an existing file \
             unless `append` is set.",
            object(
                json!({
                    "path": text("The file; a bare name goes to the desktop"),
                    "content": text("The text"),
                    "append": { "type": "boolean", "description": "Add to the end instead" },
                }),
                &["path", "content"],
            ),
        ),
        long_task(
            "move_file",
            "Moves or renames a file or folder. Never replaces an existing one.",
            object(
                json!({ "from": text("What to move"), "to": text("New path, or a folder") }),
                &["from", "to"],
            ),
        ),
        long_task(
            "copy_file",
            "Copies a file or folder. Never replaces an existing one.",
            object(
                json!({ "from": text("What to copy"), "to": text("New path, or a folder") }),
                &["from", "to"],
            ),
        ),
        long_task(
            "delete_to_recycle_bin",
            "Moves a file or folder to the Recycle Bin. This is the way to delete things.",
            object(json!({ "path": text("What to delete") }), &["path"]),
        ),
        long_task(
            "permanent_delete",
            "Deletes a file or folder for good. Only when the user asked for exactly that; they \
             have to confirm it.",
            object(json!({ "path": text("What to delete") }), &["path"]),
        ),
        long_task(
            "run_shell",
            "Runs a Windows PowerShell 5.1 script without a window and returns its output. For \
             system settings, processes, networks, and work on many files at once. No \
             interactive programs.",
            object(
                json!({
                    "script": text("The script"),
                    "timeout_secs": integer("Default 60, at most 600"),
                }),
                &["script"],
            ),
        ),
        long_task(
            "list_apps",
            "Lists installed programs whose name contains `filter`.",
            object(json!({ "filter": text("Part of a name") }), &["filter"]),
        ),
        tool(
            "memory_read",
            "Reads what you were asked to remember about the user.",
            object(json!({}), &[]),
        ),
        tool(
            "memory_save",
            "Remembers a fact about the user for later conversations. Only when they ask for it \
             or tell you a lasting preference. Never passwords or codes.",
            object(
                json!({ "note": text("The fact in one sentence") }),
                &["note"],
            ),
        ),
        tool(
            "reminder_create",
            "Sets a reminder.",
            object(
                json!({
                    "text": text("What to remind of"),
                    "in_minutes": integer("Minutes from now; work it out from get_time for a \
                                           clock time"),
                }),
                &["text", "in_minutes"],
            ),
        ),
        tool(
            "reminder_list",
            "Lists the reminders that are still to come.",
            object(json!({}), &[]),
        ),
        long_task(
            "browser_cdp",
            "A separate browser window that you control by script, without the user's sign-ins. \
             For reading and working through many pages. For pages where the user is signed in \
             use open_url and the screen tools instead.",
            object(
                json!({
                    "action": { "type": "string",
                                "enum": ["navigate", "read_text", "click", "type", "eval"] },
                    "url": text("For navigate"),
                    "selector": text("CSS selector, or the visible text of a link or button"),
                    "text": text("For type"),
                    "script": text("JavaScript for eval; its last value is returned"),
                }),
                &["action"],
            ),
        ),
    ]
}

/// Tools the app itself carries out, because they need its panel or its data.
pub fn belongs_to_app(name: &str) -> bool {
    matches!(
        name,
        "web_search"
            | "show_in_panel"
            | "hide_ultron"
            | "memory_read"
            | "memory_save"
            | "reminder_create"
            | "reminder_list"
    )
}

/// Tools that look at the screen or act on it: Ultron's own panel gets out of the way first.
pub fn uses_screen(name: &str) -> bool {
    matches!(
        name,
        "take_screenshot" | "ui_click" | "ui_type" | "computer_action"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_catalog_is_well_formed() {
        let tools = catalog();
        let names: HashSet<_> = tools.iter().map(|tool| tool.name).collect();
        assert_eq!(names.len(), tools.len(), "a name is used twice");
        for tool in &tools {
            assert!(tool.description.len() > 15, "{}", tool.name);
            assert!(!tool.description.contains("  "), "{}", tool.name);
            assert_eq!(tool.parameters["type"], "object");
            for required in tool.parameters["required"].as_array().unwrap() {
                let name = required.as_str().unwrap();
                assert!(
                    tool.parameters["properties"].get(name).is_some(),
                    "{} requires unknown {name}",
                    tool.name
                );
            }
        }
    }
}
