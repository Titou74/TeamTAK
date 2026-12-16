// The groups of an event and who stands where: the board of the event's page, the forms that
// change it, and the limits of an observer, said wherever one is chosen.
import {
  ArrowRightIcon,
  ArrowRightLeftIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  EyeIcon,
  KeyRoundIcon,
  PencilIcon,
  PlusIcon,
  TriangleAlertIcon,
  Trash2Icon,
  Undo2Icon,
  UserMinusIcon,
} from "lucide-react";
import { Children, useId, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { ConfirmDialog } from "@/components/confirm-dialog";
import { ColumnPackages, OrphanedPackages, type EventPackages } from "@/components/event-files";
import { SubCard } from "@/components/sub-card";
import { TeamMark } from "@/components/team-mark";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select } from "@/components/ui/select";
import { ApiError, type EventGroupsApi, type Synced } from "@/lib/api";
import { useErrorText, useNotifyError } from "@/lib/hooks";
import { formatList } from "@/lib/format";
import { isChannelPart, MAX_GROUP_PART_LEN, slugify, typedChannelPart } from "@/lib/names";
import type { EventGroup, EventStream, EventTeamStatus, PlacedAccess, Placement, TeamChannel, TeamEvent } from "@/lib/types";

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
          <li>{t("events.observer.limits.own")}</li>
          <li>{t("events.observer.limits.sends")}</li>
          <li>{t("events.observer.limits.writes")}</li>
          <li>{t("events.observer.limits.packages")}</li>
          <li>{t("events.observer.limits.named")}</li>
          <li>{t("events.observer.limits.lastPosition")}</li>
          <li>{t("events.observer.limits.mesh")}</li>
          <li>{t("events.observer.limits.api")}</li>
        </ul>
      )}
    </div>
  );
}

/**
 * What can go wrong when an observer sends a data package, and what to do about it: from the
 * device it goes to every channel that is on there, so to every group at once.
 */
function ObserverPackageRisk() {
  const { t } = useTranslation();
  return (
    <>
      <p>{t("events.observerWrites.risk.text")}</p>
      <p className="font-medium text-foreground">{t("events.observerWrites.risk.solution")}</p>
      <ul className="list-disc space-y-1 pl-4">
        <li>{t("events.observerWrites.risk.device")}</li>
        <li>{t("events.observerWrites.risk.teamtak")}</li>
      </ul>
    </>
  );
}

/**
 * Whether the observers of the event may send data to its groups: a box for those who run the
 * event, a sentence for the observers and whoever else is told. Ticking it asks first, with the
 * risk and how to avoid it; the same stays on the page as long as it is on. TAK Server has no
 * such setting: the text says what the box does not stop.
 */
function ObserverWrites({ allowed, change, busy }: { allowed: boolean; /** Absent where nothing can be changed. */ change?: (allowed: boolean) => Promise<void>; busy: boolean }) {
  const { t } = useTranslation();
  const [asking, setAsking] = useState(false);
  const id = useId();
  return (
    <div className="space-y-2">
      {change ? (
        <div className="flex items-start gap-2">
          <input
            id={id}
            type="checkbox"
            className="mt-0.5 size-4 shrink-0 accent-primary"
            checked={allowed}
            disabled={busy}
            aria-describedby={`${id}-help`}
            onChange={(e) => (e.target.checked ? setAsking(true) : void change(false))}
          />
          <div className="min-w-0 space-y-1">
            <Label htmlFor={id} className="leading-5">
              {t("events.observerWrites.label")}
            </Label>
            <p id={`${id}-help`} className="text-xs text-muted-foreground">
              {t("events.observerWrites.help")} {!allowed && t("events.observerWrites.off")}
            </p>
          </div>
        </div>
      ) : (
        <p className="text-sm">{allowed ? t("events.observerWrites.allowed") : `${t("events.observerWrites.notAllowed")} ${t("events.observerWrites.notAllowedDevice")}`}</p>
      )}
      {allowed && (
        <Alert variant="warning" role="note">
          <TriangleAlertIcon />
          <AlertTitle>{t("events.observerWrites.risk.title")}</AlertTitle>
          <AlertDescription className="space-y-1.5 [&_p:not(:last-child)]:mb-0">
            <ObserverPackageRisk />
          </AlertDescription>
        </Alert>
      )}
      <ConfirmDialog
        open={asking}
        onOpenChange={setAsking}
        title={t("events.observerWrites.confirm.title")}
        description={
          <>
            <p>{t("events.observerWrites.confirm.text")}</p>
            <p className="font-medium text-foreground">{t("events.observerWrites.risk.title")}</p>
            <ObserverPackageRisk />
            <p>{t("events.observerWrites.confirm.told")}</p>
          </>
        }
        confirmLabel={t("events.observerWrites.confirm.submit")}
        onConfirm={() => (change ? change(true) : Promise.resolve())}
      />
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

/** An access as people recognise it: who it is for, then its TAK username. */
export function AccessName({ access }: { access: Pick<PlacedAccess, "name" | "username"> }) {
  // A member who gave no display name: the username is all there is.
  if (!access.name) return <span className="font-mono text-foreground">{access.username}</span>;
  return (
    <>
      <span className="font-medium text-foreground">{access.name}</span> <span className="font-mono text-xs text-muted-foreground">{access.username}</span>
    </>
  );
}

/** Adds a group: its name, and the channel proposed for it, which is set for good. */
export function AddGroupDialog({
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
export type Change = (action: () => Promise<Synced>, done: string) => Promise<void>;

/** A team on the board: where it stands, and its individual and external accesses. */
export interface BoardTeam {
  /** Null where the viewer is not given team identifiers: then nothing can be changed about it. */
  team_id: string | null;
  name: string;
  status: EventTeamStatus;
  /** Null: nobody placed it, it is in the first group. */
  placement: Placement | null;
  /** Its accesses the viewer knows of; each follows the team unless it is placed apart. */
  accesses: PlacedAccess[];
  /** The team the page is looked at from. */
  own: boolean;
}

/** What the board shows: the groups the viewer may see, and the teams in them. */
export interface Board {
  groups: EventGroup[];
  teams: BoardTeam[];
  /** The viewer places teams and accesses, and adds, renames and deletes groups. */
  editable: boolean;
}

/** The column a placement puts a team or an access in: a group's identifier, or the observers. */
function columnOf(placement: Placement | null, groups: EventGroup[]): string {
  if (placement?.role === "observer") return OBSERVER;
  // A team nobody placed, or placed in a group the viewer is not shown: the first group.
  if (placement && groups.some((group) => group.id === placement.group_id)) return placement.group_id;
  return groups[0]?.id ?? "";
}

/** An access placed apart from its team, with the team it belongs to. */
interface ApartAccess {
  access: PlacedAccess;
  team: BoardTeam;
}

/**
 * The button of a team or an access on the board that moves it: it says what it does, and
 * opens the places it can go to.
 */
function MoveMenu({
  label,
  here,
  groups,
  observerText,
  busy,
  onMove,
  children,
}: {
  /** What the button moves, for those who do not see the line it is on. */
  label: string;
  /** The column it is in. */
  here: string;
  groups: EventGroup[];
  /** "Make it an observer", said for a team or for an access. */
  observerText: string;
  busy: boolean;
  onMove: (choice: string) => void;
  /** More places, after a separator. */
  children?: ReactNode;
}) {
  const { t } = useTranslation();
  const elsewhere = groups.filter((group) => group.id !== here);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button variant="outline" size="sm" disabled={busy} aria-label={label} title={label} />}>
        <ArrowRightLeftIcon />
        {t("events.board.move")}
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-auto min-w-56">
        {(elsewhere.length > 0 || here !== OBSERVER) && (
          <DropdownMenuGroup>
            <DropdownMenuLabel>{t("events.board.menu.move")}</DropdownMenuLabel>
            {elsewhere.map((group) => (
              <DropdownMenuItem key={group.id} onClick={() => onMove(group.id)}>
                <ArrowRightIcon />
                {t("events.board.menu.toGroup", { group: group.name })}
              </DropdownMenuItem>
            ))}
            {here !== OBSERVER && (
              <DropdownMenuItem onClick={() => onMove(OBSERVER)}>
                <EyeIcon />
                {observerText}
              </DropdownMenuItem>
            )}
          </DropdownMenuGroup>
        )}
        {/* `false` items (a place the line does not offer) are dropped, with their separator. */}
        {Children.toArray(children).length > 0 && (
          <>
            <DropdownMenuSeparator />
            {children}
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** How many accesses of a team stand apart from it. */
function apartCount(team: BoardTeam): number {
  return team.accesses.filter((access) => access.placement !== null).length;
}

/**
 * The accesses of a team, each with its place: with the team, which it then follows from
 * group to group, or apart, in a group or among the observers, where it stays when the team
 * moves. One list to read and to change, under the team it belongs to.
 */
function TeamAccesses({
  id,
  team,
  here,
  board,
  busy,
  onPlace,
}: {
  id: string;
  team: BoardTeam;
  /** The column the team is in. */
  here: string;
  board: Board;
  busy: boolean;
  onPlace: (access: PlacedAccess, choice: string) => void;
}) {
  const { t } = useTranslation();
  const place = here === OBSERVER ? t("events.groups.option.observers") : (board.groups.find((group) => group.id === here)?.name ?? "");
  return (
    <div id={id} className="mt-1.5 space-y-2 border-l pl-3">
      <ul className="space-y-2">
        {team.accesses.map((access) => (
          <li key={access.id} className="space-y-1">
            {/* The username on its own line: in a narrow column it would break in the middle. */}
            <div>
              <p className="text-sm">
                <span className="font-medium wrap-anywhere">{access.name || access.username}</span>
                <span className="text-xs text-muted-foreground">
                  {" · "}
                  {access.kind === "external" ? t("events.groups.kind.external") : t("events.groups.kind.individual")}
                </span>
              </p>
              {access.name && <p className="font-mono text-xs wrap-anywhere text-muted-foreground">{access.username}</p>}
            </div>
            <Select
              aria-label={t("events.groups.placeAccess", { access: access.name || access.username })}
              value={choiceOf(access.placement)}
              disabled={busy}
              onChange={(e) => onPlace(access, e.target.value)}
            >
              <option value={WITH_TEAM}>{t("events.groups.option.withTeamIn", { place })}</option>
              {board.groups.map((group) => (
                <option key={group.id} value={group.id}>
                  {t("events.groups.option.apartIn", { place: group.name })}
                </option>
              ))}
              <option value={OBSERVER}>{t("events.groups.option.apartIn", { place: t("events.groups.option.observer") })}</option>
            </Select>
          </li>
        ))}
      </ul>
      <p className="text-xs text-muted-foreground">{t("events.board.accessesHelp")}</p>
    </div>
  );
}

/** A team in its column, and, for those who run the event, its accesses under it on request. */
function TeamLine({
  team,
  here,
  board,
  busy,
  open,
  onToggle,
  onPlace,
  onPlaceAccess,
  onRemove,
}: {
  team: BoardTeam;
  here: string;
  board: Board;
  busy: boolean;
  /** Its accesses are shown. */
  open: boolean;
  onToggle: () => void;
  onPlace: (team: BoardTeam, choice: string) => void;
  onPlaceAccess: (access: PlacedAccess, choice: string) => void;
  onRemove?: (team: BoardTeam) => void;
}) {
  const { t } = useTranslation();
  const accessesId = useId();
  const waiting = team.status === "invited";
  const editable = board.editable && team.team_id !== null;
  const removable = editable && onRemove && team.status !== "host";
  const apart = apartCount(team);
  const status = t(`events.teamStatus.${team.status}`);
  // Those who run the event open the accesses; the others are told how many stand apart.
  const expandable = editable && team.accesses.length > 0;
  const removeLabel = t("events.board.remove", { team: team.name });
  return (
    <li className="py-2">
      <div className="flex items-start gap-2">
        <TeamMark name={team.name} className="mr-1 size-7" />
        <div className="min-w-0 flex-1">
          <p className={`flex flex-wrap items-center gap-x-1.5 text-sm font-bold ${waiting ? "text-muted-foreground" : ""}`}>
            <span className="wrap-anywhere">{team.name}</span>
            {team.own && (
              <Badge variant="secondary" className="font-normal">
                {t("events.board.yours")}
              </Badge>
            )}
          </p>
          <p className="text-xs text-muted-foreground">{!expandable && apart > 0 ? `${status} · ${t("events.board.apart", { count: apart })}` : status}</p>
        </div>
        {editable && (
          <div className="flex shrink-0 items-center gap-0.5">
            <MoveMenu
              label={t("events.board.menu.team", { team: team.name })}
              here={here}
              groups={board.groups}
              observerText={t("events.board.menu.teamObserves")}
              busy={busy}
              onMove={(choice) => onPlace(team, choice)}
            />
            {removable && (
              <Button variant="ghost" size="icon-sm" disabled={busy} aria-label={removeLabel} title={removeLabel} onClick={() => onRemove(team)}>
                <UserMinusIcon />
              </Button>
            )}
          </div>
        )}
      </div>
      {expandable && (
        <div className="pl-10">
          <button
            type="button"
            className="mt-1 -ml-1.5 flex items-center gap-1 rounded-md px-1.5 py-1 text-left text-xs font-medium outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring"
            aria-expanded={open}
            aria-controls={accessesId}
            title={t("events.board.accessesToggle", { team: team.name })}
            onClick={onToggle}
          >
            {open ? <ChevronDownIcon className="size-3.5 shrink-0" /> : <ChevronRightIcon className="size-3.5 shrink-0" />}
            <span>
              {t("events.board.accessCount", { count: team.accesses.length })}
              {apart > 0 && <> · {t("events.board.apartShort", { count: apart })}</>}
            </span>
          </button>
          {open && <TeamAccesses id={accessesId} team={team} here={here} board={board} busy={busy} onPlace={onPlaceAccess} />}
        </div>
      )}
    </li>
  );
}

/** An access placed apart from its team, in the column it was placed in. */
function AccessLine({
  item,
  here,
  board,
  busy,
  onPlace,
}: {
  item: ApartAccess;
  here: string;
  board: Board;
  busy: boolean;
  onPlace: (access: PlacedAccess, choice: string) => void;
}) {
  const { t } = useTranslation();
  const { access, team } = item;
  const kind = access.kind === "external" ? t("events.groups.kind.external") : t("events.groups.kind.individual");
  return (
    <li className="flex items-start gap-2 py-2">
      <KeyRoundIcon className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
      <div className="min-w-0 flex-1">
        <p className="text-sm font-medium wrap-anywhere">{access.name || access.username}</p>
        {access.name && <p className="font-mono text-xs wrap-anywhere text-muted-foreground">{access.username}</p>}
        <p className="text-xs text-muted-foreground">{t("events.board.accessOf", { kind, team: team.name })}</p>
      </div>
      {board.editable && team.team_id !== null && (
        <MoveMenu
          label={t("events.board.menu.access", { access: access.name || access.username })}
          here={here}
          groups={board.groups}
          observerText={t("events.board.menu.accessObserves")}
          busy={busy}
          onMove={(choice) => onPlace(access, choice)}
        >
          <DropdownMenuItem onClick={() => onPlace(access, WITH_TEAM)}>
            <Undo2Icon />
            {t("events.board.menu.withTeam", { team: team.name })}
          </DropdownMenuItem>
        </MoveMenu>
      )}
    </li>
  );
}

/** The teams of a card of the board and the accesses placed apart in it, or what to read when there are none. */
function TeamsSubCard({ empty, children }: { empty: string; children: ReactNode[] }) {
  const { t } = useTranslation();
  return (
    <SubCard title={t("events.board.teams")}>
      {children.length === 0 ? <p className="pb-2 text-sm text-muted-foreground">{empty}</p> : <ul className="divide-y">{children}</ul>}
    </SubCard>
  );
}

/**
 * A group on the board: its channel, then a card for who plays in it and, for those who run the
 * event, one for its data packages. The cards of a row share its lines (a subgrid), so that the
 * data packages start at the same height in both, whatever the number of teams.
 */
function GroupCard({ group, first, actions, packages, children }: { group: EventGroup; /** Where the teams nobody placed are. */ first: boolean; actions?: ReactNode; packages?: ReactNode; children: ReactNode[] }) {
  const { t } = useTranslation();
  return (
    <section className={`mb-3 grid min-w-0 grid-rows-subgrid rounded-lg bg-card px-4 pb-3 sm:px-5 ${packages ? "row-span-3" : "row-span-2"}`}>
      <header className="flex items-start gap-2 pt-4 pb-3">
        <div className="min-w-0 flex-1 space-y-0.5">
          <h3 className="flex flex-wrap items-center gap-1.5 text-lg leading-tight font-extrabold tracking-tight">
            <span className="wrap-anywhere">{group.name}</span>
            {first && (
              <Badge variant="outline" className="font-normal text-muted-foreground">
                {t("events.groups.first")}
              </Badge>
            )}
          </h3>
          <p className="text-xs text-muted-foreground">
            {t("events.board.channel")} <span className="font-mono wrap-anywhere text-foreground">{group.channel}</span>
          </p>
        </div>
        {actions && <div className="-mr-1 flex shrink-0 gap-0.5">{actions}</div>}
      </header>
      <div className="grid">
        <TeamsSubCard empty={t("events.board.emptyGroup")}>{children}</TeamsSubCard>
      </div>
      {packages && <div className="grid">{packages}</div>}
    </section>
  );
}

/**
 * The observers, under the groups and over their whole width, in a colour of their own: they
 * are not one more group. Who observes, their data packages, and what they may send.
 */
function ObserversCard({ channel, packages, rules, children }: { channel: string | null; packages?: ReactNode; /** What an observer is and may do. */ rules?: ReactNode; children: ReactNode[] }) {
  const { t } = useTranslation();
  return (
    <section className="min-w-0 rounded-lg bg-[color-mix(in_oklch,var(--observer)_11%,var(--card))] px-4 pb-3 sm:px-5 [--border:color-mix(in_oklch,var(--observer)_28%,var(--card))]">
      <header className="space-y-0.5 pt-4 pb-3">
        <h3 className="flex items-center gap-2 text-lg leading-tight font-extrabold tracking-tight text-observer">
          <EyeIcon aria-hidden className="size-5" />
          {t("events.groups.option.observers")}
        </h3>
        <div className="flex flex-wrap gap-x-4 text-xs text-muted-foreground">
          <p>{t("events.board.observersSubtitle")}</p>
          {channel && (
            <p>
              {t("events.board.observerChannel")} <span className="font-mono wrap-anywhere text-foreground">{channel}</span>
            </p>
          )}
        </div>
      </header>
      <div className={`grid gap-x-6 ${packages ? "md:grid-cols-2" : ""}`}>
        <TeamsSubCard empty={t("events.board.emptyObservers")}>{children}</TeamsSubCard>
        {packages}
      </div>
      {rules && <div className="space-y-3 border-t pt-3">{rules}</div>}
    </section>
  );
}

/**
 * The groups of an event, two on a line, three on a wide screen, each with its channel and who plays in it, and the
 * observers under them: who sees whom, read at a glance. For those who run the event, each line
 * has a button that moves the team or the access, a team opens on its accesses, to place one
 * apart from it, and each card has its data packages; the same board, without the buttons nor
 * the data packages, for everyone else.
 */
export function EventBoard({
  event,
  board,
  packages,
  groupsApi,
  refresh,
  onRemove,
  canAddGroup,
}: {
  event: TeamEvent;
  board: Board;
  /** The data packages of the groups and of the observers; absent for whoever does not run the event. */
  packages?: EventPackages;
  /** Absent where nothing can be changed. */
  groupsApi?: EventGroupsApi;
  refresh: () => Promise<unknown>;
  /** Takes a team out of the event, after a confirmation. */
  onRemove?: (team: BoardTeam) => void;
  canAddGroup: boolean;
}) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState(false);
  const [renaming, setRenaming] = useState<EventGroup | null>(null);
  const [deleting, setDeleting] = useState<EventGroup | null>(null);
  // The teams whose accesses are shown: kept here, a team that changes column stays open.
  const [openTeams, setOpenTeams] = useState<ReadonlySet<string>>(() => new Set());
  const { groups, teams } = board;
  const editable = board.editable && groupsApi !== undefined;
  const nameOf = (choice: string) => groups.find((group) => group.id === choice)?.name ?? "";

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

  function placeTeam(team: BoardTeam, choice: string) {
    if (!groupsApi || !team.team_id) return;
    const id = team.team_id;
    const moved =
      choice === OBSERVER
        ? t("events.groups.placed.teamObserver", { team: team.name })
        : t("events.groups.placed.teamGroup", { team: team.name, group: nameOf(choice) });
    // What was placed apart does not follow: said, so nobody looks for it in the new group.
    const apart = apartCount(team);
    const done = apart > 0 ? `${moved} ${t("events.groups.placed.apartStay", { count: apart })}` : moved;
    void change(() => groupsApi.placeTeam(id, placementOf(choice)), done);
  }

  function toggleAccesses(teamId: string) {
    setOpenTeams((current) => {
      const next = new Set(current);
      if (!next.delete(teamId)) next.add(teamId);
      return next;
    });
  }

  function placeAccess(access: PlacedAccess, choice: string) {
    if (!groupsApi) return;
    const said = access.name || access.username;
    const done =
      choice === WITH_TEAM
        ? t("events.groups.placed.accessTeam", { access: said })
        : choice === OBSERVER
          ? t("events.groups.placed.accessObserver", { access: said })
          : t("events.groups.placed.accessGroup", { access: said, group: nameOf(choice) });
    void change(() => groupsApi.placeAccess(access.id, choice === WITH_TEAM ? null : placementOf(choice)), done);
  }

  const apart: ApartAccess[] = teams.flatMap((team) => team.accesses.filter((access) => access.placement !== null).map((access) => ({ access, team })));
  // Who deleting a group moves: its teams to the first group, its accesses back with their team.
  const leaving = (group: EventGroup) => ({
    teams: teams.filter((team) => columnOf(team.placement, groups) === group.id).map((team) => team.name),
    accesses: apart.filter((item) => columnOf(item.access.placement, groups) === group.id).map((item) => item.access.name || item.access.username),
  });
  const lines = (column: string): ReactNode[] => [
    ...teams
      .filter((team) => columnOf(team.placement, groups) === column)
      .map((team) => (
        <TeamLine
          key={`team-${team.team_id ?? team.name}`}
          team={team}
          here={column}
          board={{ ...board, editable }}
          busy={busy}
          open={team.team_id !== null && openTeams.has(team.team_id)}
          onToggle={() => team.team_id && toggleAccesses(team.team_id)}
          onPlace={placeTeam}
          onPlaceAccess={placeAccess}
          onRemove={onRemove}
        />
      )),
    ...apart
      .filter((item) => columnOf(item.access.placement, groups) === column)
      .map((item) => <AccessLine key={`access-${item.access.id}`} item={item} here={column} board={{ ...board, editable }} busy={busy} onPlace={placeAccess} />),
  ];
  const observers = lines(OBSERVER);
  // Once the event is over, what was sent to its observers stays to be removed, even if nobody observes any more.
  const showObservers = editable || observers.length > 0 || (packages?.files?.observers?.packages.length ?? 0) > 0;
  // A card has the part of its data packages when there is something to show in it.
  const packagesOf = (group: EventGroup | null) => {
    const listed = group ? packages?.files?.groups.some((known) => known.id === group.id) : packages?.files?.observers;
    return packages && (packages.pending || listed) ? <ColumnPackages from={packages} group={group} /> : undefined;
  };
  // What an observer is and may do matters while the event can still run.
  const open = event.phase === "scheduled" || event.phase === "running";

  return (
    <div className="flex flex-col gap-3">
      {/* The space between two rows is the margin of the cards: a row gap would open inside them, between the lines they share. */}
      <div className={`-mb-3 grid gap-x-3 ${groups.length > 1 ? "md:grid-cols-2" : ""} ${groups.length > 2 ? "2xl:grid-cols-3" : ""}`}>
        {groups.map((group, index) => (
          <GroupCard
            key={group.id}
            group={group}
            first={index === 0 && groups.length > 1}
            packages={packagesOf(group)}
            actions={
              editable && (
                <>
                  <Button variant="ghost" size="icon-sm" aria-label={t("events.groups.rename.action", { group: group.name })} title={t("events.groups.rename.action", { group: group.name })} onClick={() => setRenaming(group)}>
                    <PencilIcon />
                  </Button>
                  {group.deletable && (
                    <Button variant="ghost" size="icon-sm" aria-label={t("events.groups.delete.action", { group: group.name })} title={t("events.groups.delete.action", { group: group.name })} onClick={() => setDeleting(group)}>
                      <Trash2Icon />
                    </Button>
                  )}
                </>
              )
            }
          >
            {lines(group.id)}
          </GroupCard>
        ))}
      </div>

      {editable && (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <Button variant="outline" size="sm" disabled={!canAddGroup} onClick={() => setAdding(true)}>
            <PlusIcon />
            {t("events.groups.add.open")}
          </Button>
          {!canAddGroup && <p className="text-xs text-muted-foreground">{t("errors.too_many_event_groups")}</p>}
        </div>
      )}

      {showObservers && (
        <ObserversCard
          channel={event.observer_channel}
          packages={packagesOf(null)}
          rules={
            open && (
              <>
                {event.observers_may_write !== null && (
                  <ObserverWrites
                    allowed={event.observers_may_write}
                    busy={busy}
                    change={
                      editable
                        ? (allowed) => change(() => groupsApi.allowObserverWrites(allowed), allowed ? t("events.observerWrites.done.allowed") : t("events.observerWrites.done.stopped"))
                        : undefined
                    }
                  />
                )}
                <ObserverLimits />
              </>
            )
          }
        >
          {observers}
        </ObserversCard>
      )}
      {packages && <OrphanedPackages from={packages} />}

      {adding && groupsApi && <AddGroupDialog event={event} groupsApi={groupsApi} onClose={() => setAdding(false)} refresh={refresh} />}
      {renaming && groupsApi && <RenameGroupDialog group={renaming} groupsApi={groupsApi} onClose={() => setRenaming(null)} refresh={refresh} />}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(next) => !next && setDeleting(null)}
        title={t("events.groups.delete.title", { group: deleting?.name ?? "" })}
        description={deleting && <DeleteGroupText group={deleting} first={groups[0]} leaving={leaving(deleting)} running={event.phase === "running"} />}
        confirmLabel={t("events.groups.delete.confirm")}
        destructive
        onConfirm={() => (deleting && groupsApi ? change(() => groupsApi.deleteGroup(deleting.id), t("events.groups.delete.done")) : Promise.resolve())}
      />
    </div>
  );
}

/** What deleting a group does: who moves where, and what becomes of its channel. */
function DeleteGroupText({ group, first, leaving, running }: { group: EventGroup; first?: EventGroup; leaving: { teams: string[]; accesses: string[] }; running: boolean }) {
  const { t } = useTranslation();
  const channel = <span className="font-mono wrap-anywhere text-foreground">{group.channel}</span>;
  return (
    <>
      {leaving.teams.length > 0 && <p>{t("events.groups.delete.teams", { count: leaving.teams.length, teams: formatList(leaving.teams), first: first?.name ?? "" })}</p>}
      {leaving.accesses.length > 0 && <p>{t("events.groups.delete.accesses", { count: leaving.accesses.length, accesses: formatList(leaving.accesses) })}</p>}
      {leaving.teams.length + leaving.accesses.length === 0 && <p>{t("events.groups.delete.empty")}</p>}
      <p>
        {t("events.groups.delete.channel")} {channel}
        {running ? t("events.groups.delete.channelKept") : t("events.groups.delete.channelFreed")}
      </p>
    </>
  );
}

/** The video streams declared for the event: where each is listed, and the choice to show it to every group. */
export function EventStreams({
  streams,
  groups,
  editable,
  groupsApi,
  refresh,
}: {
  streams: EventStream[];
  groups: EventGroup[];
  editable: boolean;
  groupsApi?: EventGroupsApi;
  refresh: () => Promise<unknown>;
}) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const [busy, setBusy] = useState(false);
  // With a single group, every stream is listed to everyone already: nothing to choose.
  const choosable = editable && groupsApi !== undefined && groups.length > 1;
  const listedTo = (stream: EventStream) => {
    if (stream.team_observes) return t("events.groups.streams.teamObserves");
    if (stream.every_group) return t("events.groups.streams.everyGroup");
    return groups
      .filter((group) => stream.group_ids.includes(group.id))
      .map((group) => group.name)
      .join(", ");
  };

  async function show(stream: EventStream, shown: boolean) {
    if (!groupsApi) return;
    setBusy(true);
    try {
      const result = await groupsApi.showStream(stream.id, shown);
      await refresh();
      const done = shown ? t("events.groups.streams.shown", { stream: stream.label }) : t("events.groups.streams.hidden", { stream: stream.label });
      if (result.synced) toast.success(done);
      else toast.warning(t("events.pendingSync"));
    } catch (e) {
      notifyError(e);
      await refresh();
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="space-y-2">
      <ul className="divide-y">
        {streams.map((stream) => (
          <li key={stream.id} className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 py-2">
            <div className="min-w-0 space-y-0.5">
              <p className="text-sm font-medium wrap-anywhere">{stream.label}</p>
              <p className="text-xs text-muted-foreground">
                {t("events.groups.streams.byTeam", { team: stream.team_name })} · {t("events.groups.streams.listedTo")} {listedTo(stream)}
              </p>
            </div>
            {choosable && !stream.team_observes && (
              <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <input
                  type="checkbox"
                  className="size-4 accent-primary"
                  checked={stream.every_group}
                  disabled={busy}
                  aria-label={t("events.groups.streams.toggle", { stream: stream.label })}
                  onChange={(e) => void show(stream, e.target.checked)}
                />
                {t("events.groups.streams.toggleLabel")}
              </label>
            )}
          </li>
        ))}
      </ul>
      {groups.length > 1 && <p className="text-xs text-muted-foreground">{t("events.groups.streams.help")}</p>}
    </div>
  );
}
