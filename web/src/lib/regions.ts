// Zones of the maps (teamtak_core::regions): `001` is the world, three digits a continent, two
// letters a country.

/** The whole world. */
export const WORLD = "001";

export function isCountry(code: string): boolean {
  return /^[A-Z]{2}$/.test(code);
}

/**
 * The name of a country in a language, from the browser; its code when the browser does not
 * know it. Chrome does not name the world nor the continents: those are in the translations
 * (`maps.region.names`, `useRegionName`).
 */
export function countryName(code: string, language: string): string {
  try {
    return new Intl.DisplayNames([language], { type: "region", fallback: "code" }).of(code) ?? code;
  } catch {
    return code;
  }
}

/** Names a zone in the reader's language. */
export type NameRegion = (code: string) => string;

/** The world, then the continents, then the countries. */
function rank(code: string): number {
  if (code === WORLD) return 0;
  return isCountry(code) ? 2 : 1;
}

/** Zones as lists show them: the world, the continents, then the countries, each by name. */
export function sortRegions(codes: string[], name: NameRegion, language: string): string[] {
  return [...codes].sort((a, b) => rank(a) - rank(b) || name(a).localeCompare(name(b), language));
}

/** One zone of a list and what it holds; `code` is null for what has no zone. */
export interface RegionGroup<T> {
  code: string | null;
  items: T[];
}

/** Sorts items by zone, what has none last. Inside a zone, they keep their order. */
export function groupByRegion<T extends { region: string | null }>(items: T[], name: NameRegion, language: string): RegionGroup<T>[] {
  const codes = [...new Set(items.flatMap((item) => (item.region === null ? [] : [item.region])))];
  const groups: RegionGroup<T>[] = sortRegions(codes, name, language).map((code) => ({ code, items: items.filter((item) => item.region === code) }));
  const rest = items.filter((item) => item.region === null);
  return rest.length > 0 ? [...groups, { code: null, items: rest }] : groups;
}
