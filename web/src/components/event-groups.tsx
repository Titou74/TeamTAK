// The groups of an event and who stands where: the panel of its organisers, what a
// participating team is shown of it, and the limits of an observer, said wherever one is chosen.
import { useQuery } from "@tanstack/react-query";
import { ChevronDownIcon, ChevronRightIcon, PencilIcon, PlusIcon, Trash2Icon } from "lucide-react";
import { useId, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { ConfirmDialog } from "@/components/confirm-dialog";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { ApiError, type EventGroupsApi, type Synced } from "@/lib/api";
import { useErrorText, useNotifyError } from "@/lib/hooks";
import { isChannelPart, MAX_GROUP_PART_LEN, slugify, typedChannelPart } from "@/lib/names";
import type { CompositionTeam, EventComposition, EventGroup, EventStream, PlacedAccess, Placement, TeamChannel, TeamEvent } from "@/lib/types";

/** The look of a `<select>`, the one of the fields around it. */
export const selectClass =
  "h-8 w-full rounded-lg border border-input bg-transparent px-2 text-sm outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 disabled:opacity-50";

/** Value of the choice "among the observers" in a list of groups. */
export const OBSERVER = "observer";
/** Value of the choice "with its team" for a single access. */
const WITH_TEAM = "team";

/** The placement a choice in a list stands for: a group's identifier, or the observers. */
export function placementOf(choice: string): Placement {
  return choice === OBSERVER ? { role: "observer", group_id: null } : { role: "player", group_id: choice };
}

function choiceOf(placement: Placement | null): string {
  if (!placement) return WITH_TEAM;
  return placement.role === "observer" ? OBSERVER : placement.group_id;
}

/** The API's code when `error` is one the form can show next to the field it is about. */
function codeAmong<Code extends string>(error: unknown, codes: readonly Code[]): Code | null {
  const code = error instanceof ApiError ? error.code : null;
  return codes.find((known) => known === code) ?? null;
}

/**
 * What an observer is and what it is not, said wherever one is chosen and wherever a team
 * sees that it, or one of its accesses, observes: one sentence, the rest on request. The
 * server hides an observer from the event's groups, never from its own team: that is the
 * person's choice on the device, and the text says how.
 */
export function ObserverLimits({ className = "" }: { className?: string }) {
  const { t } = useTranslation();
  const [more, setMore] = useState(false);
  const id = useId();
  return (
    <div className={`text-xs text-muted-foreground ${className}`}>
      <p>
        {t("events.observer.summary")}{" "}
        <button
          type="button"
          className="font-medium text-foreground underline underline-offset-2"
          aria-expanded={more}
          aria-controls={id}
          onClick={() => setMore(!more)}
        >
          {more ? t("events.observer.less") : t("events.observer.more")}
        </button>
      </p>
      {more && (
        <ul id={id} className="mt-1.5 list-disc space-y-1 pl-4">
          <li>{t("events.observer.limits.seen")}</li>
          <li>{t("events.observer.limits.team")}</li>
          <li>{t("events.observer.limits.sends")}</li>
          <li>{t("events.observer.limits.lastPosition")}</li>
          <li>{t("events.observer.limits.mesh")}</li>
          <li>{t("events.observer.limits.api")}</li>
          <li>{t("events.observer.limits.files")}</li>
        </ul>
      )}
    </div>
  );
}

/**
 * The channel of a team as the video, maps and files sections name it: its own, the channel of
 * the group it plays in, or every channel of the event for a team that observes.
 */
export function TeamChannelName({ channel }: { channel: Pick<TeamChannel, "group" | "groups" | "observes"> }) {
  const { t } = useTranslation();
  if (!channel.observes) return <span className="font-mono text-xs wrap-anywhere text-muted-foreground">{channel.group}</span>;
  return (
    <span className="text-xs text-muted-foreground">
      {t("events.channels.observes")} <span className="font-mono wrap-anywhere">{channel.groups.join(", ")}</span>
    </span>
  );
}

/**
 * The channel a form proposes: what comes before and after is fixed and shown as it will be,
 * the name part between can be changed. `value` is always what the server takes or refuses
 * as it is: nothing is folded after the organiser has read it.
 */
export function ChannelField({
  id,
  before,
  after,
  value,
  onChange,
  onLeave,
  maxLength,
  invalid,
  help,
  error,
}: {
  id: string;
  before: string;
  after?: string;
  value: string;
  onChange: (part: string) => void;
  /** The field is left: the part as it will be sent. */
  onLeave: (part: string) => void;
  maxLength: number;
  /** Why the part cannot be sent as it is, when it cannot. */
  invalid: string | null;
  help: ReactNode;
  /** The server's refusal of this channel. */
  error: string | null;
}) {
  const { t } = useTranslation();
  return (
    <div className="space-y-1.5">
      <Label htmlFor={id}>{t("events.channelField.label")}</Label>
      <div className="flex flex-wrap items-center gap-x-1 gap-y-1.5 font-mono text-sm">
        <span className="wrap-anywhere text-muted-foreground">{before}</span>
        <Input
          id={id}
          className="flex-1 font-mono"
          // Wide enough for the longest part: what is sent is read whole, on a phone too.
          style={{ minWidth: `calc(${maxLength}ch + 1.5rem)` }}
          value={value}
          onChange={(e) => onChange(typedChannelPart(e.target.value, maxLength))}
          onBlur={() => onLeave(slugify(value, maxLength))}
          aria-invalid={invalid !== null || error !== null}
          aria-describedby={`${id}-help`}
          autoCapitalize="none"
          autoComplete="off"
          autoCorrect="off"
          spellCheck={false}
        />
        {after && <span className="text-muted-foreground">{after}</span>}
      </div>
      <p id={`${id}-help`} className="text-xs text-muted-foreground">
        {help}
      </p>
      {invalid && <p className="text-sm text-destructive">{invalid}</p>}
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}

/** A group by its identifier, among those the viewer was given. */
function groupOf(groups: EventGroup[], placement: Placement | null): EventGroup | undefined {
  return placement?.role === "player" ? groups.find((group) => group.id === placement.group_id) : undefined;
}

/**
 * Where the team an event is looked at from stands in it: its group and that group's channel,
 * or every channel for a team that observes, and the accesses of the team placed apart from
 * it. In the administration area, where there is no such team, the channel of an event that
 * has a single group.
 */
export function EventStanding({ event, isMember }: { event: TeamEvent; isMember: boolean }) {
  const { t } = useTranslation();
  const own = groupOf(event.groups, event.placement);
  const shown = own ?? (event.placement === null && event.groups.length === 1 ? event.groups[0] : undefined);
  const observes = event.placement?.role === "observer";
  const apart = event.access_placements;
  if (!shown && !observes && apart.length === 0) return null;
  return (
    <div className="space-y-1.5 text-xs text-muted-foreground">
      {shown && (
        <p>
          {/* The first group starts with the event's name: saying it twice tells nothing. */}
          {own && own.name !== event.name && (
            <>
              {t("events.standing.group")} <span className="font-medium text-foreground">{own.name}</span>
              {" · "}
            </>
          )}
          {t("events.channel")} <span className="font-mono wrap-anywhere text-foreground">{shown.channel}</span>
        </p>
      )}
      {observes && <p>{isMember ? t("events.standing.observesOwn") : t("events.standing.observes")}</p>}
      {apart.length > 0 && (
        <div>
          <p>{t("events.standing.accesses")}</p>
          <ul className="mt-1 space-y-1 border-l pl-3">
            {apart.map((access) => {
              const group = groupOf(event.groups, access.placement);
              return (
                <li key={access.id}>
                  <AccessName access={access} />
                  {" — "}
                  {group ? (
                    <>
                      {t("events.standing.accessGroup", { group: group.name })}{" "}
                      <span className="font-mono wrap-anywhere text-foreground">{group.channel}</span>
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
      {(observes || apart.some((access) => access.placement?.role === "observer")) && <ObserverLimits />}
    </div>
  );
}

/** An access as people recognise it: who it is for, then its TAK username. */
function AccessName({ access }: { access: PlacedAccess }) {
  // A member who gave no display name: the username is all there is.
  if (!access.name) return <span className="font-mono text-foreground">{access.username}</span>;
  return (
    <>
      <span className="font-medium text-foreground">{access.name}</span> <span className="font-mono">{access.username}</span>
    </>
  );
}

/** Where a team or an access stands, to choose in a list or, for who may not change it, to read. */
function PlacementChoice({
  label,
  value,
  groups,
  withTeam,
  editable,
  disabled,
  onChange,
}: {
  label: string;
  value: string;
  groups: EventGroup[];
  /** A single access can also follow its team. */
  withTeam: boolean;
  editable: boolean;
  disabled: boolean;
  onChange: (choice: string) => void;
}) {
  const { t } = useTranslation();
  const observers = withTeam ? t("events.groups.option.observer") : t("events.groups.option.observers");
  if (!editable) {
    const text = value === WITH_TEAM ? t("events.groups.option.withTeam") : value === OBSERVER ? observers : groups.find((g) => g.id === value)?.name;
    return <span className="text-sm text-muted-foreground">{text}</span>;
  }
  return (
    <select aria-label={label} value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)} className={`${selectClass} sm:w-56`}>
      {withTeam && <option value={WITH_TEAM}>{t("events.groups.option.withTeam")}</option>}
      {groups.map((group) => (
        <option key={group.id} value={group.id}>
          {group.name}
        </option>
      ))}
      <option value={OBSERVER}>{observers}</option>
    </select>
  );
}

/** Adds a group: its name, and the channel proposed for it, which is set for good. */
function AddGroupDialog({
  event,
  groupsApi,
  onClose,
  refresh,
}: {
  event: TeamEvent;
  groupsApi: EventGroupsApi;
  onClose: () => void;
  refresh: () => Promise<unknown>;
}) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const errorText = useErrorText();
  const [name, setName] = useState("");
  // `null`: the channel follows the name, until its organiser writes their own.
  const [typed, setTyped] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [refused, setRefused] = useState<{ field: "name" | "channel"; error: unknown } | null>(null);
  const part = typed ?? slugify(name, MAX_GROUP_PART_LEN);
  // While it is typed in, the field may end with a dash that waits for a letter: it is not sent.
  const sent = slugify(part, MAX_GROUP_PART_LEN);
  const partValid = isChannelPart(sent, 1, MAX_GROUP_PART_LEN);
  const valid = name.trim().length >= 1 && partValid;

  async function submit(submitted: FormEvent) {
    submitted.preventDefault();
    setPending(true);
    setRefused(null);
    try {
      const added = await groupsApi.addGroup({ name, channel_name: sent });
      await refresh();
      if (added.synced) toast.success(t("events.groups.add.done", { group: added.name }));
      else toast.warning(t("events.pendingSync"));
      onClose();
    } catch (e) {
      if (codeAmong(e, ["group_name_taken", "invalid_group_name"])) setRefused({ field: "name", error: e });
      else if (codeAmong(e, ["channel_name_taken", "invalid_channel_name"])) setRefused({ field: "channel", error: e });
      else notifyError(e);
    } finally {
      setPending(false);
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-xl" closeLabel={t("common.close")}>
        <form onSubmit={(e) => void submit(e)} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>{t("events.groups.add.title", { event: event.name })}</DialogTitle>
            <DialogDescription>{t("events.groups.add.description")}</DialogDescription>
          </DialogHeader>
          <div className="space-y-1.5">
            <Label htmlFor="group-name">{t("events.groups.name")}</Label>
            <Input
              id="group-name"
              required
              maxLength={40}
              value={name}
              onChange={(e) => {
                setName(e.target.value);
                setRefused(null);
              }}
              aria-invalid={refused?.field === "name"}
              autoFocus
            />
            <p className="text-xs text-muted-foreground">{t("events.groups.add.nameHelp")}</p>
            {refused?.field === "name" && (
              <p role="alert" className="text-sm text-destructive">
                {errorText(refused.error)}
              </p>
            )}
          </div>
          <ChannelField
            id="group-channel"
            before={`${event.group_name}-`}
            value={part}
            onChange={(next) => {
              setTyped(next);
              setRefused(null);
            }}
            // Left empty, the field proposes again.
            onLeave={(next) => setTyped(next === "" ? null : next)}
            maxLength={MAX_GROUP_PART_LEN}
            invalid={!partValid && (name.trim() !== "" || typed !== null) ? t("events.groups.add.channelInvalid") : null}
            help={t("events.groups.add.channelHelp")}
            error={refused?.field === "channel" ? errorText(refused.error) : null}
          />
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" disabled={pending || !valid}>
              {pending ? t("common.working") : t("events.groups.add.submit")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** Renames a group: the name shown, never its channel. */
function RenameGroupDialog({
  group,
  groupsApi,
  onClose,
  refresh,
}: {
  group: EventGroup;
  groupsApi: EventGroupsApi;
  onClose: () => void;
  refresh: () => Promise<unknown>;
}) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const errorText = useErrorText();
  const [name, setName] = useState(group.name);
  const [pending, setPending] = useState(false);
  const [refused, setRefused] = useState<unknown>(null);

  async function submit(submitted: FormEvent) {
    submitted.preventDefault();
    setPending(true);
    setRefused(null);
    try {
      const renamed = await groupsApi.renameGroup(group.id, name);
      await refresh();
      if (renamed.synced) toast.success(t("events.groups.rename.done"));
      else toast.warning(t("events.pendingSync"));
      onClose();
    } catch (e) {
      if (codeAmong(e, ["group_name_taken", "invalid_group_name"])) setRefused(e);
      else notifyError(e);
    } finally {
      setPending(false);
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-xl" closeLabel={t("common.close")}>
        <form onSubmit={(e) => void submit(e)} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>{t("events.groups.rename.title", { group: group.name })}</DialogTitle>
            <DialogDescription>{t("events.groups.rename.description")}</DialogDescription>
          </DialogHeader>
          <div className="space-y-1.5">
            <Label htmlFor="group-rename">{t("events.groups.name")}</Label>
            <Input
              id="group-rename"
              required
              maxLength={40}
              value={name}
              onChange={(e) => {
                setName(e.target.value);
                setRefused(null);
              }}
              aria-invalid={refused !== null}
              autoFocus
            />
            {refused !== null && (
              <p role="alert" className="text-sm text-destructive">
                {errorText(refused)}
              </p>
            )}
          </div>
          <div className="space-y-1">
            <p className="text-sm font-medium">{t("events.groups.rename.channel")}</p>
            <p className="font-mono text-sm wrap-anywhere text-muted-foreground">{group.channel}</p>
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" disabled={pending || name.trim().length < 1 || name.trim() === group.name}>
              {pending ? t("common.working") : t("events.groups.rename.submit")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** Runs a change of the composition and says how it went. */
type Change = (action: () => Promise<Synced>, done: string) => Promise<void>;

/** A team of the event: where it stands, and under it its accesses, each placed with it or apart. */
function TeamPlacements({
  team,
  groups,
  editable,
  busy,
  groupsApi,
  change,
}: {
  team: CompositionTeam;
  groups: EventGroup[];
  editable: boolean;
  busy: boolean;
  groupsApi: EventGroupsApi;
  change: Change;
}) {
  const { t } = useTranslation();
  const apart = team.accesses.filter((access) => access.placement !== null).length;
  // A long list stays folded until someone looks for an access in it.
  const [listed, setListed] = useState(() => team.accesses.length <= 6 || apart > 0);
  const nameOf = (choice: string) => groups.find((group) => group.id === choice)?.name ?? "";

  function placeTeam(choice: string) {
    const done =
      choice === OBSERVER
        ? t("events.groups.placed.teamObserver", { team: team.name })
        : t("events.groups.placed.teamGroup", { team: team.name, group: nameOf(choice) });
    void change(() => groupsApi.placeTeam(team.team_id, placementOf(choice)), done);
  }

  function placeAccess(access: PlacedAccess, choice: string) {
    const said = access.name || access.username;
    const done =
      choice === WITH_TEAM
        ? t("events.groups.placed.accessTeam", { access: said })
        : choice === OBSERVER
          ? t("events.groups.placed.accessObserver", { access: said })
          : t("events.groups.placed.accessGroup", { access: said, group: nameOf(choice) });
    void change(() => groupsApi.placeAccess(access.id, choice === WITH_TEAM ? null : placementOf(choice)), done);
  }

  return (
    <li className="space-y-2 py-2.5 first:pt-0 last:pb-0">
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5">
        <p className="text-sm">
          <span className="font-medium">{team.name}</span> <span className="text-xs text-muted-foreground">{t(`events.teamStatus.${team.status}`)}</span>
        </p>
        <PlacementChoice
          label={t("events.groups.placeTeam", { team: team.name })}
          value={choiceOf(team.placement) === WITH_TEAM ? (groups[0]?.id ?? "") : choiceOf(team.placement)}
          groups={groups}
          withTeam={false}
          editable={editable}
          disabled={busy}
          onChange={placeTeam}
        />
      </div>
      {team.accesses.length > 0 && (
        <div className="border-l pl-3">
          <button
            type="button"
            className="flex items-center gap-1 text-xs font-medium text-muted-foreground hover:text-foreground"
            aria-expanded={listed}
            onClick={() => setListed(!listed)}
          >
            {listed ? <ChevronDownIcon className="size-3.5" /> : <ChevronRightIcon className="size-3.5" />}
            {t("events.groups.accesses", { count: team.accesses.length })}
            {apart > 0 && <span className="font-normal">{t("events.groups.apart", { count: apart })}</span>}
          </button>
          {listed && (
            <ul className="mt-1.5 space-y-1.5">
              {team.accesses.map((access) => (
                <li key={access.id} className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
                  <p className="min-w-0 text-xs break-words text-muted-foreground">
                    <AccessName access={access} />{" "}
                    <Badge variant="outline" className="align-middle font-normal text-muted-foreground">
                      {access.kind === "external" ? t("events.groups.kind.external") : t("events.groups.kind.individual")}
                    </Badge>
                  </p>
                  <PlacementChoice
                    label={t("events.groups.placeAccess", { access: access.name || access.username })}
                    value={choiceOf(access.placement)}
                    groups={groups}
                    withTeam
                    editable={editable}
                    disabled={busy}
                    onChange={(choice) => placeAccess(access, choice)}
                  />
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </li>
  );
}

/** The video streams declared for the event: where each is listed, and the choice to show it to every group. */
function EventStreams({
  streams,
  groups,
  editable,
  busy,
  groupsApi,
  change,
}: {
  streams: EventStream[];
  groups: EventGroup[];
  editable: boolean;
  busy: boolean;
  groupsApi: EventGroupsApi;
  change: Change;
}) {
  const { t } = useTranslation();
  const listedTo = (stream: EventStream) => {
    if (stream.team_observes) return t("events.groups.streams.teamObserves");
    if (stream.every_group) return t("events.groups.streams.everyGroup");
    return groups
      .filter((group) => stream.group_ids.includes(group.id))
      .map((group) => group.name)
      .join(", ");
  };
  return (
    <div className="space-y-2 border-t pt-3">
      <p className="text-sm font-medium">{t("events.groups.streams.title")}</p>
      <ul className="space-y-1.5">
        {streams.map((stream) => (
          <li key={stream.id} className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
            <p className="min-w-0 text-sm break-words">
              <span className="font-medium">{stream.label}</span>{" "}
              <span className="text-xs text-muted-foreground">
                {t("events.groups.streams.byTeam", { team: stream.team_name })} · {t("events.groups.streams.listedTo")} {listedTo(stream)}
              </span>
            </p>
            {editable && !stream.team_observes && (
              <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <input
                  type="checkbox"
                  className="size-4 accent-primary"
                  checked={stream.every_group}
                  disabled={busy}
                  aria-label={t("events.groups.streams.toggle", { stream: stream.label })}
                  onChange={(e) => {
                    const shown = e.target.checked;
                    const done = shown ? t("events.groups.streams.shown", { stream: stream.label }) : t("events.groups.streams.hidden", { stream: stream.label });
                    void change(() => groupsApi.showStream(stream.id, shown), done);
                  }}
                />
                {t("events.groups.streams.toggleLabel")}
              </label>
            )}
          </li>
        ))}
      </ul>
      <p className="text-xs text-muted-foreground">{t("events.groups.streams.help")}</p>
    </div>
  );
}

/** The composition once loaded: the groups, then each team and its accesses. */
function Composition({
  event,
  composition,
  groupsApi,
  refresh,
}: {
  event: TeamEvent;
  composition: EventComposition;
  groupsApi: EventGroupsApi;
  refresh: () => Promise<unknown>;
}) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const [adding, setAdding] = useState(false);
  const [renaming, setRenaming] = useState<EventGroup | null>(null);
  const [deleting, setDeleting] = useState<EventGroup | null>(null);
  const [busy, setBusy] = useState(false);
  const { groups, teams, streams, permissions } = composition;
  const editable = permissions.manage;

  const change: Change = async (action, done) => {
    setBusy(true);
    try {
      const result = await action();
      await refresh();
      if (result.synced) toast.success(done);
      else toast.warning(t("events.pendingSync"));
    } catch (e) {
      notifyError(e);
      await refresh();
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-4 rounded-lg border p-3">
      <p className="text-xs text-muted-foreground">{editable ? t("events.groups.intro") : t("events.groups.readOnly")}</p>
      <div className="space-y-2">
        <ul className="divide-y">
          {groups.map((group, index) => (
            <li key={group.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-2 first:pt-0 last:pb-0">
              <div className="min-w-0 flex-1 space-y-0.5">
                <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm font-medium">
                  {group.name}
                  {index === 0 && groups.length > 1 && (
                    <Badge variant="outline" className="font-normal text-muted-foreground">
                      {t("events.groups.first")}
                    </Badge>
                  )}
                </p>
                <p className="font-mono text-xs wrap-anywhere text-muted-foreground">{group.channel}</p>
              </div>
              {editable && (
                <div className="flex gap-1">
                  <Button variant="ghost" size="icon-sm" aria-label={t("events.groups.rename.action", { group: group.name })} title={t("events.groups.rename.action", { group: group.name })} onClick={() => setRenaming(group)}>
                    <PencilIcon />
                  </Button>
                  {group.deletable && (
                    <Button variant="ghost" size="icon-sm" aria-label={t("events.groups.delete.action", { group: group.name })} title={t("events.groups.delete.action", { group: group.name })} onClick={() => setDeleting(group)}>
                      <Trash2Icon />
                    </Button>
                  )}
                </div>
              )}
            </li>
          ))}
        </ul>
        {editable && (
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <Button variant="outline" size="sm" disabled={!permissions.add_group} onClick={() => setAdding(true)}>
              <PlusIcon />
              {t("events.groups.add.open")}
            </Button>
            {!permissions.add_group && <p className="text-xs text-muted-foreground">{t("errors.too_many_event_groups")}</p>}
          </div>
        )}
      </div>

      <div className="space-y-2 border-t pt-3">
        <p className="text-sm font-medium">{t("events.groups.teams")}</p>
        <ul className="divide-y">
          {teams.map((team) => (
            <TeamPlacements key={team.team_id} team={team} groups={groups} editable={editable} busy={busy} groupsApi={groupsApi} change={change} />
          ))}
        </ul>
        {editable && <p className="text-xs text-muted-foreground">{t("events.groups.placeHelp")}</p>}
      </div>
      {/* With a single group and nobody observing, a stream is listed to everyone already. */}
      {streams.length > 0 && (groups.length > 1 || streams.some((stream) => stream.every_group)) && (
        <EventStreams streams={streams} groups={groups} editable={editable} busy={busy} groupsApi={groupsApi} change={change} />
      )}
      <ObserverLimits className="border-t pt-3" />

      {adding && <AddGroupDialog event={event} groupsApi={groupsApi} onClose={() => setAdding(false)} refresh={refresh} />}
      {renaming && <RenameGroupDialog group={renaming} groupsApi={groupsApi} onClose={() => setRenaming(null)} refresh={refresh} />}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(next) => !next && setDeleting(null)}
        title={t("events.groups.delete.title", { group: deleting?.name ?? "" })}
        description={<p>{t("events.groups.delete.text")}</p>}
        confirmLabel={t("events.groups.delete.confirm")}
        destructive
        onConfirm={() => (deleting ? change(() => groupsApi.deleteGroup(deleting.id), t("events.groups.delete.done")) : Promise.resolve())}
      />
    </div>
  );
}

/**
 * The groups of an event and who stands where, for its organisers and for the administrators:
 * the same panel on the team's page and in the administration area, to read only for who
 * does not run the event. It folds away; it opens by itself once the event has more than its
 * first group or someone observes it.
 */
export function EventGroupsPanel({
  event,
  groupsApi,
  reload,
}: {
  event: TeamEvent;
  groupsApi: EventGroupsApi;
  /** Reads the event again: its line shows part of what changes here. */
  reload: () => Promise<unknown>;
}) {
  const { t } = useTranslation();
  const errorText = useErrorText();
  const [open, setOpen] = useState(() => event.groups.length > 1 || event.teams.some((team) => team.placement?.role === "observer"));
  const id = useId();
  // The administration area and the host team are not shown the same permissions.
  const scope = event.relation === null ? "admin" : "team";
  const query = useQuery({
    queryKey: ["event-composition", scope, event.id],
    queryFn: groupsApi.composition,
    enabled: open,
    // A team that accepts, or a new access, changes it without anyone clicking here.
    refetchInterval: 30_000,
  });
  const refresh = () => Promise.all([reload(), query.refetch()]);

  return (
    <div className="space-y-2">
      <button
        type="button"
        className="flex items-center gap-1 text-sm font-medium text-muted-foreground hover:text-foreground"
        aria-expanded={open}
        aria-controls={id}
        onClick={() => setOpen(!open)}
      >
        {open ? <ChevronDownIcon className="size-4" /> : <ChevronRightIcon className="size-4" />}
        {t("events.groups.title")}
        <span className="font-normal">
          {" · "}
          {t("events.groups.count", { count: event.groups.length })}
        </span>
      </button>
      {open && (
        <div id={id}>
          {query.isPending && <p className="text-sm text-muted-foreground">{t("common.loading")}</p>}
          {query.isError && (
            <Alert variant="destructive">
              <AlertDescription>{errorText(query.error)}</AlertDescription>
            </Alert>
          )}
          {query.data && <Composition event={event} composition={query.data} groupsApi={groupsApi} refresh={refresh} />}
        </div>
      )}
    </div>
  );
}
