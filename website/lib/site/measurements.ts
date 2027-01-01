/** Real-hardware Windows measurements from 2026-12-24 (120 presses per row). Details in docs/build-record.md. */

export const PCS = {
  desktop: 'Ryzen 5 5600X, Windows 10',
  laptop: 'Core i7-1355U laptop, Windows 11',
};

/** Milliseconds from key press until the list is drawn. */
export const TIMES = [
  { pc: PCS.laptop, items: '500', typical: 33, most: 47, slowest: 50 },
  { pc: PCS.laptop, items: '9,128', typical: 47, most: 50, slowest: 65 },
  { pc: PCS.desktop, items: '500', typical: 33, most: 37, slowest: 491 },
  { pc: PCS.desktop, items: '9,128', typical: 46, most: 52, slowest: 271 },
];

/** Megabytes across both processes (tray and picker window). */
export const MEMORY = [
  { pc: PCS.laptop, start: '9 to 10', few: '14.2', many: '15.2', idle: '1.3' },
  { pc: PCS.desktop, start: '8 to 9', few: '14.7', many: '16.7', idle: '7.8' },
];
