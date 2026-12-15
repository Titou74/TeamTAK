import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowLeftIcon,
  CalendarClockIcon,
  ExternalLinkIcon,
  FolderIcon,
  KeyRoundIcon,
  MailIcon,
  MapIcon,
  PlusIcon,
  SettingsIcon,
  SmartphoneIcon,
  Trash2Icon,
  UserMinusIcon,
  UsersIcon,
  VideoIcon,
  XIcon,
} from "lucide-react";
import { useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useParams, useSearchParams } from "react-router-dom";
import { toast } from "sonner";

import { AccessDialog } from "@/components/access-dialog";
import { PageHeader } from "@/components/app-shell";
import { ModeBadge, RoleBadge, StatusBadge, VirtualBadge } from "@/components/badges";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { EventsSection } from "@/components/events-section";
import { TeamDevicesSection } from "@/components/monitoring/devices";
import { FilesSection } from "@/components/files-section";
import { MapsSection } from "@/components/maps-section";
import { ModePicker } from "@/components/mode-picker";
import { VideoSection } from "@/components/video-section";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select } from "@/components/ui/select";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { currentLanguage } from "@/i18n";
import { LANGUAGES } from "@/i18n/languages";
import { api, ApiError } from "@/lib/api";
import { formatDate, formatRelative } from "@/lib/format";
import { useErrorText, useNotifyError } from "@/lib/hooks";
import type { AccessKind, AccessSummary, Me, Member, TeamDetail, TeamMode } from "@/lib/types";

type Reload = () => Promise<unknown>;

function memberName(member: Member): string {
  return member.display_name || member.email;
}

/** One line of the access list: an existing access, or a place where one can be created. */
function AccessRow({
  title,
  subtitle,
  access,
  canCreate,
  onCreate,
  onOpen,
  onOpenCloudTak,
}: {
  title: string;
  subtitle?: string;
  access?: AccessSummary;
  canCreate: boolean;
  onCreate: () => Promise<unknown>;
  onOpen: (access: AccessSummary, title: string) => void;
  /** Absent when CloudTAK is not installed, or when the team is not active. */
  onOpenCloudTak?: (access: AccessSummary) => Promise<unknown>;
}) {
  const { t } = useTranslation();
  const [pending, setPending] = useState(false);

  async function run(action: () => Promise<unknown>) {
    setPending(true);
    try {
      await action();
    } finally {
      setPending(false);
    }
  }

  return (
    <li className="flex flex-wrap items-center gap-3 py-3">
      <KeyRoundIcon className="size-4 text-muted-foreground" />
      {/* On a phone the name keeps a readable width: the button goes under it. */}
      <div className="min-w-0 flex-1 basis-40">
        <p className="truncate text-sm font-medium">{title}</p>
        <p className="truncate text-xs text-muted-foreground">
          {access ? (
            <>
              <span className="font-mono">{access.username}</span>
              {" · "}
              {access.active_certificates > 0
                ? t("team.access.certificates", {
                    count: access.active_certificates,
                    relative: formatRelative(access.next_expiry),
                  })
                : t("team.access.noCertificate")}
            </>
          ) : (
            (subtitle ?? t("team.access.notCreated"))
          )}
        </p>
      </div>
      {access ? (
        <div className="flex flex-wrap gap-2">
          {onOpenCloudTak && (
            <Button key="cloudtak" size="sm" variant="outline" disabled={pending} onClick={() => void run(() => onOpenCloudTak(access))}>
              <ExternalLinkIcon />
              {pending ? t("team.access.cloudtakOpening") : t("team.access.cloudtak")}
            </Button>
          )}
          <Button key="open" size="sm" onClick={() => onOpen(access, title)}>
            <SmartphoneIcon />
            {t("team.access.connect")}
          </Button>
        </div>
      ) : (
        canCreate && (
          <Button key="create" size="sm" variant="outline" disabled={pending} onClick={() => void run(onCreate)}>
            <PlusIcon />
            {pending ? t("common.working") : t("team.access.create")}
          </Button>
        )
      )}
    </li>
  );
}

/** Name of the one tab CloudTAK opens in: a browser holds one CloudTAK account at a time. */
const CLOUDTAK_TAB = "teamtak-cloudtak";

/** Opens CloudTAK with an access, in the tab it already has or in a new one. */
async function openCloudTak(access: AccessSummary, waiting: string) {
  // In the click itself: a tab opened once the platform has answered is blocked as a pop-up.
  const tab = window.open("", CLOUDTAK_TAB);
  let isNew = false;
  try {
    isNew = tab?.location.href === "about:blank";
    if (isNew && tab) tab.document.body.textContent = waiting;
  } catch {
    // The tab already shows CloudTAK, which is another site: its content cannot be read.
  }
  try {
    const { url } = await api.openCloudTak(access.id);
    if (tab) {
      tab.location.href = url;
      tab.focus();
    } else {
      window.location.assign(url);
    }
  } catch (e) {
    if (isNew) tab?.close();
    throw e;
  }
}

function AccessSection({ detail, me, reload }: { detail: TeamDetail; me: Me; reload: Reload }) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const [open, setOpen] = useState<{ id: string; title: string } | null>(null);
  const [label, setLabel] = useState("");
  const [adding, setAdding] = useState(false);
  const { team, accesses, members, permissions } = detail;

  async function create(body: { kind: AccessKind; account_id?: string; label?: string }, title: string) {
    try {
      const created = await api.createAccess(team.id, body);
      await reload();
      if (created.synced) {
        setOpen({ id: created.id, title });
      } else {
        toast.warning(t("team.access.pendingSync"));
      }
    } catch (e) {
      notifyError(e);
    }
  }

  async function addExternal(event: FormEvent) {
    event.preventDefault();
    setAdding(true);
    await create({ kind: "external", label }, t("team.access.externalTitle", { label: label.trim() }));
    setLabel("");
    setAdding(false);
  }

  const openAccess = (access: AccessSummary, title: string) => setOpen({ id: access.id, title });
  const withCloudTak = me.cloudtak && team.status === "active";
  const onOpenCloudTak = withCloudTak
    ? (access: AccessSummary) => openCloudTak(access, t("team.access.cloudtakOpening")).catch(notifyError)
    : undefined;
  const shared = accesses.find((a) => a.kind === "shared");
  const externals = accesses.filter((a) => a.kind === "external");
  // A leader sees every member's access; a member only their own.
  const individualMembers = permissions.create_member_access ? members : members.filter((m) => m.account_id === me.account.id);

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t("team.access.title")}</CardTitle>
        <CardDescription>{team.is_virtual ? t("team.virtual.access") : t(`mode.${team.mode}.description`)}</CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <ul className="divide-y">
          {team.mode === "shared" && (
            <AccessRow
              title={t("team.access.sharedTitle", { team: team.name })}
              subtitle={permissions.create_shared_access ? undefined : t("team.access.sharedNotReady")}
              access={shared}
              canCreate={permissions.create_shared_access}
              onCreate={() => create({ kind: "shared" }, t("team.access.sharedTitle", { team: team.name }))}
              onOpen={openAccess}
              onOpenCloudTak={onOpenCloudTak}
            />
          )}
          {team.mode === "individual" &&
            individualMembers.map((member) => {
              const own = member.account_id === me.account.id;
              const title = own ? t("team.access.mine") : memberName(member);
              return (
                <AccessRow
                  key={member.account_id}
                  title={title}
                  access={accesses.find((a) => a.kind === "individual" && a.account_id === member.account_id)}
                  canCreate={own ? permissions.create_own_access : permissions.create_member_access}
                  onCreate={() => create({ kind: "individual", account_id: member.account_id }, title)}
                  onOpen={openAccess}
                  onOpenCloudTak={onOpenCloudTak}
                />
              );
            })}
          {externals.map((access) => (
            <AccessRow
              key={access.id}
              title={t("team.access.externalTitle", { label: access.label })}
              access={access}
              canCreate={false}
              onCreate={async () => undefined}
              onOpen={openAccess}
              onOpenCloudTak={onOpenCloudTak}
            />
          ))}
        </ul>
        {withCloudTak && accesses.length > 0 && (
          <p className="text-xs text-muted-foreground">
            {t("team.access.cloudtakHelp")}
            {shared && <> {t("team.access.cloudtakShared")}</>}
          </p>
        )}
        {permissions.create_external_access && (
          <form onSubmit={(e) => void addExternal(e)} className="flex flex-wrap items-end gap-2 border-t pt-4">
            <div className="min-w-52 flex-1 space-y-1.5">
              <Label htmlFor="external-label">{t("team.access.externalLabel")}</Label>
              <Input
                id="external-label"
                maxLength={40}
                value={label}
                onChange={(e) => setLabel(e.target.value)}
                placeholder={t("team.access.externalPlaceholder")}
              />
            </div>
            <Button type="submit" variant="outline" disabled={adding || label.trim().length === 0}>
              <PlusIcon />
              {t("team.access.externalAdd")}
            </Button>
            <p className="w-full text-xs text-muted-foreground">{t("team.access.externalHelp")}</p>
          </form>
        )}
      </CardContent>
      <AccessDialog accessId={open?.id ?? null} title={open?.title ?? ""} teamId={team.id} onClose={() => setOpen(null)} />
    </Card>
  );
}

function MembersSection({ detail, me, reload }: { detail: TeamDetail; me: Me; reload: Reload }) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [email, setEmail] = useState("");
  // The inviter's own language unless they pick another one for this invitation.
  const [chosenLanguage, setLanguage] = useState<string | null>(null);
  const language = chosenLanguage ?? currentLanguage();
  const [inviting, setInviting] = useState(false);
  const [removing, setRemoving] = useState<Member | null>(null);
  const { team, members, invitations, permissions, seats_left: seatsLeft } = detail;
  const active = team.status === "active";

  async function invite(event: FormEvent) {
    event.preventDefault();
    setInviting(true);
    try {
      const result = await api.invite(team.id, email, language);
      await reload();
      setEmail("");
      if (result.email_sent) toast.success(t("team.members.invited", { email: result.email }));
      else toast.warning(t("team.members.invitedNoMail", { email: result.email }));
    } catch (e) {
      notifyError(e);
    } finally {
      setInviting(false);
    }
  }

  async function act(action: () => Promise<unknown>) {
    try {
      await action();
      await reload();
    } catch (e) {
      notifyError(e);
    }
  }

  async function remove(member: Member) {
    try {
      await api.removeMember(team.id, member.account_id);
      if (member.account_id === me.account.id) {
        await queryClient.invalidateQueries({ queryKey: ["me"] });
        navigate("/");
      } else {
        await reload();
      }
    } catch (e) {
      notifyError(e);
    }
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t("team.members.title")}</CardTitle>
        <CardDescription>
          {t("team.members.count", { count: members.length, cap: team.member_cap })}
          {permissions.manage_members && active && <> · {t("team.members.seatsLeft", { count: seatsLeft })}</>}
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <ul className="divide-y">
          {members.map((member) => {
            const self = member.account_id === me.account.id;
            return (
              <li key={member.account_id} className="flex flex-wrap items-center gap-3 py-2.5">
                <div className="min-w-0 flex-1">
                  <p className="truncate text-sm font-medium">
                    {memberName(member)}
                    {self && <span className="font-normal text-muted-foreground"> ({t("team.members.you")})</span>}
                  </p>
                  {member.display_name && <p className="truncate text-xs text-muted-foreground">{member.email}</p>}
                </div>
                <RoleBadge role={member.role} />
                {permissions.manage_members && !self && (
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => void act(() => api.setMemberRole(team.id, member.account_id, member.role === "leader" ? "member" : "leader"))}
                  >
                    {member.role === "leader" ? t("team.members.demote") : t("team.members.promote")}
                  </Button>
                )}
                {(permissions.manage_members || self) && (
                  <Button variant="ghost" size="sm" onClick={() => setRemoving(member)}>
                    <UserMinusIcon />
                    {self ? t("team.members.leave") : t("team.members.remove")}
                  </Button>
                )}
              </li>
            );
          })}
        </ul>

        {invitations.length > 0 && (
          <div className="space-y-1.5">
            <p className="text-sm font-medium">{t("team.members.pending")}</p>
            <ul className="divide-y rounded-lg border">
              {invitations.map((invitation) => (
                <li key={invitation.id} className="flex items-center gap-3 px-3 py-2 text-sm">
                  <MailIcon className="size-4 text-muted-foreground" />
                  <span className="min-w-0 flex-1 truncate">{invitation.email}</span>
                  <span className="text-xs text-muted-foreground">{formatDate(invitation.created_at)}</span>
                  {permissions.manage_members && (
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      aria-label={t("team.members.cancelInvitation", { email: invitation.email })}
                      onClick={() => void act(() => api.cancelInvitation(team.id, invitation.id))}
                    >
                      <XIcon />
                    </Button>
                  )}
                </li>
              ))}
            </ul>
          </div>
        )}

        {permissions.manage_members && active && (
          <form onSubmit={(e) => void invite(e)} className="flex flex-wrap items-end gap-2 border-t pt-4">
            <div className="min-w-52 flex-1 space-y-1.5">
              <Label htmlFor="invite-email">{t("team.members.inviteLabel")}</Label>
              <Input
                id="invite-email"
                type="email"
                required
                value={email}
                onChange={(e) => setEmail(e.target.value)}
                placeholder={t("login.emailPlaceholder")}
              />
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="invite-language">{t("team.members.inviteLanguage")}</Label>
              <Select
                id="invite-language"
                value={language}
                onChange={(e) => setLanguage(e.target.value)}
                className="w-auto"
              >
                {LANGUAGES.map((l) => (
                  <option key={l.code} value={l.code}>
                    {l.label}
                  </option>
                ))}
              </Select>
            </div>
            <Button type="submit" disabled={inviting || seatsLeft === 0 || !email}>
              <MailIcon />
              {inviting ? t("common.working") : t("team.members.invite")}
            </Button>
            <p className="w-full text-xs text-muted-foreground">
              {seatsLeft === 0 ? t("team.members.full", { cap: team.member_cap }) : t("team.members.inviteHelp")}
            </p>
          </form>
        )}
      </CardContent>

      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title={removing?.account_id === me.account.id ? t("team.members.leaveTitle") : t("team.members.removeTitle")}
        description={
          <p>
            {removing?.account_id === me.account.id
              ? t("team.members.leaveText", { team: team.name })
              : t("team.members.removeText", { name: removing ? memberName(removing) : "" })}
          </p>
        }
        confirmLabel={removing?.account_id === me.account.id ? t("team.members.leave") : t("team.members.remove")}
        destructive
        onConfirm={() => (removing ? remove(removing) : Promise.resolve())}
      />
    </Card>
  );
}

function SettingsSection({ detail, reload }: { detail: TeamDetail; reload: Reload }) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [pendingMode, setPendingMode] = useState<TeamMode | null>(null);
  const [deleting, setDeleting] = useState(false);
  const { team, accesses, my_role: myRole, permissions } = detail;
  const isLeader = myRole === "leader";

  const lost = pendingMode === null ? 0 : accesses.filter((a) => a.kind !== "external" && a.kind !== pendingMode).length;

  async function changeMode() {
    if (!pendingMode) return;
    try {
      const result = await api.setTeamMode(team.id, pendingMode);
      await reload();
      toast.success(t("team.settings.modeChanged", { count: result.removed_accesses }));
    } catch (e) {
      notifyError(e);
    }
  }

  async function deleteTeam() {
    try {
      await api.deleteTeam(team.id);
      await queryClient.invalidateQueries({ queryKey: ["me"] });
      toast.success(t("team.settings.deleted", { team: team.name }));
      // A virtual team is reached from the administration area: back there.
      navigate(team.is_virtual ? "/admin" : "/");
    } catch (e) {
      notifyError(e);
    }
  }

  if (!permissions.manage_team) return null;
  return (
    <Card>
      <CardHeader>
        <CardTitle>{t("team.settings.title")}</CardTitle>
      </CardHeader>
      <CardContent className="space-y-6">
        {isLeader && team.status !== "rejected" && (
          <div className="space-y-2">
            <Label>{t("mode.label")}</Label>
            <ModePicker value={team.mode} onChange={(mode) => mode !== team.mode && setPendingMode(mode)} />
            <p className="text-xs text-muted-foreground">{t("team.settings.modeHelp")}</p>
          </div>
        )}
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-destructive/30 p-3">
          <div className="space-y-0.5">
            <p className="text-sm font-medium">{t("team.settings.deleteTitle")}</p>
            <p className="text-xs text-muted-foreground">{team.is_virtual ? t("team.virtual.deleteHelp") : t("team.settings.deleteHelp")}</p>
          </div>
          <Button variant="destructive" onClick={() => setDeleting(true)}>
            <Trash2Icon />
            {t("team.settings.delete")}
          </Button>
        </div>
      </CardContent>

      <ConfirmDialog
        open={pendingMode !== null}
        onOpenChange={(open) => !open && setPendingMode(null)}
        title={t("team.settings.modeTitle", { mode: pendingMode ? t(`mode.${pendingMode}.name`) : "" })}
        description={
          <>
            <p>{pendingMode ? t(`mode.${pendingMode}.description`) : ""}</p>
            {lost > 0 && <p className="font-medium text-destructive">{t("team.settings.modeLoss", { count: lost })}</p>}
          </>
        }
        confirmLabel={t("team.settings.modeConfirm")}
        destructive={lost > 0}
        onConfirm={changeMode}
      />
      <ConfirmDialog
        open={deleting}
        onOpenChange={setDeleting}
        title={t("team.settings.deleteConfirmTitle", { team: team.name })}
        description={<p>{t("team.settings.deleteConfirmText")}</p>}
        confirmLabel={t("team.settings.delete")}
        destructive
        onConfirm={deleteTeam}
      />
    </Card>
  );
}

function StatusNotice({ detail }: { detail: TeamDetail }) {
  const { t } = useTranslation();
  const { team } = detail;
  if (team.status === "active") return null;
  const note: ReactNode = team.decision_note ? <p className="mt-1">{t("team.notice.reason", { note: team.decision_note })}</p> : null;
  return (
    <Alert variant={team.status === "rejected" ? "destructive" : "default"}>
      <AlertTitle>{t(`team.notice.${team.status}.title`)}</AlertTitle>
      <AlertDescription>
        {t(`team.notice.${team.status}.text`)}
        {team.status !== "pending" && note}
      </AlertDescription>
    </Alert>
  );
}

/** One tab of a team's page: what it holds, said in a word, and what waits there for the viewer. */
interface TeamTab {
  id: string;
  icon: ReactNode;
  label: string;
  /** Something to answer there, counted next to the label. */
  waiting?: { count: number; label: string };
  content: ReactNode;
}

/**
 * The page of a team, one thing at a time: its TAK accesses first, then its events, its video
 * streams, its maps, its files, its members and its settings, each under its own tab. A tab is
 * there only when the viewer has something to see in it, and the one open is in the address, so
 * a page that leads back here (an event's) reopens it.
 */
function TeamTabs({ detail, me, reload }: { detail: TeamDetail; me: Me; reload: Reload }) {
  const { t } = useTranslation();
  const [params, setParams] = useSearchParams();
  const { team, permissions } = detail;
  const active = team.status === "active";
  const isMember = detail.my_role !== null;
  // Nobody is a member of a virtual team: the administrators hold its one access.
  const holdsAccesses = isMember || (team.is_virtual && permissions.create_shared_access);
  const showsEvents = active || team.status === "suspended";
  // An invitation waits for an answer under a tab that may be closed: it is counted on the tab.
  const events = useQuery({ queryKey: ["team-events", team.id], queryFn: () => api.teamEvents(team.id), enabled: showsEvents, refetchInterval: 30_000 });
  const invitations = events.data?.events.filter((event) => event.relation === "invited").length ?? 0;

  const tabs: TeamTab[] = [];
  if (active && (holdsAccesses || permissions.view_devices)) {
    tabs.push({
      id: "access",
      icon: <KeyRoundIcon />,
      label: t("team.tabs.access"),
      content: (
        <>
          {holdsAccesses && <AccessSection detail={detail} me={me} reload={reload} />}
          {permissions.view_devices && <TeamDevicesSection teamId={team.id} shared={team.mode === "shared"} />}
        </>
      ),
    });
  }
  if (showsEvents) {
    tabs.push({
      id: "events",
      icon: <CalendarClockIcon />,
      label: t("team.tabs.events"),
      waiting: invitations > 0 ? { count: invitations, label: t("team.tabs.invitations", { count: invitations }) } : undefined,
      content: <EventsSection team={team} isMember={isMember} />,
    });
  }
  // A virtual team only holds its access: no video stream, no map of its own, no member.
  if (active && !team.is_virtual) {
    tabs.push({ id: "video", icon: <VideoIcon />, label: t("team.tabs.video"), content: <VideoSection team={team} /> });
    tabs.push({ id: "maps", icon: <MapIcon />, label: t("team.tabs.maps"), content: <MapsSection team={team} /> });
  }
  if (active && isMember) {
    tabs.push({ id: "files", icon: <FolderIcon />, label: t("team.tabs.files"), content: <FilesSection team={team} /> });
  }
  if (!team.is_virtual) {
    tabs.push({ id: "members", icon: <UsersIcon />, label: t("team.tabs.members"), content: <MembersSection detail={detail} me={me} reload={reload} /> });
  }
  if (permissions.manage_team) {
    tabs.push({ id: "settings", icon: <SettingsIcon />, label: t("team.tabs.settings"), content: <SettingsSection detail={detail} reload={reload} /> });
  }

  // A tab the address names and the viewer does not have (the team was suspended since): the first one.
  const open = tabs.find((tab) => tab.id === params.get("tab")) ?? tabs[0];
  return (
    <Tabs value={open.id} onValueChange={(next) => setParams(next === tabs[0].id ? {} : { tab: String(next) }, { replace: true })}>
      {/* On a phone the tabs are wider than the screen: the row scrolls, the page does not. */}
      <div className="-mx-4 overflow-x-auto px-4 pb-1">
        <TabsList aria-label={t("team.tabs.label", { team: team.name })}>
          {tabs.map((tab) => (
            <TabsTrigger key={tab.id} value={tab.id} className="px-2.5">
              {tab.icon}
              {tab.label}
              {tab.waiting && (
                <span className="rounded-full bg-primary px-1.5 text-xs leading-5 font-semibold text-primary-foreground tabular-nums" aria-label={tab.waiting.label}>
                  {tab.waiting.count}
                </span>
              )}
            </TabsTrigger>
          ))}
        </TabsList>
      </div>
      {tabs.map((tab) => (
        <TabsContent key={tab.id} value={tab.id} className="space-y-6 pt-3">
          {tab.content}
        </TabsContent>
      ))}
    </Tabs>
  );
}

/** A team: who it is and where it stands, then its tabs. */
export function TeamPage({ me }: { me: Me }) {
  const { t } = useTranslation();
  const { id = "" } = useParams();
  const queryClient = useQueryClient();
  const errorText = useErrorText();
  const query = useQuery({ queryKey: ["team", id], queryFn: () => api.team(id), retry: false });
  const reload: Reload = () =>
    Promise.all([queryClient.invalidateQueries({ queryKey: ["team", id] }), queryClient.invalidateQueries({ queryKey: ["me"] })]);

  // A virtual team is in nobody's list of teams: it is reached from the administration area.
  const fromAdmin = query.data?.team.is_virtual ?? false;
  const back = (
    <Link to={fromAdmin ? "/admin" : "/"} className="mb-4 inline-flex items-center gap-1 text-sm text-muted-foreground hover:text-foreground">
      <ArrowLeftIcon className="size-4" />
      {fromAdmin ? t("nav.admin") : t("nav.teams")}
    </Link>
  );
  if (query.isPending) {
    return <p className="text-sm text-muted-foreground">{t("common.loading")}</p>;
  }
  if (query.isError) {
    const missing = query.error instanceof ApiError && query.error.status === 404;
    return (
      <>
        {back}
        <Alert variant="destructive">
          <AlertDescription>{missing ? t("team.notFound") : errorText(query.error)}</AlertDescription>
        </Alert>
      </>
    );
  }

  const detail = query.data;
  const { team } = detail;
  return (
    <>
      {back}
      <PageHeader
        title={team.name}
        description={
          <span className="flex flex-wrap items-center gap-1.5">
            <StatusBadge status={team.status} />
            {detail.my_role && <RoleBadge role={detail.my_role} />}
            {team.is_virtual ? <VirtualBadge /> : <ModeBadge mode={team.mode} />}
            <span>{t("team.channel", { slug: team.slug })}</span>
          </span>
        }
      />
      <div className="space-y-6">
        <StatusNotice detail={detail} />
        {team.is_virtual && (
          <Alert>
            <AlertTitle>{t("team.virtual.title")}</AlertTitle>
            <AlertDescription>{t("team.virtual.text")}</AlertDescription>
          </Alert>
        )}
        <TeamTabs detail={detail} me={me} reload={reload} />
      </div>
    </>
  );
}
