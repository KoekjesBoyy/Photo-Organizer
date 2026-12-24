// The other side of the app: commands, events and pictures. The only file that knows Tauri;
// everything that can be asked for is in ../../src-tauri/src/commands.rs.

import { isMac } from './dom.js';

const tauri = window.__TAURI__;
const pictures = tauri.core.convertFileSrc('', 'photo');

/** Run a command. Fails with `{ code, message, room? }`. */
export async function ask(command, args = {}) {
  try {
    return await tauri.core.invoke(command, args);
  } catch (e) {
    throw e && e.code ? e : { code: 'failed', message: String(e?.message ?? e) };
  }
}

/** Call `f` with every event `name`. */
export const listen = (name, f) => tauri.event.listen(name, (e) => f(e.payload));

/** A folder (or a photo in it) dropped on the window. */
export function onDrop({ over, drop, leave }) {
  return tauri.webview.getCurrentWebview().onDragDropEvent(({ payload }) => {
    if (payload.type === 'drop') drop(payload.paths[0]);
    else if (payload.type === 'leave') leave();
    else over();
  });
}

/** What the menu bar of a Mac is made with; nothing on other computers. */
export const menuParts = isMac ? tauri.menu : undefined;

/** Address of a picture, e.g. `picture('thumb', runId, photoId)`. */
export const picture = (...parts) => pictures + parts.join('/');

/** A line in the log of the app. */
export const log = (level, message) => ask('frontend_log', { level, message: String(message) }).catch(() => {});

window.addEventListener('error', (e) => log('error', `${e.message} (${e.filename}:${e.lineno})`));
window.addEventListener('unhandledrejection', (e) => log('error', `not handled: ${e.reason?.stack ?? e.reason?.message ?? e.reason}`));
