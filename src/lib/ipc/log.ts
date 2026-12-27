import { call } from './core';

type Level = 'error' | 'warn' | 'info';

/**
 * Command `frontend_log`: writes a line to the app's log file. Any window.
 * Never pass secrets or what the user said.
 */
export function log(level: Level, message: string): void {
  // If logging itself fails there is nowhere left to report it.
  void call('frontend_log', { level, message }).catch(() => {});
}

function describe(reason: unknown): string {
  if (reason instanceof Error) return reason.stack ?? `${reason.name}: ${reason.message}`;
  if (typeof reason === 'object' && reason !== null) {
    try {
      return JSON.stringify(reason);
    } catch {
      // Fall through to the plain conversion.
    }
  }
  return String(reason);
}

/**
 * Sends this window's uncaught errors to the app's log. Overlay windows cannot take focus, so
 * nobody can open their developer tools to see what went wrong.
 */
export function reportErrors(): void {
  window.addEventListener('error', (event) => {
    log('error', `${event.message} (${event.filename}:${event.lineno}:${event.colno})`);
  });
  window.addEventListener('unhandledrejection', (event) => {
    log('error', `unhandled rejection: ${describe(event.reason)}`);
  });
  document.addEventListener('securitypolicyviolation', (event) => {
    log('error', `CSP blocked ${event.violatedDirective}: ${event.blockedURI}`);
  });
}
