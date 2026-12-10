import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CalendarClockIcon, CalendarPlusIcon, ChevronDownIcon, ChevronRightIcon, MailIcon } from "lucide-react";
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router-dom";
import { toast } from "sonner";

import { EventPhaseBadge } from "@/components/badges";
import { ChannelField } from "@/components/event-groups";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { api, ApiError, type EventFilesApi, type EventGroupsApi, type NewEvent, type Synced } from "@/lib/api";
import { browserTimeZone, formatDateTimeRange, formatRelative, fromLocalInput, toLocalInput } from "@/lib/format";
import { currentLanguage } from "@/i18n";
import { useErrorText, useNotifyError } from "@/lib/hooks";
import { channelDay, EVENT_CHANNEL_PREFIX, isChannelPart, MAX_EVENT_PART_LEN, slugify } from "@/lib/names";
import type { ChannelMaps, InvitableTeam, Placement, Team, TeamEvent } from "@/lib/types";

export type Reload = () => Promise<unknown>;

/**
 * The calls that act on one event: through the routes of the team the user acts for, or
 * through those of the administration area. Each is only called when the event's
 * permissions allow it.
 */
export interface EventActions {
  /**
   * A host invites a team; an administrator puts it in an event they organise. `placement`:
   * the group it is put in, or the observers; the first group without it.
   */
  addTeam: (teamId: string, placement?: Placement) => Promise<{ name: string }>;
  removeTeam: (teamId: string) => Promise<Synced>;
  updateDates: (dates: { starts_at?: string; ends_at?: string }) => Promise<Synced>;
  end: () => Promise<Synced>;
  cancel: () => Promise<Synced>;
  leave: () => Promise<Synced>;
  /** The maps of the event's channel, and the catalogue to pick from. */
  maps: () => Promise<ChannelMaps>;
  setMaps: (sourceIds: string[]) => Promise<Synced>;
  /** The groups of the event and who stands where. */
  groups: EventGroupsApi;
  /** The data packages sent to the groups of the event. */
  files: EventFilesApi;
}

export function teamEventActions(teamId: string, eventId: string): EventActions {
  return {
    addTeam: (otherTeamId, placement) => api.inviteTeamToEvent(teamId, eventId, otherTeamId, placement),
    removeTeam: (otherTeamId) => api.removeTeamFromEvent(teamId, eventId, otherTeamId),
    updateDates: (dates) => api.updateEvent(teamId, eventId, dates),
    end: () => api.endEvent(teamId, eventId),
    cancel: () => api.cancelEvent(teamId, eventId),
    leave: () => api.leaveEvent(teamId, eventId),
    maps: () => api.eventMaps(teamId, eventId),
    setMaps: (ids) => api.setEventMaps(teamId, eventId, ids),
    groups: api.eventGroups(teamId, eventId),
    files: api.eventFiles(teamId, eventId),
  };
}

/** The administration area: it cancels any event and runs the ones the administrators organise. */
export function adminEventActions(eventId: string): EventActions {
  return {
    addTeam: (teamId, placement) => api.adminAssignTeam(eventId, teamId, placement),
    removeTeam: (teamId) => api.adminRemoveTeamFromEvent(eventId, teamId),
    updateDates: (dates) => api.adminUpdateEvent(eventId, dates),
    end: () => api.adminEndEvent(eventId),
    cancel: () => api.adminCancelEvent(eventId),
    // An administrator organises; leaving is for the teams.
    leave: () => Promise.reject(new Error("an administrator does not leave an event")),
    maps: () => api.adminEventMaps(eventId),
    setMaps: (ids) => api.adminSetEventMaps(eventId, ids),
    groups: api.adminEventGroups(eventId),
    files: api.adminEventFiles(eventId),
  };
}

/** The date that says where an event stands: its start, its end, or when it was called off. */
export function turningPoint(event: TeamEvent): string {
  if (event.phase === "scheduled") return event.starts_at;
  if (event.phase === "cancelled") return event.cancelled_at ?? event.ends_at;
  return event.ends_at;
}

/** Start and end of an event, entered in the browser's time zone. */
function DateFields({
  start,
  end,
  onStart,
  onEnd,
  startDisabled,
  idPrefix,
}: {
  start: string;
  end: string;
  onStart: (value: string) => void;
  onEnd: (value: string) => void;
  startDisabled?: boolean;
  idPrefix: string;
}) {
  const { t } = useTranslation();
  return (
    <>
      <div className="grid gap-3 sm:grid-cols-2">
        <div className="space-y-1.5">
          <Label htmlFor={`${idPrefix}-start`}>{t("events.form.start")}</Label>
          <Input
            id={`${idPrefix}-start`}
            type="datetime-local"
            required={!startDisabled}
            disabled={startDisabled}
            value={start}
            onChange={(e) => onStart(e.target.value)}
          />
        </div>
        <div className="space-y-1.5">
          <Label htmlFor={`${idPrefix}-end`}>{t("events.form.end")}</Label>
          <Input id={`${idPrefix}-end`} type="datetime-local" required min={start || undefined} value={end} onChange={(e) => onEnd(e.target.value)} />
        </div>
      </div>
      <p className="text-xs text-muted-foreground">{t("events.form.timeZone", { zone: browserTimeZone() })}</p>
    </>
  );
}

/** The refusals of a new event the form shows next to a field, and which one. */
const REFUSED_FIELDS: Record<string, "name" | "channel" | undefined> = {
  invalid_event_name: "name",
  event_name_taken: "name",
  invalid_channel_name: "channel",
  channel_name_taken: "channel",
  invalid_channel_date: "channel",
};

function nextHour(offsetHours: number): string {
  const date = new Date();
  date.setMinutes(0, 0, 0);
  date.setHours(date.getHours() + 1 + offsetHours);
  return toLocalInput(date);
}

/** A team to pick in a list: its identifier and its name, nothing else. */
export type TeamChoice = InvitableTeam;

/** Ticks the teams an administrator puts in a new event. */
function TeamPicker({ teams, chosen, onChange }: { teams: TeamChoice[]; chosen: Set<string>; onChange: (chosen: Set<string>) => void }) {
  const { t } = useTranslation();
  const sorted = [...teams].sort((a, b) => a.name.localeCompare(b.name, currentLanguage()));
  function toggle(id: string, on: boolean) {
    const next = new Set(chosen);
    if (on) next.add(id);
    else next.delete(id);
    onChange(next);
  }
  return (
    <fieldset className="space-y-1.5">
      <legend className="text-sm font-medium">{t("events.assign.teams")}</legend>
      {sorted.length === 0 ? (
        <p className="text-sm text-muted-foreground">{t("events.assign.noTeam")}</p>
      ) : (
        <ul className="max-h-48 space-y-1 overflow-y-auto rounded-lg border p-2">
          {sorted.map((team) => (
            <li key={team.id}>
              <label className="flex items-center gap-2 text-sm">
                <input type="checkbox" className="size-4 accent-primary" checked={chosen.has(team.id)} onChange={(e) => toggle(team.id, e.target.checked)} />
                {team.is_virtual ? t("team.virtual.named", { team: team.name }) : team.name}
              </label>
            </li>
          ))}
        </ul>
      )}
      <p className="text-xs text-muted-foreground">{t("events.assign.help")}</p>
    </fieldset>
  );
}

/**
 * The form of a new event. A team creates one it hosts; an administrator creates one they
 * organise, and picks the teams that take part (`teams`) at once.
 */
export function CreateEventDialog({
  open,
  onOpenChange,
  description,
  teams,
  create,
  createdText,
  reload,
  pageOf,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  description: ReactNode;
  /** The teams an administrator can put in the event; absent for a team's own event. */
  teams?: TeamChoice[];
  create: (body: NewEvent & { team_ids: string[] }) => Promise<Synced & { id: string }>;
  createdText: string;
  reload: Reload;
  /** Where the page of the event created is. */
  pageOf: (eventId: string) => string;
}) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const errorText = useErrorText();
  const navigate = useNavigate();
  const [name, setName] = useState("");
  // `null`: the channel follows the name, until its organiser writes their own.
  const [typed, setTyped] = useState<string | null>(null);
  const [refused, setRefused] = useState<{ field: "name" | "channel"; error: ApiError } | null>(null);
  const [startNow, setStartNow] = useState(false);
  const [start, setStart] = useState(() => nextHour(0));
  const [end, setEnd] = useState(() => nextHour(4));
  const [chosen, setChosen] = useState<Set<string>>(() => new Set());
  const [pending, setPending] = useState(false);

  const startsAt = startNow ? null : fromLocalInput(start);
  const endsAt = fromLocalInput(end);
  // Only the order of the two dates is checked here; the server refuses an end already past.
  const ordered = endsAt !== null && (startsAt === null || new Date(endsAt).getTime() > new Date(startsAt).getTime());
  // The channel proposed: `evt-`, a name part the organiser may change, and the local day of
  // the start, the one the form shows (today for an event that starts now).
  const part = typed ?? slugify(name, MAX_EVENT_PART_LEN);
  // While it is typed in, the field may end with a dash that waits for a letter: it is not sent.
  const sent = slugify(part, MAX_EVENT_PART_LEN);
  const partValid = isChannelPart(sent, 2, MAX_EVENT_PART_LEN);
  const day = (startNow || startsAt === null ? toLocalInput(new Date()) : start).slice(0, 10);
  const valid = name.trim().length >= 2 && (startNow || startsAt !== null) && ordered && partValid;

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!endsAt) return;
    setPending(true);
    setRefused(null);
    try {
      // A team that stopped being active since the list was read would be refused.
      const teamIds = teams ? [...chosen].filter((id) => teams.some((team) => team.id === id)) : [];
      const created = await create({
        name,
        ends_at: endsAt,
        team_ids: teamIds,
        channel_name: sent,
        channel_date: day,
        ...(startsAt ? { starts_at: startsAt } : {}),
      });
      await reload();
      if (created.synced) toast.success(createdText);
      else toast.warning(t("events.pendingSync"));
      onOpenChange(false);
      setName("");
      setTyped(null);
      setChosen(new Set());
      // The rest (groups, teams, maps) is set on the event's own page.
      navigate(pageOf(created.id));
    } catch (e) {
      // A refusal of the name or of the channel is said next to the field it is about.
      const field = e instanceof ApiError ? REFUSED_FIELDS[e.code] : undefined;
      if (e instanceof ApiError && field) setRefused({ field, error: e });
      else notifyError(e);
    } finally {
      setPending(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-xl" closeLabel={t("common.close")}>
        <form onSubmit={(e) => void submit(e)} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>{t("events.create.title")}</DialogTitle>
            <DialogDescription>{description}</DialogDescription>
          </DialogHeader>
          <div className="space-y-1.5">
            <Label htmlFor="event-name">{t("events.create.name")}</Label>
            <Input
              id="event-name"
              required
              minLength={2}
              maxLength={60}
              value={name}
              onChange={(e) => {
                setName(e.target.value);
                setRefused(null);
              }}
              aria-invalid={refused?.field === "name"}
              autoFocus
            />
            {refused?.field === "name" && (
              <p role="alert" className="text-sm text-destructive">
                {errorText(refused.error)}
              </p>
            )}
          </div>
          <ChannelField
            id="event-channel"
            before={EVENT_CHANNEL_PREFIX}
            after={`-${channelDay(day)}`}
            value={part}
            onChange={(next) => {
              setTyped(next);
              setRefused(null);
            }}
            // Left empty, the field proposes again.
            onLeave={(next) => setTyped(next === "" ? null : next)}
            maxLength={MAX_EVENT_PART_LEN}
            invalid={!partValid && (name.trim() !== "" || typed !== null) ? t("events.create.channelInvalid") : null}
            help={t("events.create.channelHelp")}
            error={refused?.field === "channel" ? errorText(refused.error) : null}
          />
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" className="size-4 accent-primary" checked={startNow} onChange={(e) => setStartNow(e.target.checked)} />
            {t("events.create.startNow")}
          </label>
          <DateFields idPrefix="event-new" start={startNow ? "" : start} end={end} onStart={setStart} onEnd={setEnd} startDisabled={startNow} />
          {!ordered && endsAt !== null && <p className="text-sm text-destructive">{t("events.form.endBeforeStart")}</p>}
          {teams && <TeamPicker teams={teams} chosen={chosen} onChange={setChosen} />}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" disabled={pending || !valid}>
              {pending ? t("common.working") : t("events.create.submit")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function ChangeDatesDialog({ event, actions, onClose, reload }: { event: TeamEvent; actions: EventActions; onClose: () => void; reload: Reload }) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const running = event.phase === "running";
  const [start, setStart] = useState(() => toLocalInput(new Date(event.starts_at)));
  const [end, setEnd] = useState(() => toLocalInput(new Date(event.ends_at)));
  const [pending, setPending] = useState(false);

  const startsAt = fromLocalInput(start);
  const endsAt = fromLocalInput(end);
  const ordered = startsAt !== null && endsAt !== null && new Date(endsAt).getTime() > new Date(startsAt).getTime();

  async function submit(submitted: FormEvent) {
    submitted.preventDefault();
    if (!startsAt || !endsAt) return;
    setPending(true);
    try {
      // Once the event runs its start is history: only the end is sent.
      const result = await actions.updateDates(running ? { ends_at: endsAt } : { starts_at: startsAt, ends_at: endsAt });
      await reload();
      if (result.synced) toast.success(t("events.dates.done"));
      else toast.warning(t("events.pendingSync"));
      onClose();
    } catch (e) {
      notifyError(e);
    } finally {
      setPending(false);
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-xl" closeLabel={t("common.close")}>
        <form onSubmit={(e) => void submit(e)} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>{t("events.dates.title", { event: event.name })}</DialogTitle>
            <DialogDescription>{running ? t("events.dates.running") : t("events.dates.description")}</DialogDescription>
          </DialogHeader>
          <DateFields idPrefix="event-edit" start={start} end={end} onStart={setStart} onEnd={setEnd} startDisabled={running} />
          {!ordered && <p className="text-sm text-destructive">{t("events.form.endBeforeStart")}</p>}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" disabled={pending || !ordered}>
              {pending ? t("common.working") : t("events.dates.submit")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** Who runs an event, as its pages say it. */
export function organizerText(t: ReturnType<typeof useTranslation>["t"], event: TeamEvent, isMember: boolean): string {
  if (event.organizer === "admin") return t("events.organizedByAdmin");
  if (event.relation === "host" && isMember) return t("events.hostedByUs");
  return t("events.hostedBy", { team: event.host_team_name ?? "" });
}

/** When an event takes place, and where it stands now. */
export function EventWhen({ event }: { event: TeamEvent }) {
  const { t } = useTranslation();
  return (
    <>
      {formatDateTimeRange(event.starts_at, event.ends_at)}
      <span className="text-muted-foreground">
        {" · "}
        {t(`events.when.${event.phase}`, { relative: formatRelative(turningPoint(event)) })}
      </span>
    </>
  );
}

/** Where the team an event is listed for stands in it, in a few words: its group, or the observers. */
function placeText(t: ReturnType<typeof useTranslation>["t"], event: TeamEvent): ReactNode {
  if (event.placement?.role === "observer") return t("events.list.observes");
  const group = event.placement ? event.groups.find((g) => g.id === event.placement?.group_id) : undefined;
  if (!group) return null;
  return (
    <>
      {group.name !== event.name && <>{t("events.list.group", { group: group.name })} · </>}
      {t("events.list.channel")} <span className="font-mono">{group.channel}</span>
    </>
  );
}

/**
 * One event in a list: what it is, when, and where the team stands, in two lines. Everything
 * else, and every change, is on its own page, which the line opens.
 */
export function EventListItem({ event, to, isMember }: { event: TeamEvent; to: string; isMember: boolean }) {
  const { t } = useTranslation();
  const taking = event.teams.filter((team) => team.status === "host" || team.status === "accepted").length;
  const waiting = event.teams.filter((team) => team.status === "invited").length;
  const place = event.relation === null ? null : placeText(t, event);
  return (
    <li>
      <Link to={to} className="-mx-2 flex items-center gap-3 rounded-lg px-2 py-3 outline-none hover:bg-accent/60 focus-visible:ring-2 focus-visible:ring-ring">
        <CalendarClockIcon className="size-4 shrink-0 text-muted-foreground" />
        <div className="min-w-0 flex-1 space-y-0.5">
          <p className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <span className="text-sm font-medium wrap-anywhere">{event.name}</span>
            <EventPhaseBadge phase={event.phase} />
          </p>
          <p className="text-sm">
            <EventWhen event={event} />
          </p>
          <p className="text-xs text-muted-foreground">
            {organizerText(t, event, isMember)}
            {/* Only those who see the whole event are given every team. */}
            {event.permissions.composition && (
              <>
                {" · "}
                {t("events.list.teams", { count: taking })}
                {waiting > 0 && <> · {t("events.list.waiting", { count: waiting })}</>}
                {" · "}
                {t("events.groups.count", { count: event.groups.length })}
              </>
            )}
            {place && <> · {place}</>}
          </p>
        </div>
        <ChevronRightIcon className="size-4 shrink-0 text-muted-foreground" />
      </Link>
    </li>
  );
}

/** Accepts or declines an invitation of the team to an event. */
export function useAnswerInvitation(team: Team, event: TeamEvent, reload: Reload) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const [pending, setPending] = useState(false);
  async function answer(accept: boolean): Promise<boolean> {
    setPending(true);
    try {
      const result = await api.answerEvent(team.id, event.id, accept);
      await reload();
      if (!result.synced) toast.warning(t("events.pendingSync"));
      else if (accept) toast.success(t("events.invitation.accepted", { event: event.name }));
      else toast.success(t("events.invitation.declined"));
      return true;
    } catch (e) {
      notifyError(e);
      await reload();
      return false;
    } finally {
      setPending(false);
    }
  }
  return { answer, pending };
}

/** What an invitation says: who invites, who else takes part, and what accepting does. */
export function InvitationText({ event }: { event: TeamEvent }) {
  const { t } = useTranslation();
  const others = event.teams.filter((x) => x.status !== "host").map((x) => x.name);
  // A team that observes is not told who plays, and no team of the event will see it.
  if (event.placement?.role === "observer") return <>{t("events.invitation.effectObserver")}</>;
  return (
    <>
      {others.length > 0 ? t("events.invitation.others", { teams: others.join(", ") }) : t("events.invitation.first")} {t("events.invitation.effect")}
    </>
  );
}

/** An invitation waiting for the team's answer; only its leaders see it. */
function InvitationItem({ team, event, reload }: { team: Team; event: TeamEvent; reload: Reload }) {
  const { t } = useTranslation();
  const { answer, pending } = useAnswerInvitation(team, event, reload);
  return (
    <li className="space-y-2 rounded-lg border border-primary/40 p-3">
      <div className="flex flex-wrap items-start gap-3">
        <MailIcon className="mt-0.5 size-4 text-primary" />
        <div className="min-w-0 flex-1 space-y-1">
          <p className="text-sm font-medium">{t("events.invitation.text", { host: event.host_team_name ?? "", event: event.name })}</p>
          <p className="text-sm">
            <EventWhen event={event} />
          </p>
          <p className="text-xs text-muted-foreground">
            <InvitationText event={event} />
          </p>
          <Link to={`/teams/${team.id}/events/${event.id}`} className="inline-flex items-center gap-0.5 text-xs font-medium underline-offset-2 hover:underline">
            {t("events.list.details")}
            <ChevronRightIcon className="size-3.5" />
          </Link>
        </div>
        <div className="flex gap-2">
          <Button variant="outline" size="sm" disabled={pending} onClick={() => void answer(false)}>
            {t("events.invitation.decline")}
          </Button>
          <Button size="sm" disabled={pending || team.status !== "active"} onClick={() => void answer(true)}>
            {t("events.invitation.accept")}
          </Button>
        </div>
      </div>
    </li>
  );
}

/**
 * Keeps a list of events current: an event changes state at its start and at its end
 * without anyone clicking, so the list is asked again right after the next of those
 * moments; and "starts in 5 minutes" is drawn again now and then, so it does not go stale
 * between two answers of the server.
 */
export function useEventClock(events: TeamEvent[] | undefined, refresh: () => unknown) {
  const latestRefresh = useRef(refresh);
  useEffect(() => {
    latestRefresh.current = refresh;
  });
  const nextChange = events
    ?.filter((event) => event.phase === "scheduled" || event.phase === "running")
    .map((event) => new Date(turningPoint(event)).getTime())
    .sort((a, b) => a - b)[0];
  useEffect(() => {
    if (nextChange === undefined) return;
    const wait = nextChange - Date.now() + 1500;
    // Longer waits are covered by the periodic refresh (and overflow a timer).
    if (wait > 24 * 3600 * 1000) return;
    const timer = window.setTimeout(() => void latestRefresh.current(), Math.max(wait, 1000));
    return () => window.clearTimeout(timer);
  }, [nextChange]);

  const [, setTick] = useState(0);
  useEffect(() => {
    const timer = window.setInterval(() => setTick((tick) => tick + 1), 30_000);
    return () => window.clearInterval(timer);
  }, []);
}

/**
 * The events of a team: the ones it hosts, takes part in, or is invited to. `isMember` is
 * false for an administrator looking at a team they do not belong to.
 */
export function EventsSection({ team, isMember }: { team: Team; isMember: boolean }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const errorText = useErrorText();
  const [creating, setCreating] = useState(false);
  const [showPast, setShowPast] = useState(false);
  const query = useQuery({ queryKey: ["team-events", team.id], queryFn: () => api.teamEvents(team.id), refetchInterval: 30_000 });
  const events = query.data?.events;
  const reload: Reload = () =>
    Promise.all([queryClient.invalidateQueries({ queryKey: ["team-events", team.id] }), queryClient.invalidateQueries({ queryKey: ["me"] })]);

  useEventClock(events, () => queryClient.invalidateQueries({ queryKey: ["team-events", team.id] }));

  const invitations = events?.filter((event) => event.relation === "invited") ?? [];
  const current = events?.filter((event) => event.relation !== "invited" && (event.phase === "scheduled" || event.phase === "running")) ?? [];
  const past = events?.filter((event) => event.phase === "ended" || event.phase === "cancelled") ?? [];
  const canCreate = query.data?.permissions.create ?? false;

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t("events.title")}</CardTitle>
        <CardDescription>{isMember ? t("events.description") : t("events.descriptionOutside")}</CardDescription>
        {canCreate && (
          <CardAction>
            <Button variant="outline" onClick={() => setCreating(true)}>
              <CalendarPlusIcon />
              {t("events.create.open")}
            </Button>
          </CardAction>
        )}
      </CardHeader>
      <CardContent className="space-y-4">
        {query.isPending && <p className="text-sm text-muted-foreground">{t("common.loading")}</p>}
        {query.isError && (
          <Alert variant="destructive">
            <AlertDescription>{errorText(query.error)}</AlertDescription>
          </Alert>
        )}
        {events && (
          <>
            {invitations.length > 0 && (
              <ul className="space-y-2" aria-label={t("events.invitation.title")}>
                {invitations.map((event) => (
                  <InvitationItem key={event.id} team={team} event={event} reload={reload} />
                ))}
              </ul>
            )}
            {current.length > 0 ? (
              <ul className="divide-y">
                {current.map((event) => (
                  <EventListItem key={event.id} event={event} to={`/teams/${team.id}/events/${event.id}`} isMember={isMember} />
                ))}
              </ul>
            ) : (
              invitations.length === 0 && (
                <p className="text-sm text-muted-foreground">
                  {t("events.none")} {canCreate ? t("events.noneLeader") : t("events.noneMember")}
                </p>
              )
            )}
            {past.length > 0 && (
              <div className="border-t pt-3">
                <button
                  type="button"
                  className="flex items-center gap-1 text-sm font-medium text-muted-foreground hover:text-foreground"
                  aria-expanded={showPast}
                  onClick={() => setShowPast(!showPast)}
                >
                  {showPast ? <ChevronDownIcon className="size-4" /> : <ChevronRightIcon className="size-4" />}
                  {t("events.past", { count: past.length })}
                </button>
                {showPast && (
                  <ul className="mt-1 divide-y">
                    {past.map((event) => (
                      <EventListItem key={event.id} event={event} to={`/teams/${team.id}/events/${event.id}`} isMember={isMember} />
                    ))}
                  </ul>
                )}
              </div>
            )}
          </>
        )}
      </CardContent>
      <CreateEventDialog
        open={creating}
        onOpenChange={setCreating}
        description={t("events.create.description", { team: team.name })}
        create={({ name, starts_at, ends_at, channel_name, channel_date }) => api.createEvent(team.id, { name, starts_at, ends_at, channel_name, channel_date })}
        createdText={t("events.create.created")}
        reload={reload}
        pageOf={(eventId) => `/teams/${team.id}/events/${eventId}`}
      />
    </Card>
  );
}
