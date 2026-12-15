// The page of one event: what it is, who plays in which group, and, for those who run it,
// every change. Seen from a team (`/teams/:id/events/:eventId`) or from the administration area
// (`/admin/events/:eventId`); the same page reads only for whoever may not change it.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeftIcon, CalendarClockIcon, LockIcon, LogOutIcon, MailIcon, MapIcon, PencilIcon, RadioTowerIcon, SquareIcon, UserPlusIcon, XIcon } from "lucide-react";
import { useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useParams } from "react-router-dom";
import { toast } from "sonner";

import { PageHeader } from "@/components/app-shell";
import { EventPhaseBadge } from "@/components/badges";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { PackagesHelp, useEventPackages } from "@/components/event-files";
import { AccessName, EventBoard, EventStreams, OBSERVER, ObserverLimits, placementOf, type Board, type BoardTeam } from "@/components/event-groups";
import {
  adminEventActions,
  ChangeDatesDialog,
  EventWhen,
  InvitationText,
  organizerText,
  teamEventActions,
  useAnswerInvitation,
  useEventClock,
  type EventActions,
  type Reload,
  type TeamChoice,
} from "@/components/events-section";
import { MapChooserDialog, MapRow } from "@/components/maps-section";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Select } from "@/components/ui/select";
import { currentLanguage } from "@/i18n";
import { api, ApiError } from "@/lib/api";
import { useErrorText, useNotifyError } from "@/lib/hooks";
import type { EventComposition, Team, TeamEvent } from "@/lib/types";

/** Where the page is looked at from: a team, of which the viewer may be a member, or the administration area. */
type Viewpoint = { kind: "team"; team: Team; isMember: boolean } | { kind: "admin" };

type Confirmation = { kind: "end" | "cancel" | "leave" } | { kind: "remove"; teamId: string; name: string };

/** One line of the summary: what it is about, then what it says. */
function Fact({ icon, label, children, action }: { icon: ReactNode; label: string; children: ReactNode; action?: ReactNode }) {
  return (
    <div className="flex flex-wrap items-start gap-x-3 gap-y-1.5 py-3 first:pt-0 last:pb-0">
      <span className="mt-0.5 text-muted-foreground [&_svg]:size-4">{icon}</span>
      <div className="min-w-0 flex-1 space-y-1">
        <p className="text-xs font-medium text-muted-foreground">{label}</p>
        <div className="text-sm">{children}</div>
      </div>
      {action}
    </div>
  );
}

/** What the viewer may do here, and when nothing, why: the same page reads only for them. */
function rightsText(t: ReturnType<typeof useTranslation>["t"], event: TeamEvent, viewpoint: Viewpoint): string {
  const { permissions } = event;
  if (permissions.manage) return t("events.page.rights.manage");
  if (event.phase === "ended") return t("events.page.rights.ended");
  if (event.phase === "cancelled") return t("events.page.rights.cancelled");
  const host = event.host_team_name ?? "";
  if (viewpoint.kind === "admin") return t("events.page.rights.adminWatch", { host });
  if (event.relation === "invited") return t("events.page.rights.invited", { host });
  if (event.relation === "host") return t("events.page.rights.hostMember");
  if (event.organizer === "admin") return permissions.leave ? t("events.page.rights.byAdminLeader") : t("events.page.rights.byAdminMember");
  return permissions.leave ? t("events.page.rights.participantLeader", { host }) : t("events.page.rights.participantMember", { host });
}

/**
 * Where the team the page is looked at from stands: its group and the channel its devices show,
 * or every channel for a team that observes, and its accesses placed apart from it.
 */
function YourPlace({ event, team, isMember }: { event: TeamEvent; team: Team; isMember: boolean }) {
  const { t } = useTranslation();
  const observes = event.placement?.role === "observer";
  const own = event.placement?.role === "player" ? event.groups.find((group) => group.id === event.placement?.group_id) : undefined;
  const apart = event.access_placements;
  return (
    <div className="space-y-2">
      {observes ? (
        <p>{isMember ? t("events.standing.observesOwn") : t("events.standing.observes")}</p>
      ) : (
        own && (
          <p>
            {/* The first group starts with the event's name: saying it twice tells nothing. */}
            {own.name !== event.name && (
              <>
                {t("events.standing.group")} <span className="font-medium">{own.name}</span>
                {" · "}
              </>
            )}
            {t("events.channel")} <span className="font-mono wrap-anywhere">{own.channel}</span>
          </p>
        )
      )}
      {apart.length > 0 && (
        <div className="text-xs text-muted-foreground">
          <p>{t("events.standing.accesses")}</p>
          <ul className="mt-1 space-y-1 border-l pl-3">
            {apart.map((access) => {
              const group = access.placement?.role === "player" ? event.groups.find((g) => g.id === access.placement?.group_id) : undefined;
              return (
                <li key={access.id}>
                  <AccessName access={access} />
                  {" — "}
                  {group ? (
                    <>
                      {t("events.standing.accessGroup", { group: group.name })} <span className="font-mono wrap-anywhere text-foreground">{group.channel}</span>
                    </>
                  ) : (
                    t("events.standing.accessObserver")
                  )}
                </li>
              );
            })}
          </ul>
        </div>
      )}
      {/* Those who run the event read it on the board: here it is said to whoever observes. */}
      {event.observer_channel && (observes || apart.some((access) => access.placement?.role === "observer")) && (
        <p className="text-xs text-muted-foreground">
          {t("events.standing.observerChannel")} <span className="font-mono wrap-anywhere text-foreground">{event.observer_channel}</span>
          {" · "}
          {t("events.standing.observerChannelHelp")}
        </p>
      )}
      {team.mode === "shared" && isMember && <p className="text-xs text-muted-foreground">{t("events.sharedNote")}</p>}
    </div>
  );
}

/**
 * The board as the viewer may see it: the whole composition for those who run the event and
 * for the administrators; for a participating team, its own group, the teams that play in it
 * with it, and its own accesses placed apart.
 */
function boardOf(event: TeamEvent, composition: EventComposition | undefined, viewpoint: Viewpoint): Board {
  const ownId = viewpoint.kind === "team" ? viewpoint.team.id : null;
  if (composition) {
    return {
      groups: composition.groups,
      teams: composition.teams.map((team) => ({ ...team, own: team.team_id === ownId })),
      editable: composition.permissions.manage,
    };
  }
  const ownName = viewpoint.kind === "team" ? viewpoint.team.name : null;
  const teams: BoardTeam[] = event.teams
    .filter((team) => team.status === "host" || team.status === "accepted")
    .map((team) => {
      const own = team.name === ownName;
      return { team_id: null, name: team.name, status: team.status, placement: team.placement, own, accesses: own ? event.access_placements : [] };
    });
  // An invited team is told where it would stand.
  if (ownName && event.relation === "invited" && !teams.some((team) => team.own)) {
    teams.push({ team_id: null, name: ownName, status: "invited", placement: event.placement, own: true, accesses: event.access_placements });
  }
  return { groups: event.groups, teams, editable: false };
}

/** Invites a team (a host) or puts it in at once (the administrators), in a group or among the observers. */
function AddTeamDialog({ event, actions, candidates, onClose, reload }: { event: TeamEvent; actions: EventActions; candidates: TeamChoice[]; onClose: () => void; reload: Reload }) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const assigns = event.organizer === "admin";
  const [chosen, setChosen] = useState("");
  // Empty: the first group.
  const [place, setPlace] = useState("");
  const [pending, setPending] = useState(false);

  async function submit(submitted: FormEvent) {
    submitted.preventDefault();
    if (!chosen) return;
    setPending(true);
    try {
      // A group deleted since it was chosen would be refused: the first group then.
      const known = place === OBSERVER || event.groups.some((group, index) => index > 0 && group.id === place);
      const added = await actions.addTeam(chosen, known ? placementOf(place) : undefined);
      await reload();
      toast.success(assigns ? t("events.assign.done", { team: added.name }) : t("events.invite.done", { team: added.name }));
      onClose();
    } catch (e) {
      notifyError(e);
      await reload();
    } finally {
      setPending(false);
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-xl" closeLabel={t("common.close")}>
        <form onSubmit={(e) => void submit(e)} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>{assigns ? t("events.assign.label") : t("events.invite.label")}</DialogTitle>
            <DialogDescription>{assigns ? t("events.page.add.assignHelp") : t("events.page.add.inviteHelp")}</DialogDescription>
          </DialogHeader>
          <div className="space-y-1.5">
            <Label htmlFor="add-team">{t("events.page.add.team")}</Label>
            <Select id="add-team" value={chosen} onChange={(e) => setChosen(e.target.value)} disabled={candidates.length === 0} autoFocus>
              <option value="">{candidates.length > 0 ? t("events.invite.placeholder") : assigns ? t("events.assign.noOtherTeam") : t("events.invite.noTeam")}</option>
              {candidates.map((candidate) => (
                <option key={candidate.id} value={candidate.id}>
                  {candidate.is_virtual ? t("team.virtual.named", { team: candidate.name }) : candidate.name}
                </option>
              ))}
            </Select>
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="add-place">{t("events.placement.label")}</Label>
            <Select id="add-place" value={place || (event.groups[0]?.id ?? "")} onChange={(e) => setPlace(e.target.value)}>
              {event.groups.map((group) => (
                <option key={group.id} value={group.id}>
                  {group.name}
                </option>
              ))}
              <option value={OBSERVER}>{t("events.groups.option.observers")}</option>
            </Select>
            {place === OBSERVER && <ObserverLimits />}
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" disabled={pending || !chosen}>
              {assigns ? <UserPlusIcon /> : <MailIcon />}
              {pending ? t("common.working") : assigns ? t("events.assign.submit") : t("events.invite.submit")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** The maps of the event's channels, and the choice of them, for those who run it. */
function EventMapsCard({ event, actions, scope }: { event: TeamEvent; actions: EventActions; scope: string }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const errorText = useErrorText();
  const [choosing, setChoosing] = useState(false);
  const queryKey = ["event-maps", scope, event.id];
  const query = useQuery({ queryKey, queryFn: actions.maps, retry: false });
  const maps = query.data?.maps ?? [];
  return (
    <Card>
      <CardHeader>
        <CardTitle>{t("events.page.maps.title")}</CardTitle>
        <CardDescription>{t("maps.choose.eventDescription")}</CardDescription>
        {query.data && (
          <CardAction>
            <Button variant="outline" onClick={() => setChoosing(true)}>
              <MapIcon />
              {t("events.page.maps.choose")}
            </Button>
          </CardAction>
        )}
      </CardHeader>
      <CardContent>
        {query.isPending && <p className="text-sm text-muted-foreground">{t("common.loading")}</p>}
        {query.isError && (
          <Alert variant="destructive">
            <AlertDescription>{errorText(query.error)}</AlertDescription>
          </Alert>
        )}
        {query.data &&
          (maps.length === 0 ? (
            <p className="text-sm text-muted-foreground">{t("events.page.maps.none")}</p>
          ) : (
            <ul className="divide-y">
              {maps.map((source) => (
                <MapRow key={source.id} source={source} />
              ))}
            </ul>
          ))}
        {event.phase === "scheduled" && maps.length > 0 && <p className="mt-2 text-xs text-muted-foreground">{t("maps.channel.scheduledHelp")}</p>}
      </CardContent>
      {choosing && query.data && (
        <MapChooserDialog
          title={t("maps.choose.eventTitle", { name: event.name })}
          description={t("maps.choose.eventDescription")}
          catalogue={query.data.catalogue}
          selected={maps.map((m) => m.id)}
          perChannel={query.data.per_channel}
          save={actions.setMaps}
          onClose={() => setChoosing(false)}
          onSaved={() => Promise.all([queryClient.invalidateQueries({ queryKey }), queryClient.invalidateQueries({ queryKey: ["maps"] })])}
        />
      )}
    </Card>
  );
}

/** One way to stop: ending, calling off or leaving the event, said with what it does. */
function StopRow({ title, text, button }: { title: string; text: string; button: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-destructive/30 p-3">
      <div className="max-w-xl space-y-0.5">
        <p className="text-sm font-medium">{title}</p>
        <p className="text-xs text-muted-foreground">{text}</p>
      </div>
      {button}
    </div>
  );
}

/** The page once the event is loaded. */
function EventPageBody({
  event,
  viewpoint,
  actions,
  addable,
  reload,
  back,
}: {
  event: TeamEvent;
  viewpoint: Viewpoint;
  actions: EventActions;
  /** The teams that can be added: invited by a host, put in by an administrator. */
  addable: TeamChoice[];
  reload: Reload;
  back: string;
}) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const errorText = useErrorText();
  const notifyError = useNotifyError();
  const [confirming, setConfirming] = useState<Confirmation | null>(null);
  const [editingDates, setEditingDates] = useState(false);
  const [addingTeam, setAddingTeam] = useState(false);
  const { permissions } = event;
  const scope = viewpoint.kind;
  const isMember = viewpoint.kind === "team" && viewpoint.isMember;
  const assigns = event.organizer === "admin";

  const composition = useQuery({
    queryKey: ["event-composition", scope, event.id],
    queryFn: actions.groups.composition,
    enabled: permissions.composition,
    // A team that accepts, or a new access, changes it without anyone clicking here.
    refetchInterval: 30_000,
  });
  const board = boardOf(event, composition.data, viewpoint);
  // Also once the event is over: what was sent stays in TAK Server until it is removed.
  const packages = useEventPackages({ eventId: event.id, filesApi: actions.files, scope, enabled: permissions.files });
  const notTakingPart = event.teams.filter((team) => team.status === "declined" || team.status === "left" || team.status === "removed");
  // A team already invited or taking part cannot be added again; one that declined, left or was removed can.
  const busyTeams = new Set(event.teams.filter((x) => x.status === "invited" || x.status === "accepted").map((x) => x.team_id));
  const candidates = addable.filter((x) => !busyTeams.has(x.id)).sort((a, b) => a.name.localeCompare(b.name, currentLanguage()));
  const streams = composition.data?.streams ?? [];

  async function run(action: () => Promise<{ synced: boolean }>, done: string, after?: () => void) {
    try {
      const result = await action();
      await reload();
      if (result.synced) toast.success(done);
      else toast.warning(t("events.pendingSync"));
      after?.();
    } catch (e) {
      notifyError(e);
      await reload();
    }
  }

  const confirmations = {
    end: { title: t("events.end.title", { event: event.name }), text: t("events.end.text"), label: t("events.end.confirm") },
    cancel: { title: t("events.cancel.title", { event: event.name }), text: t("events.cancel.text"), label: t("events.cancel.confirm") },
    leave: {
      title: t("events.leave.title", { event: event.name }),
      text: assigns ? t("events.leave.textAdmin") : t("events.leave.text"),
      label: t("events.leave.confirm"),
    },
    remove: {
      title: t("events.removeTeam.title", { team: confirming?.kind === "remove" ? confirming.name : "" }),
      text: assigns ? t("events.removeTeam.textAdmin") : t("events.removeTeam.text"),
      label: t("events.removeTeam.confirm"),
    },
  };

  function confirmed(): Promise<unknown> {
    if (!confirming) return Promise.resolve();
    switch (confirming.kind) {
      case "end":
        return run(actions.end, t("events.end.done"));
      case "cancel":
        return run(actions.cancel, t("events.cancel.done"));
      case "leave":
        // The event no longer exists for the team: back to its page.
        return run(actions.leave, t("events.leave.done"), () => navigate(back));
      case "remove": {
        const { teamId, name } = confirming;
        return run(() => actions.removeTeam(teamId), t("events.removeTeam.done", { team: name }));
      }
    }
  }

  const stops = permissions.end || permissions.cancel || permissions.leave;
  return (
    <>
      <PageHeader
        title={event.name}
        description={
          <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <EventPhaseBadge phase={event.phase} />
            <span>{organizerText(t, event, isMember)}</span>
          </span>
        }
      />
      <div className="space-y-6">
        {event.relation === "invited" && viewpoint.kind === "team" && <InvitationAlert event={event} team={viewpoint.team} reload={reload} back={back} />}

        <Card>
          <CardContent className="divide-y">
            <Fact
              icon={<CalendarClockIcon />}
              label={t("events.page.when")}
              action={
                permissions.manage && (
                  <Button variant="outline" size="sm" onClick={() => setEditingDates(true)}>
                    <PencilIcon />
                    {t("events.dates.action")}
                  </Button>
                )
              }
            >
              <p>
                <EventWhen event={event} />
              </p>
              {event.phase === "cancelled" && event.cancel_reason && <p className="text-xs text-muted-foreground">{t(`events.cancelReason.${event.cancel_reason}`)}</p>}
            </Fact>
            {viewpoint.kind === "team" && (event.placement !== null || event.access_placements.length > 0) && (
              <Fact icon={<RadioTowerIcon />} label={event.relation === "invited" ? t("events.page.placeIfAccepted") : t("events.page.place")}>
                <YourPlace event={event} team={viewpoint.team} isMember={viewpoint.isMember} />
              </Fact>
            )}
            <Fact icon={permissions.manage ? <PencilIcon /> : <LockIcon />} label={permissions.manage ? t("events.page.rights.titleManage") : t("events.page.rights.titleRead")}>
              <p className="text-muted-foreground">{rightsText(t, event, viewpoint)}</p>
            </Fact>
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>{t("events.page.board.title")}</CardTitle>
            <CardDescription>{permissions.composition ? t("events.page.board.description") : t("events.page.board.descriptionOwn")}</CardDescription>
            {permissions.manage && (
              <CardAction>
                <Button variant="outline" onClick={() => setAddingTeam(true)}>
                  {assigns ? <UserPlusIcon /> : <MailIcon />}
                  {assigns ? t("events.assign.label") : t("events.invite.label")}
                </Button>
              </CardAction>
            )}
          </CardHeader>
          <CardContent className="space-y-4">
            {composition.isPending && permissions.composition && <p className="text-sm text-muted-foreground">{t("common.loading")}</p>}
            {composition.isError && (
              <Alert variant="destructive">
                <AlertDescription>{errorText(composition.error)}</AlertDescription>
              </Alert>
            )}
            {packages?.error != null && (
              <Alert variant="destructive">
                <AlertTitle>{t("events.page.files.title")}</AlertTitle>
                <AlertDescription>{errorText(packages.error)}</AlertDescription>
              </Alert>
            )}
            {(!permissions.composition || composition.data) && (
              <EventBoard
                event={event}
                board={board}
                packages={packages}
                groupsApi={board.editable ? actions.groups : undefined}
                refresh={reload}
                onRemove={permissions.manage ? (team) => team.team_id && setConfirming({ kind: "remove", teamId: team.team_id, name: team.name }) : undefined}
                canAddGroup={composition.data?.permissions.add_group ?? false}
              />
            )}
            {notTakingPart.length > 0 && (
              <p className="border-t pt-3 text-xs text-muted-foreground">
                {t("events.page.board.notTakingPart")} {notTakingPart.map((team) => `${team.name} (${t(`events.teamStatus.${team.status}`)})`).join(" · ")}
              </p>
            )}
            {board.editable && <p className="text-xs text-muted-foreground">{t("events.page.board.help")}</p>}
            {packages && <PackagesHelp from={packages} scheduled={event.phase === "scheduled"} />}
          </CardContent>
        </Card>

        {streams.length > 0 && (
          <Card>
            <CardHeader>
              <CardTitle>{t("events.groups.streams.title")}</CardTitle>
            </CardHeader>
            <CardContent>
              <EventStreams streams={streams} groups={board.groups} editable={board.editable} groupsApi={actions.groups} refresh={reload} />
            </CardContent>
          </Card>
        )}

        {permissions.manage && <EventMapsCard event={event} actions={actions} scope={scope} />}

        {stops && (
          <Card>
            <CardHeader>
              <CardTitle>{permissions.leave ? t("events.page.stop.titleLeave") : t("events.page.stop.title")}</CardTitle>
            </CardHeader>
            <CardContent className="space-y-3">
              {permissions.end && (
                <StopRow
                  title={t("events.end.action")}
                  text={t("events.end.text")}
                  button={
                    <Button variant="destructive" onClick={() => setConfirming({ kind: "end" })}>
                      <SquareIcon />
                      {t("events.end.action")}
                    </Button>
                  }
                />
              )}
              {/* Once it runs, ending it says the same thing better. */}
              {permissions.cancel && !permissions.end && (
                <StopRow
                  title={t("events.cancel.action")}
                  text={t("events.cancel.text")}
                  button={
                    <Button variant="destructive" onClick={() => setConfirming({ kind: "cancel" })}>
                      <XIcon />
                      {t("events.cancel.action")}
                    </Button>
                  }
                />
              )}
              {permissions.leave && (
                <StopRow
                  title={t("events.leave.action")}
                  text={assigns ? t("events.leave.textAdmin") : t("events.leave.text")}
                  button={
                    <Button variant="destructive" onClick={() => setConfirming({ kind: "leave" })}>
                      <LogOutIcon />
                      {t("events.leave.action")}
                    </Button>
                  }
                />
              )}
            </CardContent>
          </Card>
        )}
      </div>

      {editingDates && <ChangeDatesDialog event={event} actions={actions} onClose={() => setEditingDates(false)} reload={reload} />}
      {addingTeam && <AddTeamDialog event={event} actions={actions} candidates={candidates} onClose={() => setAddingTeam(false)} reload={reload} />}
      <ConfirmDialog
        open={confirming !== null}
        onOpenChange={(next) => !next && setConfirming(null)}
        title={confirming ? confirmations[confirming.kind].title : ""}
        description={<p>{confirming ? confirmations[confirming.kind].text : ""}</p>}
        confirmLabel={confirming ? confirmations[confirming.kind].label : ""}
        // "Cancel" next to "Cancel the event" would read as the same thing.
        dismissLabel={confirming?.kind === "cancel" ? t("events.cancel.keep") : undefined}
        destructive
        onConfirm={confirmed}
      />
    </>
  );
}

/** The invitation at the top of the page of an event the team is invited to. */
function InvitationAlert({ event, team, reload, back }: { event: TeamEvent; team: Team; reload: Reload; back: string }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { answer, pending } = useAnswerInvitation(team, event, reload);
  return (
    <Alert className="border-primary/40">
      <MailIcon />
      <AlertTitle>{t("events.invitation.text", { host: event.host_team_name ?? "", event: event.name })}</AlertTitle>
      <AlertDescription className="space-y-3">
        <p>
          <InvitationText event={event} />
        </p>
        {event.permissions.answer && (
          <div className="flex flex-wrap gap-2">
            <Button size="sm" disabled={pending || team.status !== "active"} onClick={() => void answer(true)}>
              {t("events.invitation.accept")}
            </Button>
            <Button
              variant="outline"
              size="sm"
              disabled={pending}
              // Declined, the event no longer exists for the team.
              onClick={() => void answer(false).then((done) => done && navigate(back))}
            >
              {t("events.invitation.decline")}
            </Button>
          </div>
        )}
      </AlertDescription>
    </Alert>
  );
}

/** The link back to where the event is listed. */
function BackLink({ to, children }: { to: string; children: ReactNode }) {
  return (
    <Link to={to} className="mb-4 inline-flex items-center gap-1 text-sm text-muted-foreground hover:text-foreground">
      <ArrowLeftIcon className="size-4" />
      {children}
    </Link>
  );
}

/** Loading, or why the event cannot be shown. */
function NotShown({ query, back }: { query: { isPending: boolean; error: unknown }; back: ReactNode }) {
  const { t } = useTranslation();
  const errorText = useErrorText();
  if (query.isPending) return <p className="text-sm text-muted-foreground">{t("common.loading")}</p>;
  const missing = query.error instanceof ApiError && query.error.status === 404;
  return (
    <>
      {back}
      <Alert variant="destructive">
        <AlertDescription>{missing ? t("events.page.notFound") : errorText(query.error)}</AlertDescription>
      </Alert>
    </>
  );
}

/** What the page asks again after a change: the event, its lists, and what they count. */
function useReload(eventKey: readonly unknown[]): Reload {
  const queryClient = useQueryClient();
  return () => {
    // A group added or deleted changes the data packages listed: asked again without being
    // waited for, TAK Server answers for them.
    void queryClient.invalidateQueries({ queryKey: ["event-files"] });
    return Promise.all([
      queryClient.invalidateQueries({ queryKey: eventKey }),
      queryClient.invalidateQueries({ queryKey: ["event-composition"] }),
      queryClient.invalidateQueries({ queryKey: ["team-events"] }),
      queryClient.invalidateQueries({ queryKey: ["admin", "events"] }),
      queryClient.invalidateQueries({ queryKey: ["invitable-teams"] }),
      queryClient.invalidateQueries({ queryKey: ["me"] }),
    ]);
  };
}

/** An event seen from one of the teams concerned: its host, a team taking part, or one invited. */
export function TeamEventPage() {
  const { id: teamId = "", eventId = "" } = useParams();
  const queryClient = useQueryClient();
  const teamQuery = useQuery({ queryKey: ["team", teamId], queryFn: () => api.team(teamId), retry: false });
  const eventKey = ["team-event", teamId, eventId] as const;
  const query = useQuery({ queryKey: eventKey, queryFn: () => api.teamEvent(teamId, eventId), retry: false, refetchInterval: 30_000 });
  const event = query.data;
  const team = teamQuery.data?.team;
  const invitable = useQuery({
    queryKey: ["invitable-teams", teamId],
    queryFn: () => api.invitableTeams(teamId),
    enabled: (event?.permissions.manage ?? false) && team?.status === "active",
  });
  const reload = useReload(eventKey);
  useEventClock(event ? [event] : undefined, () => queryClient.invalidateQueries({ queryKey: eventKey }));

  // The tab the event is listed under.
  const backTo = `/teams/${teamId}?tab=events`;
  const back = <BackLink to={backTo}>{team?.name ?? ""}</BackLink>;
  if (!event || !teamQuery.data || !team) {
    return <NotShown query={!event ? query : teamQuery} back={back} />;
  }
  return (
    <>
      {back}
      <EventPageBody
        event={event}
        viewpoint={{ kind: "team", team, isMember: teamQuery.data.my_role !== null }}
        actions={teamEventActions(teamId, eventId)}
        addable={invitable.data?.teams ?? []}
        reload={reload}
        back={backTo}
      />
    </>
  );
}

/** Any event, from the administration area: run there when the administrators organise it. */
export function AdminEventPage() {
  const { t } = useTranslation();
  const { eventId = "" } = useParams();
  const queryClient = useQueryClient();
  const eventKey = ["admin", "event", eventId] as const;
  const query = useQuery({ queryKey: eventKey, queryFn: () => api.adminEvent(eventId), retry: false, refetchInterval: 30_000 });
  const event = query.data;
  const teamsQuery = useQuery({ queryKey: ["admin", "teams"], queryFn: api.adminTeams, enabled: event?.permissions.manage ?? false });
  // The teams an administrator can put in an event: the active ones.
  const activeTeams = (teamsQuery.data?.teams ?? []).filter((team) => team.status === "active").map(({ id, name, is_virtual }) => ({ id, name, is_virtual }));
  const reload = useReload(eventKey);
  useEventClock(event ? [event] : undefined, () => queryClient.invalidateQueries({ queryKey: eventKey }));

  const backTo = "/admin?tab=events";
  const back = <BackLink to={backTo}>{t("events.page.backAdmin")}</BackLink>;
  if (!event) return <NotShown query={query} back={back} />;
  return (
    <>
      {back}
      <EventPageBody event={event} viewpoint={{ kind: "admin" }} actions={adminEventActions(eventId)} addable={activeTeams} reload={reload} back={backTo} />
    </>
  );
}
