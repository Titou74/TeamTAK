// Channel names as the server builds them, to propose one in a form before it exists.
//
// `slugify` is the browser's copy of `slugify` in `crates/core/src/names.rs`, checked against
// the vectors of its unit tests (`web/tests/names.test.ts`). The server takes a name part only
// when it is already a slug, so a difference between the two shows as an error
// (`invalid_channel_name`), never as another channel than the one the organiser read.

/** Prefix of every channel of an event. */
export const EVENT_CHANNEL_PREFIX = "evt-";
/** Longest part of an event's channel that comes from the event's name. */
export const MAX_EVENT_PART_LEN = 24;
/** Longest channel of a team: the slug of its name (`MAX_SLUG_LEN` on the server). */
export const MAX_TEAM_SLUG_LEN = 32;
/** Longest part of a channel that comes from the name of a group added to an event. */
export const MAX_GROUP_PART_LEN = 12;

const FOLDS: [string, string][] = [
  ["àáâãäåÀÁÂÃÄÅ", "a"],
  ["çÇ", "c"],
  ["èéêëÈÉÊË", "e"],
  ["ìíîïÌÍÎÏ", "i"],
  ["ñÑ", "n"],
  ["òóôõöÒÓÔÕÖ", "o"],
  ["ùúûüÙÚÛÜ", "u"],
  ["ýÿÝ", "y"],
  ["œŒ", "oe"],
  ["æÆ", "ae"],
  ["ß", "ss"],
];
const FOLDED = new Map(FOLDS.flatMap(([letters, folded]) => [...letters].map((letter) => [letter, folded] as const)));

/** What a character becomes in a slug; an empty string for one that only separates. */
function fold(char: string): string {
  return FOLDED.get(char) ?? (/^[A-Za-z0-9]$/.test(char) ? char.toLowerCase() : "");
}

/**
 * Lowercase ASCII letters, digits and single dashes; accents are folded, anything else becomes
 * a dash. Cut to `maxLen` characters, without a dash at the end. An empty string when nothing
 * usable is left.
 */
export function slugify(input: string, maxLen: number): string {
  let out = "";
  let dash = false;
  for (const char of input) {
    const folded = fold(char);
    if (folded === "") {
      dash = out !== "";
    } else {
      if (dash) out += "-";
      dash = false;
      out += folded;
    }
  }
  return out.length > maxLen ? out.slice(0, maxLen).replace(/-+$/, "") : out;
}

/**
 * What a field for a name part holds while it is typed in: the slug of the text, with the
 * dash that a separator typed last will become once a letter follows it.
 */
export function typedChannelPart(input: string, maxLen: number): string {
  const slug = slugify(input, maxLen);
  const last = [...input].at(-1);
  const open = slug !== "" && slug.length < maxLen && last !== undefined && fold(last) === "";
  return open ? `${slug}-` : slug;
}

/** True for a name part the server takes as it is: a slug already, `minLen` to `maxLen` characters. */
export function isChannelPart(part: string, minLen: number, maxLen: number): boolean {
  return part.length >= minLen && slugify(part, maxLen) === part;
}

/** The six digits that date a channel, from a local day `YYYY-MM-DD`: `261205`. */
export function channelDay(day: string): string {
  return day.slice(2, 4) + day.slice(5, 7) + day.slice(8, 10);
}
