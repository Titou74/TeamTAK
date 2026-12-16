// The services of the platform by what they are for. A service this version does not know of is one
// more imported component: nothing is ever left out of the page.

export const SERVICE_GROUPS = ["teamtak", "imported", "cloudtak"] as const;
export type ServiceGroup = (typeof SERVICE_GROUPS)[number];

/** Written by the project and built on the server. */
const OWN = new Set(["app", "agent"]);

export function serviceGroup(service: string): ServiceGroup {
  if (OWN.has(service)) return "teamtak";
  if (service === "cloudtak" || service.startsWith("cloudtak-")) return "cloudtak";
  return "imported";
}

/** The items of each group that has some, in the order of the groups. */
export function byServiceGroup<T>(items: T[], nameOf: (item: T) => string): { group: ServiceGroup; items: T[] }[] {
  return SERVICE_GROUPS.map((group) => ({ group, items: items.filter((item) => serviceGroup(nameOf(item)) === group) })).filter(({ items }) => items.length > 0);
}
