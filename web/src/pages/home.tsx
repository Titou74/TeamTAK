import { useQueryClient } from "@tanstack/react-query";
import { CalendarClockIcon, ChevronRightIcon, CircleCheckIcon, EyeIcon, KeyRoundIcon, MailOpenIcon, PlusIcon, TriangleAlertIcon, UsersIcon } from "lucide-react";
import { useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router-dom";
import { toast } from "sonner";

import { EventDeadline, EventProgress } from "@/components/event-timing";
import { organizerText, useEventClock } from "@/components/events-section";
import { ModePicker } from "@/components/mode-picker";
import { useAlertText } from "@/components/monitoring/shared";
import { TeamMark } from "@/components/team-mark";
import { Button, buttonVariants } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { WaitingItem, WaitingList } from "@/components/waiting-list";
import { api } from "@/lib/api";
import { formatDate, formatDateTimeRange, formatList, formatRelative } from "@/lib/format";
import { useNotifyError, useOverview, usePublicConfig } from "@/lib/hooks";
import type { OwnEvent, Todo } from "@/lib/todo";
import type { EventTeam, Me, MyInvitation, TeamDetail, TeamEvent, TeamMode } from "@/lib/types";
import { cn } from "@/lib/utils";

/**
 * Asks for a team, which waits for an administrator; or, when team approval is off, creates
 * it at once (`approval` false): nothing then goes to an administrator, so no message either.
 */
function RequestTeamDialog({ open, onOpenChange, approval }: { open: boolean; onOpenChange: (open: boolean) => void; approval: boolean }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const notifyError = useNotifyError();
  const [name, setName] = useState("");
  const [mode, setMode] = useState<TeamMode>("shared");
  const [message, setMessage] = useState("");
  const [pending, setPending] = useState(false);

  async function submit(event: FormEvent) {
    event.preventDefault();
    setPending(true);
    try {
      const team = await api.requestTeam(name, mode, approval ? message : "");
      await queryClient.invalidateQueries({ queryKey: ["me"] });
      // What the server did, whatever the page believed when it opened.
      toast.success(team.status === "active" ? t("home.create.created", { team: team.name }) : t("home.request.sent"));
      onOpenChange(false);
      setName("");
      setMessage("");
      navigate(`/teams/${team.id}`);
    } catch (e) {
      notifyError(e);
    } finally {
      setPending(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-2xl" closeLabel={t("common.close")}>
        <form onSubmit={(e) => void submit(e)} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>{approval ? t("home.request.title") : t("home.create.title")}</DialogTitle>
            <DialogDescription>{approval ? t("home.request.description") : t("home.create.description")}</DialogDescription>
          </DialogHeader>
          <div className="space-y-2">
            <Label htmlFor="team-name">{t("home.request.name")}</Label>
            <Input id="team-name" required minLength={2} maxLength={60} value={name} onChange={(e) => setName(e.target.value)} autoFocus />
            <p className="text-xs text-muted-foreground">{t("home.request.nameHelp")}</p>
          </div>
          <div className="space-y-2">
            <Label>{t("mode.label")}</Label>
            <ModePicker value={mode} onChange={setMode} />
            <p className="text-xs text-muted-foreground">{t("home.request.modeHelp")}</p>
          </div>
          {approval && (
            <div className="space-y-2">
              <Label htmlFor="team-message">
                {t("home.request.message")} <span className="font-normal text-muted-foreground">({t("common.optional")})</span>
              </Label>
              <Textarea id="team-message" maxLength={500} rows={3} value={message} onChange={(e) => setMessage(e.target.value)} />
            </div>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" disabled={pending || name.trim().length < 2}>
              {pending ? t("common.working") : approval ? t("home.request.submit") : t("home.create.submit")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** An invitation to a team is answered on the spot: there is nothing more to read about it. */
function TeamInvitation({ invitation }: { invitation: MyInvitation }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const notifyError = useNotifyError();
  const [pending, setPending] = useState(false);

  async function answer(accept: boolean) {
    setPending(true);
    try {
      const result = await api.answerInvitation(invitation.id, accept);
      await queryClient.invalidateQueries({ queryKey: ["me"] });
      if (result.accepted) {
        toast.success(t("home.invitations.joined", { team: invitation.team_name }));
        navigate(`/teams/${result.team_id}`);
      }
    } catch (e) {
      notifyError(e);
    } finally {
      setPending(false);
    }
  }

  return (
    <WaitingItem icon={MailOpenIcon} tone="call" title={t("home.todo.teamInvitation", { team: invitation.team_name })} text={t("home.todo.invitedBy", { inviter: invitation.invited_by })}>
      <Button disabled={pending} onClick={() => void answer(true)}>
        {t("home.invitations.accept")}
      </Button>
      <Button variant="outline" disabled={pending} onClick={() => void answer(false)}>
        {t("home.invitations.decline")}
      </Button>
    </WaitingItem>
  );
}

function GoTo({ to, children }: { to: string; children: ReactNode }) {
  return (
    <Link to={to} className={cn(buttonVariants({ variant: "outline" }), "sm:min-w-32")}>
      {children}
    </Link>
  );
}

/** One line of "To do": what waits, and the way to the page where it is dealt with. */
function TodoItem({ todo }: { todo: Todo }) {
  const { t } = useTranslation();
  const alertText = useAlertText();
  switch (todo.kind) {
    case "alert":
      return (
        <WaitingItem
          icon={TriangleAlertIcon}
          tone={todo.alert.severity === "critical" ? "alarm" : "call"}
          title={alertText(todo.alert)}
          text={`${t(`alerts.severity.${todo.alert.severity}`)}, ${t("alerts.since", { when: formatRelative(todo.alert.raised_at) })}`}
        >
          <GoTo to="/monitoring">{t("home.todo.seeAlert")}</GoTo>
        </WaitingItem>
      );
    case "teamInvitation":
      return <TeamInvitation invitation={todo.invitation} />;
    case "eventInvitation":
      return (
        <WaitingItem
          icon={CalendarClockIcon}
          tone="call"
          title={t("home.todo.eventInvitation", { host: todo.event.host_team_name ?? "", team: todo.team.name })}
          text={`${todo.event.name}, ${formatDateTimeRange(todo.event.starts_at, todo.event.ends_at)}`}
        >
          <GoTo to={`/teams/${todo.team.id}/events/${todo.event.id}`}>{t("home.todo.answer")}</GoTo>
        </WaitingItem>
      );
    case "teamRequest":
      return (
        <WaitingItem
          icon={UsersIcon}
          tone="call"
          title={t("home.todo.teamRequest", { team: todo.team.name })}
          text={t("admin.requests.by", { requester: todo.team.requester_name || todo.team.requester_email, date: formatDate(todo.team.created_at) })}
        >
          <GoTo to="/admin">{t("home.todo.review")}</GoTo>
        </WaitingItem>
      );
    case "ownAccess":
    case "sharedAccess":
      return (
        <WaitingItem icon={KeyRoundIcon} tone="call" title={t(`home.todo.${todo.kind}`, { team: todo.team.name })} text={t(`home.todo.${todo.kind}Text`)}>
          <GoTo to={`/teams/${todo.team.id}`}>{t("team.access.create")}</GoTo>
        </WaitingItem>
      );
    case "memberAccess":
      return (
        <WaitingItem
          icon={KeyRoundIcon}
          tone="call"
          title={t("home.todo.memberAccess", { count: todo.members.length, name: todo.members[0], team: todo.team.name })}
          text={todo.members.length === 1 ? t("home.todo.memberAccessText", { team: todo.team.name }) : formatList(todo.members)}
        >
          <GoTo to={`/teams/${todo.team.id}`}>{t("home.todo.createAccess", { count: todo.members.length })}</GoTo>
        </WaitingItem>
      );
  }
}

/** Beyond this many, the rest unfolds: the events and the teams stay within reach. */
const SHOWN = 6;

function TodoSection({ todos, loading }: { todos: Todo[]; loading: boolean }) {
  const { t } = useTranslation();
  const [all, setAll] = useState(false);
  const shown = all ? todos : todos.slice(0, SHOWN);
  return (
    <section className="space-y-3" aria-labelledby="todo-title">
      <h1 id="todo-title" className="text-[1.75rem] leading-tight font-extrabold tracking-tight sm:text-[2.125rem]">
        {t("home.todo.title")}
        {todos.length > 0 && <span className="ml-3 font-semibold text-muted-foreground tabular-nums">{todos.length}</span>}
      </h1>
      {todos.length === 0 ? (
        <p className="flex items-center gap-2 text-base text-muted-foreground">
          {loading ? (
            t("common.loading")
          ) : (
            <>
              <CircleCheckIcon aria-hidden className="size-5 text-success" />
              {t("home.todo.none")}
            </>
          )}
        </p>
      ) : (
        <>
          <WaitingList label={t("home.todo.title")}>
            {shown.map((todo, index) => (
              <TodoItem key={index} todo={todo} />
            ))}
          </WaitingList>
          {todos.length > SHOWN && (
            <Button variant="ghost" size="sm" aria-expanded={all} onClick={() => setAll(!all)}>
              {all ? t("home.todo.less") : t("home.todo.more", { count: todos.length - SHOWN })}
            </Button>
          )}
        </>
      )}
    </section>
  );
}

function GroupLine({ name, teams }: { name: ReactNode; teams: EventTeam[] }) {
  const { t } = useTranslation();
  return (
    <div className="flex flex-col gap-x-4 gap-y-1.5 border-t py-2.5 first:border-0 sm:flex-row">
      <dt className="shrink-0 font-bold wrap-anywhere sm:w-36">{name}</dt>
      <dd className="flex min-w-0 flex-wrap gap-x-5 gap-y-1.5">
        {teams.length === 0 && <span className="text-muted-foreground">{t("home.now.emptyGroup")}</span>}
        {teams.map((team) => (
          <span key={team.name} className="flex min-w-0 items-center gap-2 font-medium">
            <TeamMark name={team.name} className="size-6" />
            <span className="min-w-0 wrap-anywhere">{team.name}</span>
          </span>
        ))}
      </dd>
    </div>
  );
}

/** The teams of an event the viewer runs, group by group. */
function Composition({ event }: { event: TeamEvent }) {
  const { t } = useTranslation();
  const taking = event.teams.filter((team) => team.status === "host" || team.status === "accepted");
  const first = event.groups[0]?.id;
  const observers = taking.filter((team) => team.placement?.role === "observer");
  // A team nobody placed is in the first group.
  const inGroup = (id: string) => taking.filter((team) => team.placement?.role !== "observer" && (team.placement?.group_id ?? first) === id);
  return (
    <dl className="text-sm">
      {event.groups.map((group) => (
        <GroupLine key={group.id} name={group.name} teams={inGroup(group.id)} />
      ))}
      {observers.length > 0 && (
        <GroupLine
          name={
            <span className="flex items-center gap-1.5 text-observer">
              <EyeIcon aria-hidden className="size-4" />
              {t("events.groups.option.observers")}
            </span>
          }
          teams={observers}
        />
      )}
    </dl>
  );
}

function EventNow({ team, event }: OwnEvent) {
  const { t } = useTranslation();
  const observes = event.placement?.role === "observer";
  const group = event.groups.find((known) => known.id === event.placement?.group_id) ?? event.groups[0];
  return (
    <article className="space-y-3 rounded-lg bg-card px-4 py-4 sm:px-5">
      <header className="flex flex-wrap items-start justify-between gap-x-5 gap-y-1.5">
        <div className="min-w-0">
          <h3 className="text-xl leading-tight font-extrabold tracking-tight wrap-anywhere">{event.name}</h3>
          <p className="text-sm text-muted-foreground">{organizerText(t, event, true)}</p>
        </div>
        <EventDeadline event={event} />
      </header>
      <EventProgress event={event} />
      {event.permissions.composition ? (
        <Composition event={event} />
      ) : (
        <p className="flex gap-2 border-t pt-3 text-sm">
          {observes ? <EyeIcon aria-hidden className="mt-0.5 size-4.5 shrink-0 text-observer" /> : <TeamMark name={team.name} className="size-6" />}
          <span>
            {observes ? t("home.now.observes", { team: team.name }) : <Trans i18nKey="home.now.group" values={{ team: team.name, group: group?.name ?? "" }} components={{ b: <strong className="font-bold" /> }} />}
          </span>
        </p>
      )}
      <Link to={`/teams/${team.id}/events/${event.id}`} className="inline-flex items-center gap-1 rounded-sm text-sm font-semibold text-primary hover:underline">
        {t("events.list.details")}
        <ChevronRightIcon aria-hidden className="size-4" />
      </Link>
    </article>
  );
}

function TeamsSection({ me, details }: { me: Me; details: TeamDetail[] }) {
  const { t } = useTranslation();
  const [requestOpen, setRequestOpen] = useState(false);
  // Approval is assumed until the configuration says otherwise.
  const approval = usePublicConfig().data?.team_approval ?? true;
  return (
    <section className="space-y-3" aria-labelledby="teams-title">
      <div className="flex min-h-9 flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <h2 id="teams-title" className="text-xl font-extrabold tracking-tight">
          {t("home.title")}
        </h2>
        <Button variant="outline" onClick={() => setRequestOpen(true)}>
          <PlusIcon />
          {approval ? t("home.request.open") : t("home.create.open")}
        </Button>
      </div>
      {me.teams.length === 0 ? (
        <div className="space-y-2 text-sm">
          <p className="font-bold">{t("home.empty.title")}</p>
          <p className="text-muted-foreground">{t("home.empty.description")}</p>
          <ul className="list-disc space-y-1 pl-5 text-muted-foreground">
            <li>{t("home.empty.invited")}</li>
            <li>{approval ? t("home.empty.request") : t("home.empty.create")}</li>
          </ul>
        </div>
      ) : (
        <ul className="divide-y border-y">
          {me.teams.map((team) => {
            const members = details.find((detail) => detail.team.id === team.id)?.members.length;
            return (
              <li key={team.id}>
                <Link to={`/teams/${team.id}`} className="-mx-2 flex items-center gap-3 rounded-md px-2 py-3 outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring">
                  <TeamMark name={team.name} className="size-8" />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-base font-bold">{team.name}</span>
                    <span className="block text-sm text-muted-foreground">
                      {team.status === "active" ? (members === undefined ? t(`mode.${team.mode}.name`) : t("home.members", { count: members })) : t(`status.${team.status}`)}
                    </span>
                  </span>
                  <span className="text-sm text-muted-foreground max-sm:sr-only">{t(`role.${team.role}`)}</span>
                  <ChevronRightIcon aria-hidden className="size-4.5 shrink-0" />
                </Link>
              </li>
            );
          })}
        </ul>
      )}
      <p className="text-xs text-muted-foreground">{t("home.description")}</p>
      <RequestTeamDialog open={requestOpen} onOpenChange={setRequestOpen} approval={approval} />
    </section>
  );
}

/** Home: what waits for the person, the events of their teams, and their teams. */
export function HomePage({ me }: { me: Me }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { todos, events, eventLists, details, loading } = useOverview(me);
  useEventClock(
    eventLists.flatMap((list) => list.events),
    () => queryClient.invalidateQueries({ queryKey: ["team-events"] }),
  );
  const known = details.flatMap((query) => (query.data ? [query.data] : []));
  return (
    <div className="space-y-9">
      <TodoSection todos={todos} loading={loading} />
      <div className={cn("grid gap-x-10 gap-y-9", events.events.length > 0 && "xl:grid-cols-[1.25fr_1fr]")}>
        {events.events.length > 0 && (
          <section className="space-y-3" aria-labelledby="now-title">
            <h2 id="now-title" className="flex min-h-9 items-center text-xl font-extrabold tracking-tight">
              {t(`home.now.${events.phase}`)}
            </h2>
            {events.events.map((own) => (
              <EventNow key={own.event.id} {...own} />
            ))}
          </section>
        )}
        <TeamsSection me={me} details={known} />
      </div>
    </div>
  );
}
