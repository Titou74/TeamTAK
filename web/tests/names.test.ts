// The vectors are those of the unit tests of `crates/core/src/names.rs`: the browser must
// propose the channel the server would build. Run by `pnpm test`.
import assert from "node:assert/strict";
import { test } from "node:test";

import { channelDay, isChannelPart, MAX_EVENT_PART_LEN, MAX_GROUP_PART_LEN, slugify, typedChannelPart } from "../src/lib/names.ts";

/** `event_channel` of names.rs, for a name whose slug is long enough. */
const eventChannel = (name: string, day: string) => `evt-${slugify(name, MAX_EVENT_PART_LEN)}-${channelDay(day)}`;
/** `group_channel` of names.rs. */
const groupChannel = (event: string, name: string) => `${event}-${slugify(name, MAX_GROUP_PART_LEN)}`;

test("slug_folds_accents_and_collapses_separators", () => {
  assert.equal(slugify("  Équipe  Montagne n°2 ", 32), "equipe-montagne-n-2");
  assert.equal(slugify("Sauveteurs_de l'Œil", 32), "sauveteurs-de-l-oeil");
  assert.equal(slugify("---", 32), "");
  assert.equal(slugify("日本", 32), "");
});

test("slug_is_truncated_without_trailing_dash", () => {
  assert.equal(slugify("abcdefghij klmnopqrst uvwxyzabcd efgh", 21), "abcdefghij-klmnopqrst");
});

test("event_channels_carry_the_event_and_its_date", () => {
  const day = "2026-12-05";
  assert.equal(eventChannel("Exercice Mont-Blanc", day), "evt-exercice-mont-blanc-261205");
  assert.equal(eventChannel("  Fête de l'Été  ", "2027-01-09"), "evt-fete-de-l-ete-270109");
  assert.equal(slugify("A", MAX_EVENT_PART_LEN).length, 1, "one character is not a name");
  assert.equal(slugify("日本", MAX_EVENT_PART_LEN), "");
  assert.equal(slugify("!!!", MAX_EVENT_PART_LEN), "");
  // The event's part is cut to 24 characters, without a trailing dash.
  assert.equal(eventChannel("abcdefghij klmnopqrst uvwxyz-abcdef ghij", day), "evt-abcdefghij-klmnopqrst-uv-261205");
  assert.equal(eventChannel("abcdefghij klmnopqrst u wxyz", day), "evt-abcdefghij-klmnopqrst-u-261205");
  assert.equal(eventChannel("x".repeat(60), day).length, 4 + MAX_EVENT_PART_LEN + 7);
});

test("group_channels_extend_the_channel_of_their_event", () => {
  const event = eventChannel("Exercice Mont-Blanc", "2026-12-05");
  assert.equal(groupChannel(event, "Red force"), "evt-exercice-mont-blanc-261205-red-force");
  assert.equal(groupChannel(event, "Équipe B"), "evt-exercice-mont-blanc-261205-equipe-b");
  assert.equal(groupChannel(event, "B"), "evt-exercice-mont-blanc-261205-b");
  assert.equal(groupChannel(event, "Opposing forces"), "evt-exercice-mont-blanc-261205-opposing-for");
  assert.equal(slugify("!!!", MAX_GROUP_PART_LEN), "");
  assert.equal(groupChannel(eventChannel("x".repeat(60), "2026-12-05"), "y".repeat(60)).length, 48);
});

test("a_channel_takes_the_name_part_its_organiser_confirmed", () => {
  for (const good of ["mont-blanc", "mb", "x".repeat(MAX_EVENT_PART_LEN)]) {
    assert.ok(isChannelPart(good, 2, MAX_EVENT_PART_LEN), good);
  }
  // Nothing is folded or cut: a part that is not a slug already is refused.
  for (const bad of ["", "m", "Mont-Blanc", "mont blanc", "mont--blanc", "-mont", "mont-", "été", "a_b", "x".repeat(25)]) {
    assert.ok(!isChannelPart(bad, 2, MAX_EVENT_PART_LEN), JSON.stringify(bad));
  }
  for (const good of ["red", "b", "y".repeat(MAX_GROUP_PART_LEN)]) {
    assert.ok(isChannelPart(good, 1, MAX_GROUP_PART_LEN), good);
  }
  for (const bad of ["", "Red", "red force", "red-", "-red", "r--d", "a_READ", "y".repeat(13)]) {
    assert.ok(!isChannelPart(bad, 1, MAX_GROUP_PART_LEN), JSON.stringify(bad));
  }
});

test("no_name_ends_in_a_direction_suffix_by_accident", () => {
  for (const name of ["alpha_read", "alpha_READ", "alpha_write", "a_b"]) {
    assert.ok(!slugify(name, 32).includes("_"), name);
  }
});

// Not in names.rs: what the field of a name part holds while it is typed in.
test("a name part can be typed one character at a time", () => {
  let field = "";
  for (const key of "Mont Blanc--é 2") field = typedChannelPart(field + key, MAX_EVENT_PART_LEN);
  assert.equal(field, "mont-blanc-e-2");
  assert.equal(typedChannelPart("mont-", 24), "mont-", "the dash waits for the next letter");
  assert.equal(typedChannelPart("mont ", 24), "mont-");
  assert.equal(typedChannelPart("-", 24), "", "no dash first");
  assert.equal(typedChannelPart("abc-", 3), "abc", "no dash past the limit");
  assert.equal(typedChannelPart("abcd", 3), "abc");
  assert.equal(typedChannelPart("Red force", MAX_GROUP_PART_LEN), "red-force");
});

test("the day of a channel is the six digits of a local date", () => {
  assert.equal(channelDay("2026-12-05"), "261205");
  assert.equal(channelDay("2027-01-09"), "270109");
});
