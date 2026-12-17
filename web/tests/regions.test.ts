import assert from "node:assert/strict";
import { test } from "node:test";

import { countryName, groupByRegion, sortRegions } from "../src/lib/regions.ts";

const french = (code: string) => ({ "001": "Monde", "002": "Afrique", "150": "Europe" })[code] ?? countryName(code, "fr");

test("countries are named in the reader's language", () => {
  assert.equal(countryName("DE", "fr"), "Allemagne");
  assert.equal(countryName("DE", "en"), "Germany");
  assert.equal(countryName("nonsense", "en"), "nonsense");
});

test("the world comes first, then the continents, then the countries by name", () => {
  // In French: Allemagne, Espagne, France, Suisse.
  assert.deepEqual(sortRegions(["CH", "FR", "150", "ES", "001", "002", "DE"], french, "fr"), ["001", "002", "150", "DE", "ES", "FR", "CH"]);
});

test("maps are grouped by zone, those without one last", () => {
  const maps = [
    { name: "a", region: null },
    { name: "b", region: "FR" },
    { name: "c", region: "001" },
    { name: "d", region: "FR" },
  ];
  const groups = groupByRegion(maps, french, "fr").map((group) => [group.code, group.items.map((m) => m.name).join("")]);
  assert.deepEqual(groups, [
    ["001", "c"],
    ["FR", "bd"],
    [null, "a"],
  ]);
  assert.deepEqual(groupByRegion([], french, "fr"), []);
});
