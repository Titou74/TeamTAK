import { useQueryClient } from "@tanstack/react-query";
import { ActivityIcon, ExternalLinkIcon, GlobeIcon, HouseIcon, LogOutIcon, RadioTowerIcon, ShieldCheckIcon, UserIcon, UsersIcon, type LucideIcon } from "lucide-react";
import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, NavLink, useLocation, useNavigate } from "react-router-dom";

import { CloudTakDialog } from "@/components/cloudtak-dialog";
import { LanguageSwitcher } from "@/components/language-switcher";
import { SiteFooter } from "@/components/site-footer";
import { TeamMark } from "@/components/team-mark";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { WaitingCount } from "@/components/waiting-list";
import { api } from "@/lib/api";
import { useNotifyError, useOverview, usePublicConfig } from "@/lib/hooks";
import type { Me } from "@/lib/types";
import { cn } from "@/lib/utils";

/** Logo and name, with under it, small, the name an administrator gave this server. On the rail's green. */
export function Brand() {
  const { t } = useTranslation();
  const serverName = usePublicConfig().data?.server_name;
  // Never narrower than the logo and "TeamTAK": the server's name gives way first.
  return (
    <Link to="/" className="flex min-w-28 shrink items-center gap-2.5 rounded-sm text-white focus-visible:outline-white">
      <ShieldCheckIcon aria-hidden className="size-6 shrink-0" />
      <span className="flex min-w-0 flex-col">
        <span className="text-lg leading-tight font-extrabold whitespace-nowrap">{t("app.name")}</span>
        {serverName && (
          <span className="truncate text-xs text-rail-muted" title={serverName}>
            {serverName}
          </span>
        )}
      </span>
    </Link>
  );
}

/** The bar of the pages seen before the menu exists: the sign-in, and the terms of use. */
export function BrandBar() {
  return (
    <header className="flex min-h-14 items-center justify-between gap-3 bg-rail px-4 py-2">
      <Brand />
      <LanguageSwitcher className={onRail} />
    </header>
  );
}

/** A quiet button laid on the rail's green. */
const onRail = "text-rail-foreground hover:bg-white/10 aria-expanded:bg-white/10 focus-visible:ring-white focus-visible:ring-offset-rail";

const railItem =
  "flex min-h-10.5 w-full items-center gap-2.5 rounded-md px-2.5 text-left text-sm font-semibold text-rail-foreground outline-none transition-colors hover:bg-white/10 focus-visible:ring-2 focus-visible:ring-white pointer-coarse:min-h-11";
const barItem =
  "relative flex min-h-13 min-w-0 flex-1 flex-col items-center justify-center gap-0.5 rounded-md text-xs font-semibold text-muted-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring";

/** What the counts of the menu say. */
interface Counts {
  todos: number;
  requests: number;
  alerts: number;
  /** One of the alerts is more than a piece of news. */
  serious: boolean;
}

/** A page of the menu: in the rail on a computer, in the bar at the bottom on a phone. */
interface Destination {
  to: string;
  icon: LucideIcon;
  label: string;
  /** Where the full name does not fit. */
  short?: string;
  count?: { value: number; tone: "alarm" | "call"; label: string };
}

function useDestinations(me: Me, counts: Counts): { home: Destination; platform: Destination[] } {
  const { t } = useTranslation();
  const home: Destination = {
    to: "/",
    icon: HouseIcon,
    label: t("nav.home"),
    count: counts.todos > 0 ? { value: counts.todos, tone: "call", label: t("nav.waiting", { count: counts.todos }) } : undefined,
  };
  if (!me.account.is_admin) return { home, platform: [] };
  return {
    home,
    platform: [
      {
        to: "/admin",
        icon: ShieldCheckIcon,
        label: t("nav.admin"),
        short: t("nav.adminShort"),
        count: counts.requests > 0 ? { value: counts.requests, tone: "call", label: t("nav.requests", { count: counts.requests }) } : undefined,
      },
      {
        to: "/monitoring",
        icon: ActivityIcon,
        label: t("nav.monitoring"),
        count: counts.alerts > 0 ? { value: counts.alerts, tone: counts.serious ? "alarm" : "call", label: t("nav.openAlerts", { count: counts.alerts }) } : undefined,
      },
    ],
  };
}

function RailLink({ to, icon: Icon, label, count }: Destination) {
  return (
    <NavLink to={to} end={to === "/"} className={({ isActive }) => cn(railItem, isActive && "bg-white text-rail hover:bg-white")}>
      <Icon aria-hidden className="size-4.5 shrink-0" />
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {count && <WaitingCount count={count.value} tone={count.tone} label={count.label} />}
    </NavLink>
  );
}

function RailGroup({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="space-y-0.5 pt-4">
      <p className="px-2.5 pb-1 text-xs font-semibold text-rail-muted">{title}</p>
      {children}
    </div>
  );
}

/** The account: its address, its profile, and the way out. */
function AccountMenu({ me, className, children, side }: { me: Me; className: string; children: ReactNode; side: "top" | "bottom" }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const notifyError = useNotifyError();

  async function signOut() {
    try {
      await api.logout();
      navigate("/");
      // Back to the sign-in page, and nothing of the account stays in memory.
      queryClient.setQueryData(["me"], null);
      queryClient.removeQueries({ predicate: (query) => query.queryKey[0] !== "me" });
    } catch (e) {
      notifyError(e);
    }
  }

  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button variant="ghost" size="sm" className={className} aria-label={t("nav.menu")} />}>{children}</DropdownMenuTrigger>
      <DropdownMenuContent align="end" side={side} className="w-auto min-w-52">
        <div className="truncate px-1.5 py-1 text-xs text-muted-foreground">{me.account.email}</div>
        <DropdownMenuSeparator />
        <DropdownMenuItem onClick={() => navigate("/profile")}>
          <UserIcon />
          {t("nav.profile")}
        </DropdownMenuItem>
        {/* In the rail it has its own line; there is no rail on a phone. */}
        {me.tak_admin_url && (
          <DropdownMenuItem className="lg:hidden" render={<a href={me.tak_admin_url} target="_blank" rel="noopener" title={t("nav.takAdminHint")} />}>
            <ExternalLinkIcon />
            {t("nav.takAdmin")}
          </DropdownMenuItem>
        )}
        <DropdownMenuItem onClick={() => void signOut()}>
          <LogOutIcon />
          {t("nav.signOut")}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** The menu of a computer: a green column, with the person's teams one click away. */
function Rail({ me, home, platform, onCloudTak }: { me: Me; home: Destination; platform: Destination[]; onCloudTak?: () => void }) {
  const { t } = useTranslation();
  return (
    <aside className="fixed inset-y-0 left-0 z-40 hidden w-62 flex-col bg-rail px-3.5 pt-5 pb-3.5 lg:flex">
      <div className="px-2.5 pb-4">
        <Brand />
      </div>
      <nav className="-mx-1 min-h-0 flex-1 space-y-0.5 overflow-y-auto px-1 pb-4 [scrollbar-color:rgb(255_255_255/30%)_transparent]" aria-label={t("nav.main")}>
        <RailLink {...home} />
        {onCloudTak && (
          <button type="button" aria-haspopup="dialog" className={railItem} onClick={onCloudTak}>
            <GlobeIcon aria-hidden className="size-4.5 shrink-0" />
            <span className="flex-1">{t("access.tabs.cloudtak")}</span>
            <ExternalLinkIcon aria-hidden className="size-4 shrink-0 text-rail-muted" />
          </button>
        )}
        {me.teams.length > 0 && (
          <RailGroup title={t("nav.teams")}>
            {me.teams.map((team) => (
              <NavLink key={team.id} to={`/teams/${team.id}`} className={({ isActive }) => cn(railItem, isActive && "bg-white text-rail hover:bg-white")}>
                <TeamMark name={team.name} className="size-5.5" />
                <span className="min-w-0 flex-1 truncate">{team.name}</span>
              </NavLink>
            ))}
          </RailGroup>
        )}
        {platform.length > 0 && (
          <RailGroup title={t("nav.platform")}>
            {platform.map((destination) => (
              <RailLink key={destination.to} {...destination} />
            ))}
            {me.tak_admin_url && (
              <a href={me.tak_admin_url} target="_blank" rel="noopener" title={t("nav.takAdminHint")} className={railItem}>
                <RadioTowerIcon aria-hidden className="size-4.5 shrink-0" />
                <span className="flex-1">{t("nav.takAdmin")}</span>
                <ExternalLinkIcon aria-hidden className="size-4 shrink-0 text-rail-muted" />
              </a>
            )}
          </RailGroup>
        )}
      </nav>
      <div className="flex items-center gap-1 border-t border-white/15 pt-2.5">
        <AccountMenu me={me} side="top" className={cn(onRail, "min-w-0 flex-1 shrink justify-start px-2.5")}>
          <UserIcon />
          <span className="truncate">{me.account.display_name || me.account.email}</span>
        </AccountMenu>
        <LanguageSwitcher iconOnly className={onRail} />
      </div>
    </aside>
  );
}

/** The menu of a phone, under the thumb. */
function BottomBar({ me, home, platform, onCloudTak }: { me: Me; home: Destination; platform: Destination[]; onCloudTak?: () => void }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const inTeam = useLocation().pathname.startsWith("/teams/");
  const link = ({ to, icon: Icon, label, short, count }: Destination) => (
    <NavLink key={to} to={to} end={to === "/"} className={({ isActive }) => cn(barItem, isActive && "text-primary")} aria-label={count ? `${label}, ${count.label}` : label}>
      <span className="relative">
        <Icon aria-hidden className="size-5.5" />
        {count && <WaitingCount count={count.value} tone={count.tone} label={count.label} className="absolute -top-1.5 left-3.5 h-4.5 min-w-4.5 px-1" />}
      </span>
      <span className="max-w-full truncate">{short ?? label}</span>
    </NavLink>
  );
  const teamsLabel = (
    <>
      <UsersIcon aria-hidden className="size-5.5" />
      <span className="max-w-full truncate">{t("nav.teamsShort")}</span>
    </>
  );
  const profile: Destination = { to: "/profile", icon: UserIcon, label: t("nav.profile") };
  // The profile is in the account's menu too: it takes a place here only when one is left.
  const places = 1 + (me.teams.length > 0 ? 1 : 0) + (onCloudTak ? 1 : 0) + platform.length;
  return (
    <nav
      className="fixed inset-x-0 bottom-0 z-40 flex border-t bg-card px-1 pt-1 pb-[max(0.25rem,env(safe-area-inset-bottom))] lg:hidden"
      aria-label={t("nav.main")}
    >
      {link(home)}
      {me.teams.length === 1 && (
        <NavLink to={`/teams/${me.teams[0].id}`} className={({ isActive }) => cn(barItem, isActive && "text-primary")}>
          {teamsLabel}
        </NavLink>
      )}
      {me.teams.length > 1 && (
        <DropdownMenu>
          <DropdownMenuTrigger render={<button type="button" className={cn(barItem, inTeam && "text-primary")} />}>{teamsLabel}</DropdownMenuTrigger>
          <DropdownMenuContent side="top" className="w-auto max-w-[calc(100vw-1rem)] min-w-56">
            {me.teams.map((team) => (
              <DropdownMenuItem key={team.id} onClick={() => navigate(`/teams/${team.id}`)}>
                <TeamMark name={team.name} className="size-6" />
                <span className="truncate">{team.name}</span>
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      )}
      {onCloudTak && (
        <button type="button" aria-haspopup="dialog" className={barItem} onClick={onCloudTak}>
          <GlobeIcon aria-hidden className="size-5.5" />
          <span className="max-w-full truncate">{t("access.tabs.cloudtak")}</span>
        </button>
      )}
      {platform.map(link)}
      {places < 5 && link(profile)}
    </nav>
  );
}

/** Page frame of the signed-in area: the menu, in a column or at the bottom of a phone, and the page. */
export function AppShell({ me, children }: { me: Me; children: ReactNode }) {
  const [cloudTakOpen, setCloudTakOpen] = useState(false);
  const { todos } = useOverview(me);
  const alerts = todos.flatMap((todo) => (todo.kind === "alert" ? [todo.alert] : []));
  const { home, platform } = useDestinations(me, {
    todos: todos.length,
    requests: todos.filter((todo) => todo.kind === "teamRequest").length,
    alerts: alerts.length,
    serious: alerts.some((alert) => alert.severity === "critical"),
  });
  // Before it opens, CloudTAK's dialog says which username and password it asks for.
  const onCloudTak = me.cloudtak_url ? () => setCloudTakOpen(true) : undefined;

  return (
    <div className="flex min-h-svh flex-col lg:pl-62">
      <Rail me={me} home={home} platform={platform} onCloudTak={onCloudTak} />
      <header className="sticky top-0 z-40 flex min-h-14 items-center justify-between gap-2 bg-rail px-4 py-1.5 lg:hidden">
        <Brand />
        <div className="flex shrink-0 items-center">
          <LanguageSwitcher iconOnly className={onRail} />
          <AccountMenu me={me} side="bottom" className={onRail}>
            <UserIcon className="size-5" />
          </AccountMenu>
        </div>
      </header>
      <main className="mx-auto w-full max-w-6xl flex-1 px-4 py-5 sm:px-6 sm:py-8 lg:px-10">{children}</main>
      <div className="max-lg:pb-16">
        <SiteFooter />
      </div>
      <BottomBar me={me} home={home} platform={platform} onCloudTak={onCloudTak} />
      {me.cloudtak_url && <CloudTakDialog open={cloudTakOpen} onOpenChange={setCloudTakOpen} url={me.cloudtak_url} teams={me.teams} />}
    </div>
  );
}

/** Title block of a page. */
export function PageHeader({ title, mark, description, actions }: { title: ReactNode; /** The mark of the team the page is about. */ mark?: ReactNode; description?: ReactNode; actions?: ReactNode }) {
  return (
    <div className="mb-5 flex flex-wrap items-start justify-between gap-x-6 gap-y-3 sm:mb-6">
      <div className="flex min-w-0 items-center gap-3.5 sm:gap-5">
        {mark}
        <div className="min-w-0 space-y-1">
          <h1 className="text-[1.75rem] leading-tight font-extrabold tracking-tight wrap-anywhere sm:text-[2.125rem]">{title}</h1>
          {description && <div className="max-w-3xl text-sm text-muted-foreground">{description}</div>}
        </div>
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
    </div>
  );
}
