// What waits for the person signed in, gathered from every page: the list at the top of the home
// page, and the counts of the menu. Only things they can deal with themselves are in it.
import type { Alert } from "./monitoring-types";
import type { AdminTeam, Me, MyInvitation, MyTeam, TeamDetail, TeamEvent } from "./types";

export type Todo =
  | { kind: "alert"; alert: Alert }
  | { kind: "teamInvitation"; invitation: MyInvitation }
  | { kind: "eventInvitation"; team: MyTeam; event: TeamEvent }
  | { kind: "teamRequest"; team: AdminTeam }
  /** The viewer has no access of their own in the team yet. */
  | { kind: "ownAccess"; team: MyTeam }
  /** The one access of a team that shares its identity does not exist yet. */
  | { kind: "sharedAccess"; team: MyTeam }
  /** Members without an access, by name: one line for the team, however many they are. */
  | { kind: "memberAccess"; team: MyTeam; members: string[] };

export interface TodoSources {
  me: Me;
  /** What is known of the viewer's active teams so far. */
  details: TeamDetail[];
  /** The events of each of them, by team. */
  events: { teamId: string; events: TeamEvent[] }[];
  /** For an administrator only. */
  adminTeams?: AdminTeam[];
  alerts?: Alert[];
}

function missingAccesses(team: MyTeam, detail: TeamDetail, accountId: string): Todo[] {
  const { accesses, members, permissions } = detail;
  if (detail.team.mode === "shared") {
    return permissions.create_shared_access && !accesses.some((access) => access.kind === "shared") ? [{ kind: "sharedAccess", team }] : [];
  }
  const without = members.filter((member) => !accesses.some((access) => access.kind === "individual" && access.account_id === member.account_id));
  const todos: Todo[] = [];
  if (permissions.create_own_access && without.some((member) => member.account_id === accountId)) todos.push({ kind: "ownAccess", team });
  const others = without.filter((member) => member.account_id !== accountId).map((member) => member.display_name || member.email);
  if (permissions.create_member_access && others.length > 0) todos.push({ kind: "memberAccess", team, members: others });
  return todos;
}

/** The gravest first: what is broken, then who waits for an answer, then what is left to set up. */
export function todosOf({ me, details, events, adminTeams = [], alerts = [] }: TodoSources): Todo[] {
  const teams = me.teams.filter((team) => team.status === "active");
  const alertsOf = (severity: Alert["severity"]): Todo[] => alerts.filter((alert) => alert.severity === severity).map((alert) => ({ kind: "alert", alert }));
  return [
    ...alertsOf("critical"),
    ...alertsOf("warning"),
    ...me.invitations.map((invitation): Todo => ({ kind: "teamInvitation", invitation })),
    ...teams.flatMap((team) =>
      (events.find((list) => list.teamId === team.id)?.events ?? [])
        // A member sees the invitation too: only a leader may answer it.
        .filter((event) => event.relation === "invited" && event.permissions.answer)
        .map((event): Todo => ({ kind: "eventInvitation", team, event })),
    ),
    ...adminTeams.filter((team) => team.status === "pending").map((team): Todo => ({ kind: "teamRequest", team })),
    ...teams.flatMap((team) => {
      const detail = details.find((known) => known.team.id === team.id);
      return detail ? missingAccesses(team, detail, me.account.id) : [];
    }),
  ];
}

/** An event under way or to come, and the viewer's team it is looked at from. */
export interface OwnEvent {
  team: MyTeam;
  event: TeamEvent;
}

/**
 * The events the viewer's teams are in, each once even when several of their teams are: from the
 * one that organises it, otherwise from the first. Those under way, the first to end first; with
 * none, the next to start.
 */
export function currentEvents(me: Me, lists: TodoSources["events"]): { phase: "running" | "scheduled"; events: OwnEvent[] } {
  const seen = new Map<string, OwnEvent>();
  for (const team of me.teams) {
    for (const event of lists.find((list) => list.teamId === team.id)?.events ?? []) {
      if (event.relation !== "host" && event.relation !== "accepted") continue;
      if (!seen.has(event.id) || event.relation === "host") seen.set(event.id, { team, event });
    }
  }
  const all = [...seen.values()];
  const at = (iso: string) => new Date(iso).getTime();
  const running = all.filter(({ event }) => event.phase === "running").sort((a, b) => at(a.event.ends_at) - at(b.event.ends_at));
  if (running.length > 0) return { phase: "running", events: running };
  const next = all.filter(({ event }) => event.phase === "scheduled").sort((a, b) => at(a.event.starts_at) - at(b.event.starts_at));
  return { phase: "scheduled", events: next.slice(0, 1) };
}
