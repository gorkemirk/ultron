# Ultron

A Jarvis-style assistant for Windows: an always-on-top orb you talk to, which answers by voice
and text and can operate the PC. Ships as one self-installing exe. Turkish-first UI, English second.
Providers: Gemini (the focus), OpenAI, Claude.

- **Plan and research**: `docs/plan.md`, `docs/research/` (index in its `README.md`). They exist only on
  the maintainer's PC: `docs/` is git-ignored because it holds personal notes. Wire formats, model ids, vendor rules
  and library facts were verified there on 2026-12-26. Each file ends with a "Fact-check" section;
  where it disagrees with the report above it, the fact-check wins. Read the relevant file before
  writing provider, voice or bridge code: this field moves faster than model memory.

## Rules that are not up for negotiation

1. **Only vendor-permitted sign-in.** Never imitate a first-party OAuth client, call a private
   backend (`chatgpt.com/backend-api`, the Codex client id), scrape a browser session, or use
   `claude setup-token` / `CLAUDE_CODE_OAUTH_TOKEN`. These get user accounts banned.
2. **Never read, copy or store another program's credentials** (`~/.claude/.credentials.json`,
   `~/.codex/auth.json`, Antigravity's entries in Credential Manager).
3. **Secrets stay in Rust.** API keys, OAuth tokens and provider sockets never reach a WebView,
   a log line or a model's context. Keys are entered in the app's sign-in screen, never pasted
   into a chat or a file in this repo.
4. **The safety gate lives in Rust, outside the model.** T3 actions (permanent delete, sending
   mail or messages, payment, shutdown, registry, elevation, typing passwords) always need a
   confirmation by physical input; input the agent injected itself cannot confirm. `ultron ctl`
   must go through the same gate for anything it can trigger.
5. **Nothing leaves the machine without the user's say-so.** The repo is public
   (`gorkemirk/ultron`): before every push scan the tree and the new commits for keys, e-mail
   addresses, account details and local paths. No telemetry. Do not put the user's name, e-mail
   or paths in outbound requests.
6. **No system-wide installs without asking.** Rust (user scope) and npm packages inside the
   repo are fine. If a crate needs LLVM, CMake, Python or the like: stop and report.
7. The Claude Code bridge is compiled only with the `claude-code-bridge` feature (personal
   builds). A published exe is built without it. Ultron never installs Claude Code or Antigravity silently.

## Layout

```
src/                     frontend (Svelte 5, TypeScript, Tailwind 4); one HTML entry per window
  windows/<name>/        entry point and root component of a window
  lib/ipc/               typed wrappers over Tauri commands and events
  lib/orb/               orb renderer (WebGL2)
src-tauri/               the exe (Tauri 2.13)
  src/roles.rs           one exe, several roles: app | ctl | --speech-worker | --mcp
  src/app.rs             the app role: logging, plugins, setup, run loop
  src/brain.rs          one chat turn: provider choice, tools, streaming to the panel
  src/agent.rs          runs every tool call through the safety gate, confirmation card, audit
  src/voice/            conversations: Gemini WebRTC, WebSocket, GPT-Live, local fallback
  src/speech.rs         supervises the wake-word worker
  src/accounts.rs       connections; bridge.rs: Antigravity and Claude Code turns
  src/app_tools.rs      tools that need the app (panel, reminders); prompts.rs: system prompts
  src/overlay/           stage (WebView), hit window (native), layout, full-screen watcher, diag
  src/ctl/               `ultron ctl ...` named-pipe control channel (client and server)
crates/ultron-core       shared types (OrbState, Rect, paths). No platform or network code
crates/ultron-*          store, providers, agent, tools, voice, speech, bridge
tests/desktop/           checks that need the real Windows desktop
```

One owner per crate when agents work in parallel; contracts (types, traits) go into
`ultron-core` first.

## Build, run, test

The shell is Windows PowerShell 5.1. `cargo` is in `%USERPROFILE%\.cargo\bin`, which may not be
on PATH in a fresh tool shell.

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
(Get-Process -Id $PID).PriorityClass = 'BelowNormal'   # the PC is in use while you build

npm run build                      # frontend -> dist/ (the Rust build embeds it; run it first)
npm run check                      # svelte-check + tsc
cargo build -p ultron              # target\debug\ultron.exe, self-contained
cargo test --workspace             # unit tests
npm run tauri build -- --no-bundle # release: target\release\ultron.exe (the shipped artifact)
npm run tauri dev                  # hot reload (Vite dev server on :1420)

# Running the app is the user's job (see "The user does the hands-on testing"):
.\target\debug\ultron.exe                      # run
.\target\debug\ultron.exe ctl ping             # talk to the running app
.\target\debug\ultron.exe ctl state thinking
.\target\debug\ultron.exe ctl diag overlay     # JSON; an empty "problems" list is a pass
powershell -NoProfile -ExecutionPolicy Bypass -File tests\desktop\overlay-check.ps1
```

- PowerShell 5.1: never put `2>&1` on a native exe (stderr lines become terminating errors
  under `$ErrorActionPreference = 'Stop'`). Redirect to a file or use `2>$null`.
- Pin stable majors (`tauri = "2.13"`, plugins `2.x`): `cargo search` lists 3.0 alphas first.
- The `windows` crate must match Tauri's version (`cargo tree -p ultron -i windows`, now 0.62).
- The build must stay warning-free; treat a warning as a failed build.
- The control channel exists in debug builds, and in release builds only with `--dev-ctl`.
- Logs: stderr and `%LOCALAPPDATA%\Ultron\logs\ultron.log` (`ULTRON_LOG=debug` for more).
  Frontend errors arrive there through the `frontend_log` command.
- Data lives in `%LOCALAPPDATA%\Ultron\` (`ULTRON_DATA_DIR` relocates it for tests).

## The user does the hands-on testing

Decided by the user on 2026-12-26: they open the app and try it themselves.

- **Do not launch `ultron.exe`** (any build, any role that shows something), do not run
  `tests/desktop/*`, do not open a window of any kind on the desktop.
- Verify with what shows nothing on screen: the compiler, `cargo test`, `cargo clippy`,
  `npm run check`, `npm test`, and a headless browser that renders a lab page to a PNG file
  (`msedge --headless=new --screenshot=...`, own `--user-data-dir` in the scratch folder).
- Since nothing is tried at run time, read the source of the library you call (`~/.cargo/registry/src`,
  `node_modules`) instead of trusting memory, and keep run-time behaviour simple and well logged.
- The app logs a self-check at start-up. After the user ran it, read
  `%LOCALAPPDATA%\Ultron\logs\ultron.log` to see what happened on their machine.
- When a milestone is ready, the release exe is copied to `build\` and the user is told where
  it is and what to try.

## Windows of the frontend, and looking at them without the app

- Every window talks to Rust only through the typed wrappers in `src/lib/ipc/` (`call`/`on` in
  `core.ts`). Each wrapper names its command or event, its payload and which windows may use it;
  the Rust side must match it exactly. That directory and `crates/ultron-core` are the contract:
  change them only with the owner of the other side.
- A window also runs in a plain browser: a lab page under `labs/` registers fake answers with
  `labHandle`/`labEmit` and mounts the window's root component. Labs are served by the dev server
  (`npx vite --port <own port>`; never 1420) and are not part of the production build.
- Design tokens (colours, fonts, the orb's state colours) live in `src/app.css`. Use them
  instead of new colour values. Fonts are the ones Windows ships (Segoe UI Variable, Cascadia):
  the exe works offline and must not download anything to draw itself.
- User-facing text goes through `src/lib/i18n` (Turkish first, English second), never inline.

## The desktop is in use

The developer uses this PC while agents work.

- Never send mouse or keyboard input, play sound or open the microphone unless the task is
  exactly that and the user has been told. Tests ask Windows what a click *would* hit and post
  messages to our own windows instead (`tests/desktop/overlay-check.ps1`; `-RealInput` is opt-in
  and refuses to run under a full-screen app).
- Screenshots may only contain our own windows: put a backdrop under what you capture.
- Stop only processes you started.

## Overlay invariants (measured by `ctl diag overlay`)

- The stage is transparent, topmost, click-through, never focusable, excluded from screenshots,
  and absent from the taskbar and Alt+Tab. The hit window is a native layered window (alpha 1)
  shaped like the orb's core; it is the only part of the overlay that receives the mouse.
- tao rewrites a window's whole style word from its own flags on every setter call and then
  shows the window with `SW_SHOW`, which activates it. So after creation **never call Tauri
  window setters on overlay windows** (`show`, `hide`, `set_ignore_cursor_events`,
  `set_focusable`, `set_always_on_top`, `set_decorations`, ...). Use `overlay::win32`
  (`set_visible`, `move_window`, `raise_topmost`, `pin_ex_style`). `set_position`/`set_size`
  and `set_content_protected` are safe. A subclass (`pin_ex_style`) re-applies our style bits
  if anything rewrites them.
- Overlay windows are owned by a hidden root window: that is what keeps them out of the taskbar.
- Create a window that must not take focus with `focused(false)` + `focusable(false)` and its
  final visibility; show it later only through `win32::set_visible`.
- Positions are physical pixels of the virtual desktop and can be negative (the second monitor
  here is portrait at (-1080,-383)). Layout arithmetic is in `overlay/layout.rs` with tests.
- The overlay hides while a full-screen app is in front (`overlay/fullscreen.rs`).
- Events for one window are sent with `emit_to(label, ...)`; the frontend must listen with
  `getCurrentWebviewWindow().listen(...)`, not the global `listen()`.

## Conventions

- Rust 2024, stable MSVC toolchain. `thiserror` in library crates, `anyhow` in the exe.
  No `unwrap`/`expect` outside tests unless a comment says why it cannot fail.
- `unsafe` only in thin wrapper modules (`overlay/win32.rs`, `overlay/hit.rs`, and one `win32.rs`
  per feature that needs raw Win32, such as `hotkey/win32.rs`), each block with a `// SAFETY:`
  line. Logic stays outside them, where it can be unit-tested.
- Comments say why, not what. Code, comments and logs in English; user-facing text in Turkish
  first (and English), never hard-coded deep in logic.
- Every pure decision (parsing, layout, safety tiers, text normalisation) gets unit tests.
  What touches the desktop reports its own health through `ctl diag` and the start-up self-check
  in the log, because nobody but the user runs the app.
- Never log secrets; never log what the user said or what is on screen above `debug` level.
- Model ids, prices and limits come from `docs/research` and the embedded `models.json`, not
  from memory.

## Risk spikes (F0)

| Spike | Question | Result |
|---|---|---|
| S3 overlay | Transparent, click-through, no focus steal, two monitors, screenshot exclusion | **Pass** (2026-12-26, Win 11 26300, WebView2 159). `no_redirection_bitmap` + owned window + pinned ex-style. Verified by `overlay-check.ps1` on the portrait monitor at negative coordinates. |
| S5 single exe | `--no-bundle` exe runs from another folder | **Pass** (2026-12-26). 9.7 MB; copied alone to another folder under another name it runs and passes `overlay-check.ps1` on both monitors. Depends only on Windows system DLLs and `api-ms-win-crt-*` (no VC++ redistributable, no WebView2Loader.dll). Control channel closed unless `--dev-ctl`. |
| S1 sherpa-onnx link | Static link next to Tauri, no VC++ redistributable needed | **Pass** (2026-12-26). Config B (`+crt-static` with `sherpa-onnx` `/MT` static libs) links cleanly with Tauri in debug & release (~28.8 MB with ASR+TTS, 0 VC++ redist DLLs, only system32 + ucrt apiset). Config A (`/MD`) fails C++ CRT probe (`exit 101`). |
| S2 Turkish wake word | Recall and false accepts with open-vocabulary KWS | **Benchmarked** (2026-12-26). `seda-c16` runs at 0.013–0.038 CPU s / stream-second in `.spike/s2-kws/`; Stage-2 streaming STT verifier + Turkish fuzzy folding wired in F4. |
| S4 audio | WebView microphone + echo cancellation + concurrent native capture | **Partial pass** (2026-12-26). Headless WebView2 AudioWorklet + Tauri IPC full-duplex smoke test passed (`problems: []`, 0 underruns). Key finding: `blob:` AudioWorklet URLs fail under `tauri.localhost` — serve worklets as same-origin static files. Live mic + AEC test remains for user hands-on testing. |

## Status (0.2.0, 2026-12-27)

Everything below is written, compiles without warnings and has unit tests. Unless it says so, it
has **not** been confirmed on a real desktop yet; do not call it done before the user tried it.

- Overlay, orb, tray, hotkeys, panel, settings; silent start with Windows.
- Chat with Gemini, OpenAI (key or ChatGPT sign-in) and Claude; Antigravity bridge.
- Voice: Gemini Live and GPT-Live, local fallback (local recognition, Windows voice).
- Wake words in a supervised worker process.
- Tools: apps, windows and monitors, files, shell, system, web, screen reading (UI Automation,
  OCR, screenshots) and input, all behind the safety gate.
- Memory, history search, reminders, skills.

Known gaps: the cost of live voice is not recorded; audio spoken in the first second after the
wake word can be lost; the microphone chosen in settings is not used by the wake-word worker;
the updater is not wired up.

The speech model is not in the repo: `crates/ultron-speech/build.rs` embeds it from
`build\models\speech\seda-tiny` or `.spike\s2-kws\models\seda-tiny` when present (CC BY-SA 4.0, see
`THIRD-PARTY.md`).
