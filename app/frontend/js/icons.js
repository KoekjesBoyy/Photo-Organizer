// Line icons on a square of 20.

const dot = (x, y, r = 1) => `<circle class="solid" cx="${x}" cy="${y}" r="${r}"/>`;
const ring = (x, y, r) => `<circle cx="${x}" cy="${y}" r="${r}"/>`;
const line = (d) => `<path d="${d}"/>`;

const ICONS = {
  home: line('M3.5 8.8 10 3.3l6.5 5.5v7.9h-4.4v-4.9H7.9v4.9H3.5z'),
  plus: line('M10 4v12M4 10h12'),
  folder: line('M2.5 15.8V4.7h5.1l1.6 2h8.3v9.1z'),
  open: line('M2.5 15.8V4.7h4.9l1.6 2h6.8v2.6M2.5 15.8l2.3-6.5h13.4l-2.3 6.5z'),
  settings: line('M8.80 4.53L8.87 2.48L11.13 2.48L11.20 4.53L13.02 5.28L14.52 3.89L16.11 5.48L14.72 6.98L15.47 8.80L17.52 8.87L17.52 11.13L15.47 11.20L14.72 13.02L16.11 14.52L14.52 16.11L13.02 14.72L11.20 15.47L11.13 17.52L8.87 17.52L8.80 15.47L6.98 14.72L5.48 16.11L3.89 14.52L5.28 13.02L4.53 11.20L2.48 11.13L2.48 8.87L4.53 8.80L5.28 6.98L3.89 5.48L5.48 3.89L6.98 5.28Z') + ring(10, 10, 2.4),
  help: ring(10, 10, 7.5) + line('M7.8 8a2.2 2.2 0 1 1 3.3 1.9c-.7.4-1.1.8-1.1 1.7') + dot(10, 13.9, 0.9),
  search: ring(8.7, 8.7, 4.9) + line('M12.3 12.3l4.4 4.4'),
  grid: line('M3.3 3.3h5.6v5.6H3.3zM11.1 3.3h5.6v5.6h-5.6zM3.3 11.1h5.6v5.6H3.3zM11.1 11.1h5.6v5.6h-5.6z'),
  photo: line('M2.5 4.3h15v11.4h-15zM2.5 13.2l4.2-4.1 3.6 3.6 2.4-2.2 4.8 4.1') + dot(13.2, 7.4, 1.1),
  check: line('M3.8 10.6l4.1 4.1 8.3-9.4'),
  close: line('M5 5l10 10M15 5L5 15'),
  down: line('M5.5 7.8 10 12.3l4.5-4.5'),
  right: line('M7.8 5.5l4.5 4.5-4.5 4.5'),
  left: line('M12.2 5.5 7.7 10l4.5 4.5'),
  arrow: line('M3.5 10h13M11.7 5.2l4.8 4.8-4.8 4.8'),
  undo: line('M6.8 3.8 3.3 7.3l3.5 3.5M3.3 7.3h8.3a4.5 4.5 0 0 1 0 9H7.8'),
  redo: line('M13.2 3.8l3.5 3.5-3.5 3.5M16.7 7.3H8.4a4.5 4.5 0 0 0 0 9h3.8'),
  pause: line('M7 4.5v11M13 4.5v11'),
  play: line('M6.3 4l9.5 6-9.5 6z'),
  warning: line('M10 3.2l7.6 13.3H2.4zM10 8v4.2') + dot(10, 14.3, 0.9),
  info: ring(10, 10, 7.5) + line('M10 9.2v4.9') + dot(10, 6.4, 0.9),
  more: dot(4.5, 10, 1.4) + dot(10, 10, 1.4) + dot(15.5, 10, 1.4),
  clock: ring(10, 10, 7.5) + line('M10 5.7V10l2.9 1.9'),
  list: line('M4.5 3h11v14h-11zM7.3 6.8h5.4M7.3 10h5.4M7.3 13.2h3.2'),
  number: line('M2.5 5.2h15v9.6h-15zM6 8.2l1.3-.7v5M10.6 7.6h3.2L11.6 12.5'),
  noNumber: line('M2.5 5.2h15v9.6h-15zM5.5 17.5l9-15'),
  question: line('M2.5 4.2h15v11.6h-15zM8.1 8.2a1.9 1.9 0 1 1 2.8 1.6c-.6.4-.9.7-.9 1.4') + dot(10, 13.2, 0.8),
  riders: ring(7.4, 6.8, 2.7) + line('M2.3 16.2c0-3 2.1-4.9 5.1-4.9s5.1 1.9 5.1 4.9M12.6 4.3a2.7 2.7 0 0 1 0 5M14.3 11.7c2.1.6 3.4 2.2 3.4 4.5'),
  hand: line('M3.6 16.4l.9-3.7 9-9 2.8 2.8-9 9zM11.6 5.6l2.8 2.8'),
  move: line('M2.5 15.8V4.7h5.1l1.6 2h8.3v9.1zM6.5 11.2h6.6M10.7 8.8l2.4 2.4-2.4 2.4'),
  copy: line('M6.8 6.8h9.7v9.7H6.8zM13.2 6.8V3.5H3.5v9.7h3.3'),
  fit: line('M3.5 7.3V3.5h3.8M12.7 3.5h3.8v3.8M16.5 12.7v3.8h-3.8M7.3 16.5H3.5v-3.8'),
  zoom: ring(8.7, 8.7, 4.9) + line('M12.3 12.3l4.4 4.4M8.7 6.5v4.4M6.5 8.7h4.4'),
  outside: line('M8.4 4.2H3.8v12h12v-4.6M11.4 3.5h5.1v5.1M16.5 3.5 9.2 10.8'),
  sliders: line('M3 6.2h7.6M15 6.2h2M3 13.8h2M9.4 13.8H17') + ring(12.8, 6.2, 2.1) + ring(7.2, 13.8, 2.1),
  list: line('M7 5.5h9.5M7 10h9.5M7 14.5h9.5') + dot(3.9, 5.5) + dot(3.9, 10) + dot(3.9, 14.5),
  flag: line('M4.5 17V3.5h11l-2.3 3.7 2.3 3.8h-11'),
  small: line('M4 6h12v8H4z'),
  large: line('M2 3.5h16v13H2z'),
  text: line('M3.5 5.5v-2h13v2M10 3.5v13M7.5 16.5h5'),
  speed: line('M3.2 14.5a7.5 7.5 0 1 1 13.6 0M10 12.2l3.3-4') + dot(10, 12.4, 1.2),
};

const NS = 'http://www.w3.org/2000/svg';

export function icon(name) {
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('class', 'icon');
  svg.setAttribute('viewBox', '0 0 20 20');
  svg.setAttribute('aria-hidden', 'true');
  if (!ICONS[name]) console.error('no icon ' + name);
  svg.innerHTML = ICONS[name] ?? '';
  return svg;
}

/** The mark of the app: a number plate with MX on it. */
export function logo() {
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('viewBox', '0 0 34 24');
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('class', 'logo');
  svg.innerHTML =
    '<rect x="1" y="1" width="32" height="22" rx="4" fill="#fff" stroke="#141414" stroke-width="1.6"/>' +
    '<path fill="#141414" d="M5.6 18V6h3l2.9 5.6L14.4 6h3v12h-2.8v-6.8l-2.2 4.3h-1.8l-2.2-4.3V18zM18.4 18l3.6-6.1L18.6 6h3.2l2 3.7 2-3.7H29l-3.4 5.8L29.2 18H26l-2.2-3.9L21.6 18z"/>';
  return svg;
}
