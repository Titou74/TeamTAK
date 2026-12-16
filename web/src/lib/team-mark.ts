// The mark of a team: a plain coloured shape, like the blazes painted along a trail, shown
// beside its name wherever the team appears. It comes from the name alone, which never
// changes, so every page, every viewer and every server draws the same one. Two teams may
// share a mark: it helps the eye, the name beside it is what tells them apart.

export const SHAPES = ["triangle", "disc", "diamond", "bar", "square", "ring", "half", "bars"] as const;
/** No red and no yellow: those two say that something is broken, or waits. */
export const TONES = ["green", "blue", "plum", "ochre", "ink"] as const;

export interface TeamMark {
  shape: (typeof SHAPES)[number];
  tone: (typeof TONES)[number];
}

/** FNV-1a: short, spread well on short names, and the same everywhere. */
function hash(text: string): number {
  let value = 0x811c9dc5;
  for (const char of text) {
    value ^= char.codePointAt(0) ?? 0;
    value = Math.imul(value, 0x01000193) >>> 0;
  }
  return value;
}

export function teamMark(name: string): TeamMark {
  const value = hash(name.trim().toLowerCase());
  const index = value % (SHAPES.length * TONES.length);
  return { shape: SHAPES[index % SHAPES.length], tone: TONES[Math.floor(index / SHAPES.length)] };
}
