// What the home page lists, and in which order. Run by `pnpm test`.
import assert from "node:assert/strict";
import { test } from "node:test";

import { byServiceGroup, serviceGroup } from "../src/lib/service-groups.ts";
import { SHAPES, teamMark, TONES } from "../src/lib/team-mark.ts";
import { currentEvents, todosOf } from "../src/lib/todo.ts";
import type { Alert } from "../src/lib/monitoring-types.ts";
import type { AccessSummary, AdminTeam, Me, Member, MyTeam, TeamDetail, TeamEvent } from "../src/lib/types.ts";

const myTeam = (id: string, over: Partial<MyTeam> = {}): MyTeam => ({ id, name: id, slug: id, status: "active", mode: "individual", role: "leader", decision_note: "", event_invitations: 0, ...over });
const me = (teams: MyTeam[], over: Partial<Me> = {}): Me => ({ account: { id: "me", email: "me@example.org", display_name: "Me", language: "en", theme: "auto", is_admin: false }, teams, invitations: [], tak_admin_url: null, cloudtak_url: null, terms: { version: "1", accepted_at: null }, ...over });
const member = (id: string): Member => ({ account_id: id, email: `${id}@example.org`, display_name: id, role: "member", joined_at: "" });
const access = (over: Partial<AccessSummary>): AccessSummary => ({ id: "a", kind: "individual", username: "u", label: "", account_id: null, generation: 1, created_at: "", regenerated_at: null, active_certificates: 0, next_expiry: null, can_use: true, can_manage: true, ...over });
function detail(team: MyTeam, members: Member[], accesses: AccessSummary[], permissions: Partial<TeamDetail["permissions"]> = {}): TeamDetail {
  const rights = { manage_members: true, manage_team: true, create_shared_access: true, create_external_access: true, create_own_access: true, create_member_access: true, view_devices: true };
  return { team: { ...team, member_cap: 10, request_message: "", requested_by: "", is_virtual: false, created_at: "" }, my_role: team.role, members, invitations: [], accesses, seats_left: 1, permissions: { ...rights, ...permissions } };
}
function event(id: string, over: Partial<TeamEvent>): TeamEvent {
  const permissions = { manage: false, end: false, cancel: false, answer: false, leave: false, composition: false, files: false };
  return { id, name: id, group_name: "", observer_channel: null, observers_may_write: null, starts_at: "2026-12-16T08:00:00Z", ends_at: "2026-12-16T18:00:00Z", cancelled_at: null, cancel_reason: null, phase: "running", organizer: "team", host_team_name: "Host", relation: "accepted", teams: [], groups: [], placement: null, access_placements: [], ...over, permissions: { ...permissions, ...over.permissions } };
}
const alert = (id: number, severity: Alert["severity"]): Alert => ({ id, kind: "disk_full", subject: "", severity, details: {}, raised_at: "", last_seen_at: "", resolved_at: null });

test("the_gravest_comes_first_and_news_is_left_out", () => {
  const alpha = myTeam("alpha");
  const todos = todosOf({
    me: me([alpha], { invitations: [{ id: "i", team_id: "t", team_name: "T", invited_by: "x", created_at: "" }] }),
    details: [detail(alpha, [member("me"), member("hugo")], [access({ account_id: "me" })])],
    events: [{ teamId: "alpha", events: [event("e", { relation: "invited", permissions: { answer: true } as TeamEvent["permissions"] })] }],
    adminTeams: [{ id: "q", status: "pending" } as AdminTeam, { id: "r", status: "active" } as AdminTeam],
    alerts: [alert(1, "low"), alert(2, "warning"), alert(3, "critical")],
  });
  assert.deepEqual(
    todos.map((todo) => (todo.kind === "alert" ? `alert ${todo.alert.severity}` : todo.kind)),
    ["alert critical", "alert warning", "teamInvitation", "eventInvitation", "teamRequest", "memberAccess"],
  );
});

test("an_invitation_the_viewer_may_not_answer_does_not_wait_for_them", () => {
  const alpha = myTeam("alpha", { role: "member" });
  assert.deepEqual(todosOf({ me: me([alpha]), details: [], events: [{ teamId: "alpha", events: [event("e", { relation: "invited" })] }] }), []);
});

test("missing_accesses_are_those_the_viewer_may_create", () => {
  const alpha = myTeam("alpha");
  const kinds = (d: TeamDetail) => todosOf({ me: me([alpha]), details: [d], events: [] }).map((todo) => (todo.kind === "memberAccess" ? todo.members : todo.kind));
  const people = [member("me"), member("hugo"), member("ines")];
  assert.deepEqual(kinds(detail(alpha, people, [])), ["ownAccess", ["hugo", "ines"]]);
  assert.deepEqual(kinds(detail(alpha, people, [], { create_member_access: false })), ["ownAccess"]);
  const shared = myTeam("alpha", { mode: "shared" });
  assert.deepEqual(kinds(detail(shared, people, [access({ kind: "external" })])), ["sharedAccess"]);
  assert.deepEqual(kinds(detail(shared, people, [access({ kind: "shared" })])), []);
  // Suspended: nothing can be created there.
  assert.deepEqual(todosOf({ me: me([myTeam("alpha", { status: "suspended" })]), details: [detail(alpha, people, [])], events: [] }), []);
});

test("an_event_of_two_teams_is_shown_once_from_the_one_that_organises_it", () => {
  const teams = [myTeam("alpha"), myTeam("bravo")];
  const late = event("late", { ends_at: "2026-12-16T20:00:00Z" });
  const lists = [
    { teamId: "alpha", events: [late, event("both", {}), event("asked", { relation: "invited" })] },
    { teamId: "bravo", events: [event("both", { relation: "host" })] },
  ];
  const { phase, events } = currentEvents(me(teams), lists);
  assert.equal(phase, "running");
  assert.deepEqual(events.map((own) => [own.event.id, own.team.id]), [["both", "bravo"], ["late", "alpha"]]);
});

test("without_an_event_under_way_the_next_one_is_shown", () => {
  const soon = event("soon", { phase: "scheduled", starts_at: "2026-12-17T08:00:00Z" });
  const later = event("later", { phase: "scheduled", starts_at: "2026-12-18T08:00:00Z" });
  const { phase, events } = currentEvents(me([myTeam("alpha")]), [{ teamId: "alpha", events: [later, soon, event("over", { phase: "ended" })] }]);
  assert.equal(phase, "scheduled");
  assert.deepEqual(events.map((own) => own.event.id), ["soon"]);
});

test("a_team_keeps_its_mark", () => {
  assert.deepEqual(teamMark("Alpine Rescue"), teamMark(" alpine rescue "));
  const marks = new Set(Array.from({ length: 400 }, (_, i) => Object.values(teamMark(`Team ${i}`)).join(" ")));
  assert.equal(marks.size, SHAPES.length * TONES.length);
});

test("every_service_is_in_a_group", () => {
  for (const service of ["app", "agent", "openldap"]) assert.equal(serviceGroup(service), "teamtak");
  assert.equal(serviceGroup("takserver"), "takserver");
  assert.equal(serviceGroup("takserver-db"), "takserver");
  for (const service of ["postgres", "caddy", "mediamtx"]) assert.equal(serviceGroup(service), "imported");
  assert.equal(serviceGroup("cloudtak-db"), "cloudtak");
  assert.equal(serviceGroup("one-of-tomorrow"), "imported");
  assert.deepEqual(byServiceGroup(["cloudtak-db", "takserver", "postgres", "agent"], (name) => name), [{ group: "teamtak", items: ["agent"] }, { group: "imported", items: ["postgres"] }, { group: "takserver", items: ["takserver"] }, { group: "cloudtak", items: ["cloudtak-db"] }]);
});
