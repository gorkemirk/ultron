import { invoke } from '@tauri-apps/api/core';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';

/**
 * The one door between a window and the main process.
 *
 * Inside the app, `call` invokes a Rust command and `on` listens to events that reach this
 * window (sent to it alone or to every window). Outside the app (a lab page in a plain
 * browser, a unit test) both are answered by the handlers that a lab registers with
 * `labHandle` and `labEmit`, so every window can be built and looked at without the app.
 *
 * Every other file in `src/lib/ipc` is a typed wrapper over these two functions. Windows use
 * the wrappers and never call `invoke` or `listen` themselves.
 */

export type Unlisten = () => void;

/** Mirrors `IpcErrorCode` in src-tauri/src/ipc.rs. */
export const IPC_ERROR_CODES = [
  /** The arguments make no sense (a shortcut that cannot be parsed, an unknown monitor). */
  'invalid',
  /** This window is not allowed to use this command. */
  'forbidden',
  /** No AI account is connected yet. */
  'not_connected',
  /** The feature exists but cannot work right now (no microphone, offline, ...). */
  'unavailable',
  /** A bug or an unexpected system error; details are in the log file. */
  'internal',
] as const;

export type IpcErrorCode = (typeof IPC_ERROR_CODES)[number];

/** What every command rejects with. `message` is English and meant for the log, not the user. */
export interface IpcError {
  code: IpcErrorCode;
  message: string;
}

export function isIpcError(value: unknown): value is IpcError {
  if (typeof value !== 'object' || value === null) return false;
  const { code, message } = value as Record<string, unknown>;
  return typeof message === 'string' && (IPC_ERROR_CODES as readonly unknown[]).includes(code);
}

/** Turns whatever a failed call threw into an `IpcError`. */
export function toIpcError(reason: unknown): IpcError {
  if (isIpcError(reason)) return reason;
  const message = reason instanceof Error ? reason.message : String(reason);
  return { code: 'internal', message };
}

/** True inside the app's WebView, false in a plain browser or a test runner. */
export const inTauri: boolean =
  typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

type LabHandler = (args: Record<string, unknown>) => unknown;
type LabListener = (payload: unknown) => void;

const labCommands = new Map<string, LabHandler>();
const labListeners = new Map<string, Set<LabListener>>();

/** Lab and test use: answers `call(command)` when the app is not there. */
export function labHandle(command: string, handler: LabHandler): void {
  labCommands.set(command, handler);
}

/** Lab and test use: delivers an event as the main process would. */
export function labEmit(event: string, payload: unknown): void {
  for (const listener of labListeners.get(event) ?? []) listener(payload);
}

/** Invokes a command. Rejects with an `IpcError`, never with anything else. */
export async function call<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  try {
    if (inTauri) return await invoke<T>(command, args);
    const handler = labCommands.get(command);
    if (!handler) throw new Error(`no lab handler for the command \`${command}\``);
    return (await handler(args)) as T;
  } catch (reason) {
    throw toIpcError(reason);
  }
}

/**
 * Listens to an event from the main process.
 *
 * The main process sends most events to one window (`emit_to`). A plain `listen()` from
 * '@tauri-apps/api/event' does not receive those, so this listens on the window itself, which
 * receives both the targeted and the broadcast kind.
 */
export async function on<T>(event: string, handler: (payload: T) => void): Promise<Unlisten> {
  if (inTauri) {
    return getCurrentWebviewWindow().listen<T>(event, (message) => handler(message.payload));
  }
  const listener: LabListener = (payload) => handler(payload as T);
  let listeners = labListeners.get(event);
  if (!listeners) {
    listeners = new Set();
    labListeners.set(event, listeners);
  }
  listeners.add(listener);
  const registered = listeners;
  return () => registered.delete(listener);
}
