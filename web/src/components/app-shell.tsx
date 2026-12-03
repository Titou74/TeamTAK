import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ActivityIcon, ExternalLinkIcon, LogOutIcon, ShieldCheckIcon, UserIcon, UsersIcon } from "lucide-react";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, NavLink, useNavigate } from "react-router-dom";

import { LanguageSwitcher } from "@/components/language-switcher";
import { SiteFooter } from "@/components/site-footer";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { api } from "@/lib/api";
import { useNotifyError, usePublicConfig } from "@/lib/hooks";
import type { Me } from "@/lib/types";
import { cn } from "@/lib/utils";

/** Logo and name, with under it, small, the name an administrator gave this server. */
export function Brand() {
  const { t } = useTranslation();
  const serverName = usePublicConfig().data?.server_name;
  // Never narrower than the logo and "TeamTAK": the server's name gives way first.
  return (
    <Link to="/" className="flex min-w-28 shrink items-center gap-2">
      <span className="grid size-7 shrink-0 place-items-center rounded-md bg-primary text-primary-foreground">
        <ShieldCheckIcon className="size-4" />
      </span>
      <span className="flex min-w-0 flex-col leading-tight">
        <span className="font-semibold tracking-tight whitespace-nowrap">{t("app.name")}</span>
        {serverName && (
          <span className="max-w-40 truncate text-xs text-muted-foreground" title={serverName}>
            {serverName}
          </span>
        )}
      </span>
    </Link>
  );
}

/** The look of a destination of the navigation, a page of the platform or a link out of it. */
const navItemClass =
  "flex items-center gap-1.5 rounded-md px-2.5 py-1.5 text-sm font-medium text-muted-foreground transition-colors hover:bg-accent/60 hover:text-foreground max-sm:whitespace-nowrap lg:whitespace-nowrap pointer-coarse:min-h-11";

function NavItem({ to, children }: { to: string; children: ReactNode }) {
  return (
    <NavLink
      to={to}
      end={to === "/"}
      className={({ isActive }) =>
cn(navItemClass, isActive && "bg-accent text-foreground hover:bg-accent")
      }
    >
      {children}
    </NavLink>
  );
}

/** Link to the monitoring, with the number of open alerts when there are some. */
function MonitoringNavItem() {
  const { t } = useTranslation();
  const query = useQuery({ queryKey: ["admin", "alerts-summary"], queryFn: api.alertsSummary, refetchInterval: 60_000, retry: false });
  const summary = query.data;
  const serious = summary ? summary.critical + summary.warning : 0;
  return (
    <NavItem to="/monitoring">
      <ActivityIcon className="size-4" />
      {t("nav.monitoring")}
      {summary && summary.open > 0 && (
        <span
          className={cn("rounded-full px-1.5 text-xs tabular-nums", serious > 0 ? "bg-destructive text-destructive-foreground" : "bg-foreground/15 text-foreground")}
          aria-label={t("nav.openAlerts", { count: summary.open })}
        >
          {summary.open}
        </span>
      )}
    </NavItem>
  );
}

/** Page frame of the signed-in area: brand, navigation, language, account menu. */
export function AppShell({ me, children }: { me: Me; children: ReactNode }) {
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
    <div className="flex min-h-svh flex-col">
      <header className="sticky top-0 z-40 border-b bg-background/90 backdrop-blur">
        {/* On a phone an administrator's destinations take a second row, which scrolls sideways. */}
        <div className="mx-auto flex max-w-5xl flex-wrap items-center gap-x-2 px-4 sm:flex-nowrap sm:gap-x-4">
          <div className={cn("flex h-14 min-w-0 items-center", me.account.is_admin && "max-sm:flex-1")}>
            <Brand />
          </div>
          <nav
            className={cn(
              "flex items-center gap-1 sm:flex-1",
              me.account.is_admin ? "max-sm:order-last max-sm:basis-full max-sm:overflow-x-auto max-sm:pb-2 max-sm:[scrollbar-width:none]" : "flex-1",
            )}
            aria-label={t("nav.main")}
          >
            <NavItem to="/">
              <UsersIcon className="size-4" />
              {t("nav.teams")}
            </NavItem>
            {me.account.is_admin && (
              <NavItem to="/admin">
                <ShieldCheckIcon className="size-4" />
                {t("nav.admin")}
              </NavItem>
            )}
            {me.account.is_admin && <MonitoringNavItem />}
            {me.account.is_admin && me.tak_admin_url && (
              <a
                href={me.tak_admin_url}
                target="_blank"
                rel="noopener"
                title={t("nav.takAdminHint")}
                className={navItemClass}
              >
                <ExternalLinkIcon className="size-4" />
                {t("nav.takAdmin")}
              </a>
            )}
          </nav>
          <LanguageSwitcher compact />
          <DropdownMenu>
            <DropdownMenuTrigger render={<Button variant="outline" size="sm" aria-label={t("nav.menu")} />}>
              <UserIcon />
              <span className="hidden max-w-44 truncate sm:inline">{me.account.display_name || me.account.email}</span>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="min-w-48">
              <div className="truncate px-1.5 py-1 text-xs text-muted-foreground">{me.account.email}</div>
              <DropdownMenuSeparator />
              <DropdownMenuItem onClick={() => navigate("/profile")}>
                <UserIcon />
                {t("nav.profile")}
              </DropdownMenuItem>
              <DropdownMenuItem onClick={() => void signOut()}>
                <LogOutIcon />
                {t("nav.signOut")}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </header>
      <main className="mx-auto w-full max-w-5xl flex-1 px-4 py-8">{children}</main>
      <SiteFooter />
    </div>
  );
}

/** Title block of a page. */
export function PageHeader({ title, description, actions }: { title: ReactNode; description?: ReactNode; actions?: ReactNode }) {
  return (
    <div className="mb-6 flex flex-wrap items-start justify-between gap-3">
      <div className="space-y-1">
        <h1 className="text-2xl font-semibold tracking-tight">{title}</h1>
        {description && <p className="max-w-2xl text-sm text-muted-foreground">{description}</p>}
      </div>
      {actions && <div className="flex items-center gap-2">{actions}</div>}
    </div>
  );
}
