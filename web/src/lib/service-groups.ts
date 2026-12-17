// The services of the platform by what they are for. A service this version does not know of is one
// more imported component: nothing is ever left out of the page. TeamTAK comes first, then the imported
// components it relies on, TAK Server, and CloudTAK when it is installed.

export const SERVICE_GROUPS = ["teamtak", "imported", "takserver", "cloudtak"] as const;
export type ServiceGroup = (typeof SERVICE_GROUPS)[number];

/** Built on the server by TeamTAK and updated with it. */
const OWN = new Set(["app", "agent", "openldap"]);
/** Built on the server from the TAK Server ZIP: TAK Server and the database only it uses. */
const TAK_SERVER = new Set(["takserver", "takserver-db"]);

export function serviceGroup(service: string): ServiceGroup {
  if (OWN.has(service)) return "teamtak";
  if (TAK_SERVER.has(service)) return "takserver";
  if (service === "cloudtak" || service.startsWith("cloudtak-")) return "cloudtak";
  return "imported";
}

/** The items of each group that has some, in the order of the groups. */
export function byServiceGroup<T>(items: T[], nameOf: (item: T) => string): { group: ServiceGroup; items: T[] }[] {
  return SERVICE_GROUPS.map((group) => ({ group, items: items.filter((item) => serviceGroup(nameOf(item)) === group) })).filter(({ items }) => items.length > 0);
}
