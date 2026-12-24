// What the screens share.

export const store = {
  info: null, // about the app and this computer
  settings: null,
  races: [], // the list on the start screen
  progress: null, // last report of the run that is busy
  screen: '', // name of the screen
  macBar: false, // the menus are at the top of the screen of a Mac
};

const listeners = new Map();

/** Hear about `name`; returns a function that stops it. */
export function on(name, f) {
  if (!listeners.has(name)) listeners.set(name, new Set());
  listeners.get(name).add(f);
  return () => listeners.get(name).delete(f);
}

export const emit = (name, data) => [...(listeners.get(name) ?? [])].forEach((f) => f(data));

let navigate = () => {};
export const setNavigator = (f) => (navigate = f);

/** Show another screen. */
export const go = (screen, params) => navigate(screen, params);
