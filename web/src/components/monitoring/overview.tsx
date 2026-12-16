import { ArchiveIcon, ChevronRightIcon, CircleArrowUpIcon, CircleCheckIcon, TriangleAlertIcon } from "lucide-react";
import { type ReactNode, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { toast } from "sonner";

import { Section } from "@/components/section";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button, buttonVariants } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { WaitingItem, WaitingList } from "@/components/waiting-list";
import { api } from "@/lib/api";
import { formatBytes, formatDate, formatDateTime, formatDateTimeRange, formatDuration, formatList, formatNumber, formatPercent, formatRelative } from "@/lib/format";
import { useNotifyError } from "@/lib/hooks";
import type { Alert as AlertData, Certificate, Monitoring, Snapshot } from "@/lib/monitoring-types";
import { byServiceGroup } from "@/lib/service-groups";

import { useBackupNow } from "./backups";
import { canUpdateImage, ReleaseDialog, RunningCount, useServiceActions, useServiceRole } from "./services";
import { Command, Field, Meter, ResolvedBadge, State, StateDot, useAlertText } from "./shared";

/** Thresholds used to colour the gauges; the alerts themselves follow the settings. */
const DISK_WARN = 90;
const MEMORY_WARN = 92;
const CPU_WARN = 95;

// Commands shown to the administrator, to run over SSH. The platform never runs them.
const APT_UPGRADE = "sudo apt update && sudo apt full-upgrade";
const REBOOT = "sudo reboot";
const UPGRADE_TAK = "sudo ./install.sh --upgrade-tak";
const START_AGENT = "cd deploy && docker compose up -d agent && docker compose logs --tail 20 agent";

/** An alert resolved this recently is shown without having to unfold the list. */
const RECENTLY_RESOLVED_MS = 24 * 3600 * 1000;

/** The way to another tab of the monitoring, beside a title. */
function More({ tab, children }: { tab: string; children: ReactNode }) {
  return (
    <Link to={`/monitoring?tab=${tab}`} className="inline-flex items-center gap-1 rounded-sm text-sm font-semibold text-primary hover:underline">
      {children}
      <ChevronRightIcon aria-hidden className="size-4" />
    </Link>
  );
}

/** What calls for the administrator: the open alerts and the updates to make, each with what can be done from here. */
function AttentionSection({ data, reload }: { data: Monitoring; reload: () => Promise<unknown> }) {
  const { t } = useTranslation();
  const alertText = useAlertText();
  const roleOf = useServiceRole();
  const { askUpdate, dialogs } = useServiceActions(reload);
  const backup = useBackupNow(data);
  const [releaseOpen, setReleaseOpen] = useState(false);
  const { open, resolved } = data.alerts;
  const release = data.snapshot?.platform.release;
  const newRelease = release?.status === "update_available" && release.latest ? release.latest : null;
  // The new TeamTAK has a line of its own below, with or without its alert.
  const alerts = open.filter((alert) => alert.kind !== "teamtak_update" || !newRelease);
  const images = data.snapshot?.agent.status === "ok" ? data.snapshot.services.services.filter(canUpdateImage) : [];

  const action = (alert: AlertData) => {
    if (alert.kind === "backup_failed" || alert.kind === "backup_stale") {
      return (
        <Button disabled={!backup.possible} onClick={backup.ask}>
          <ArchiveIcon />
          {backup.label}
        </Button>
      );
    }
    if (alert.kind.startsWith("service_")) {
      return (
        <Link to="/monitoring?tab=services" className={buttonVariants({ variant: "outline" })}>
          {t("monitoring.services.see")}
        </Link>
      );
    }
    return null;
  };

  // A resolved alert says so first, in green: its sentence describes the problem as it was.
  const resolvedRow = (alert: AlertData) => {
    const resolvedAt = alert.resolved_at ?? alert.last_seen_at;
    return (
      <li key={alert.id} className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5 py-2">
        <ResolvedBadge />
        <span className="text-muted-foreground">{alertText(alert)}</span>
        <span className="text-xs text-muted-foreground" title={formatDateTimeRange(alert.raised_at, resolvedAt)}>
          {t("alerts.resolvedAfter", { when: formatRelative(resolvedAt), duration: formatDuration(alert.raised_at, resolvedAt) })}
        </span>
      </li>
    );
  };
  // Measured from the platform's last look, which the page refreshes.
  const lookedAt = data.snapshot ? new Date(data.snapshot.collected_at).getTime() : null;
  const recentlyResolved =
    lookedAt !== null && resolved.some((alert) => alert.resolved_at && lookedAt - new Date(alert.resolved_at).getTime() < RECENTLY_RESOLVED_MS);
  const channels = [
    data.notifications.emails ? t("alerts.channels.email") : t("alerts.channels.emailOff"),
    ...(data.notifications.webhook_set ? [data.notifications.webhook_last?.ok === false ? t("alerts.channels.webhookFailing") : t("alerts.channels.webhook")] : []),
  ];
  const nothing = alerts.length + images.length === 0 && !newRelease;
  return (
    <section className="space-y-3" aria-label={t("alerts.title", { count: open.length })}>
      {nothing ? (
        <p className="flex items-center gap-2 text-base font-semibold text-success">
          <CircleCheckIcon aria-hidden className="size-5" />
          {t("alerts.none")}
        </p>
      ) : (
        <WaitingList>
          {alerts.map((alert) => (
            <WaitingItem
              key={alert.id}
              icon={alert.kind.endsWith("_update") || alert.kind === "security_updates" ? CircleArrowUpIcon : TriangleAlertIcon}
              tone={alert.severity === "critical" ? "alarm" : "call"}
              title={alertText(alert)}
              text={
                <span title={formatDateTime(alert.raised_at)}>
                  {t(`alerts.severity.${alert.severity}`)}, {t("alerts.since", { when: formatRelative(alert.raised_at) })}
                </span>
              }
            >
              {action(alert)}
            </WaitingItem>
          ))}
          {release && newRelease && (
            <WaitingItem
              icon={CircleArrowUpIcon}
              tone="call"
              title={t("monitoring.release.updateTitle", { version: newRelease.version })}
              text={t("monitoring.release.installedIs", { version: release.installed })}
            >
              <Button variant="outline" onClick={() => setReleaseOpen(true)}>
                {t("monitoring.services.updateImage")}
              </Button>
            </WaitingItem>
          )}
          {images.map((service) => (
            <WaitingItem
              key={service.service}
              icon={CircleArrowUpIcon}
              tone="call"
              title={t("monitoring.services.newerImage", { service: service.service })}
              text={[roleOf(service.service), service.image].filter(Boolean).join(", ")}
            >
              <Button variant="outline" onClick={() => askUpdate(service)}>
                {t("monitoring.services.updateImage")}
              </Button>
            </WaitingItem>
          ))}
        </WaitingList>
      )}
      <details className="text-sm" open={recentlyResolved}>
        <summary className="w-fit cursor-pointer rounded-sm text-muted-foreground">
          {resolved.length > 0 ? t("alerts.resolvedTitle", { count: resolved.length }) : t("alerts.howTitle")}
        </summary>
        {resolved.length > 0 && <ul className="mt-1 divide-y">{resolved.map(resolvedRow)}</ul>}
        <p className="mt-2 text-xs text-muted-foreground">
          {formatList(channels)}. {t("alerts.reminder", { count: data.notifications.reminder_hours })}
        </p>
      </details>
      {dialogs}
      {backup.dialog}
      {release && <ReleaseDialog release={release} open={releaseOpen} onOpenChange={setReleaseOpen} />}
    </section>
  );
}

/** A share of something the server has, with what is left of it. */
function Gauge({ label, percent, warnAt, text }: { label: string; percent: number; warnAt: number; text?: ReactNode }) {
  return (
    <div className="space-y-1">
      <div className="flex items-baseline justify-between gap-3">
        <span>{label}</span>
        <span className="font-bold tabular-nums">{formatPercent(percent)}</span>
      </div>
      <Meter percent={percent} warnAt={warnAt} label={label} />
      {text && <p className="text-xs text-muted-foreground">{text}</p>}
    </div>
  );
}

function HostSection({ snapshot }: { snapshot: Snapshot }) {
  const { t, i18n } = useTranslation();
  const host = snapshot.host;
  if (!host) return null;
  const memory = host.memory;
  const memoryUsed = memory ? ((memory.total_bytes - memory.available_bytes) / memory.total_bytes) * 100 : null;
  const swapUsed = memory && memory.swap_total_bytes > 0 ? ((memory.swap_total_bytes - memory.swap_free_bytes) / memory.swap_total_bytes) * 100 : null;
  const updates = host.updates;
  // Durations the agent measured, turned into dates from the moment it measured them.
  const measuredAt = new Date(snapshot.collected_at).getTime();
  const started = host.uptime_seconds === null ? null : new Date(measuredAt - host.uptime_seconds * 1000).toISOString();
  const listsAt = updates.lists_age_seconds === null ? null : new Date(measuredAt - updates.lists_age_seconds * 1000).toISOString();
  const diskName = (name: string) => (i18n.exists(`monitoring.host.disk.${name}`) ? t(`monitoring.host.disk.${name}`) : name);
  const load = [host.cpu.load1, host.cpu.load5, host.cpu.load15].map((v) => (v === null ? "–" : formatNumber(v))).join(" · ");
  return (
    <Section title={t("monitoring.host.title")} action={<More tab="history">{t("monitoring.host.seeHistory")}</More>}>
      <div className="space-y-4 text-sm">
        {host.disks.map((disk) => (
          <Gauge
            key={disk.name}
            label={t("monitoring.host.diskNamed", { name: diskName(disk.name) })}
            percent={disk.used_percent}
            warnAt={DISK_WARN}
            text={
              <>
                {t("monitoring.host.freeOf", { free: formatBytes(disk.available_bytes), total: formatBytes(disk.total_bytes) })}
                {disk.also.length > 0 && <> · {t("monitoring.host.alsoHolds", { list: formatList(disk.also.map(diskName)) })}</>}
              </>
            }
          />
        ))}
        {memory && memoryUsed !== null && (
          <Gauge
            label={t("monitoring.host.memory")}
            percent={memoryUsed}
            warnAt={MEMORY_WARN}
            text={t("monitoring.host.freeOf", { free: formatBytes(memory.available_bytes), total: formatBytes(memory.total_bytes) })}
          />
        )}
        {host.cpu.percent !== null && (
          <Gauge
            label={t("monitoring.host.cpu")}
            percent={host.cpu.percent}
            warnAt={CPU_WARN}
            text={host.cpu.cores !== null ? t("monitoring.host.cores", { count: host.cpu.cores }) : undefined}
          />
        )}
        <dl>
          <Field label={t("monitoring.host.system")}>
            <span translate="no">{[host.os.pretty_name, host.kernel].filter(Boolean).join(" · ")}</span>
          </Field>
          <Field label={t("monitoring.host.load")}>
            <span className="tabular-nums">{load}</span>
          </Field>
          <Field label={t("monitoring.host.swap")}>
            {swapUsed === null ? <span className="text-muted-foreground">{t("monitoring.host.noSwap")}</span> : formatPercent(swapUsed)}
          </Field>
          <Field label={t("monitoring.host.started")}>{started ? formatRelative(started) : t("monitoring.unknown")}</Field>
          <Field label={t("monitoring.host.clock")}>
            {host.clock.synchronized === null ? (
              t("monitoring.unknown")
            ) : (
              <State state={host.clock.synchronized ? "ok" : "warning"}>{host.clock.synchronized ? t("monitoring.host.clockOk") : t("monitoring.host.clockOff")}</State>
            )}
          </Field>
        </dl>
        <div className="space-y-2">
          <h3 className="font-semibold">{t("monitoring.updates.title")}</h3>
          {updates.manager === null ? (
            <p className="text-muted-foreground">{t("monitoring.updates.unknownSystem")}</p>
          ) : (
            <>
              <p className="flex flex-wrap items-center gap-x-3 gap-y-1">
                {updates.pending === null ? (
                  <span className="text-muted-foreground">{t("monitoring.updates.notRead")}</span>
                ) : updates.pending === 0 ? (
                  <State state="ok">{t("monitoring.updates.upToDate")}</State>
                ) : (
                  <span className="inline-flex items-center gap-1.5">
                    <StateDot state={updates.security ? "warning" : "unknown"} />
                    {t("monitoring.updates.pending", { count: updates.pending })}
                    {updates.security !== null && updates.security > 0 && <Badge variant="destructive">{t("monitoring.updates.security", { count: updates.security })}</Badge>}
                  </span>
                )}
                {updates.reboot_required === true && <Badge variant="destructive">{t("monitoring.updates.rebootRequired")}</Badge>}
                {updates.reboot_required === false && <span className="text-muted-foreground">{t("monitoring.updates.noReboot")}</span>}
              </p>
              {listsAt && (
                <p className="text-xs text-muted-foreground">
                  {t("monitoring.updates.listsAge", { when: formatRelative(listsAt) })}
                  {(updates.lists_age_seconds ?? 0) > 7 * 86400 && <> {t("monitoring.updates.listsStale")}</>}
                </p>
              )}
              {updates.error && (
                <p className="font-mono text-xs text-destructive" lang="en">
                  {updates.error}
                </p>
              )}
              {((updates.pending ?? 0) > 0 || updates.reboot_required) && (
                <div className="space-y-1.5">
                  <p className="text-xs text-muted-foreground">{t("monitoring.updates.howTo")}</p>
                  {(updates.pending ?? 0) > 0 && <Command label={t("monitoring.updates.commandLabel")}>{APT_UPGRADE}</Command>}
                  {updates.reboot_required && <Command label={t("monitoring.updates.rebootLabel")}>{REBOOT}</Command>}
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </Section>
  );
}

/** One line per group of services: whether they run, and the way to their tab. */
function ServicesSummary({ snapshot }: { snapshot: Snapshot }) {
  const { t } = useTranslation();
  if (snapshot.agent.status !== "ok") return null;
  return (
    <Section title={t("monitoring.services.title")} action={<More tab="services">{t("monitoring.services.see")}</More>}>
      <ul className="grid gap-x-6 gap-y-3 rounded-lg bg-card p-4 sm:grid-cols-3 sm:px-5">
        {byServiceGroup(snapshot.services.services, (service) => service.service).map(({ group, items }) => (
          <li key={group} className="space-y-0.5">
            <p className="text-sm font-bold">{t(`monitoring.services.group.${group}.title`)}</p>
            <RunningCount services={items} />
          </li>
        ))}
      </ul>
    </Section>
  );
}

function TakCard({ snapshot }: { snapshot: Snapshot }) {
  const { t, i18n } = useTranslation();
  const tak = snapshot.tak;
  const repository = snapshot.platform.release.repository;
  const devices = snapshot.devices;
  const unpublished = tak.ports.filter((port) => port.published === false).map((port) => port.port);
  const apiUnpublished = tak.ports.some((port) => port.role === "api" && port.published === false);
  return (
    <Section
        title={t("monitoring.tak.title")}
        description={<>
          {tak.version ? t("monitoring.tak.running", { version: tak.version }) : t("monitoring.tak.notAnswering")}
          {tak.api_ok && <> · {t("monitoring.tak.devices", { count: devices.identified })}</>}
          {tak.api_ok && devices.unidentified > 0 && <> · {t("monitoring.tak.unidentified", { count: devices.unidentified })}</>}
        </>}
      >
        <div className="space-y-4 text-sm">
        <ul className="divide-y border-y">
          {tak.ports.map((port) => (
            <li key={`${port.role}-${port.port}`} className="flex items-center gap-2.5 py-2">
              <span className="font-mono text-sm font-semibold tabular-nums">{port.port}</span>
              <span className="flex-1">{t(`monitoring.tak.port.${port.role}`)}</span>
              <State state={port.open ? "ok" : "bad"}>
                {port.open ? t("monitoring.tak.open") : port.published === false ? t("monitoring.tak.notPublished") : t("monitoring.tak.closed")}
              </State>
            </li>
          ))}
        </ul>
        {unpublished.length > 0 && (
          <p className="text-muted-foreground">
            {t("monitoring.tak.notPublishedHint", { ports: unpublished.join(", ") })}
            {apiUnpublished && <> {t("monitoring.tak.apiNotPublishedHint")}</>}
          </p>
        )}
        {tak.processes.length > 0 && (
          <div className="space-y-1.5">
            <h3 className="font-semibold">{t("monitoring.tak.processes")}</h3>
            <ul className="flex flex-wrap gap-x-4 gap-y-1">
              {tak.processes.map((process) => (
                <li key={process.name} className="inline-flex items-center gap-1.5">
                  <StateDot state={process.running ? "ok" : "bad"} />
                  {i18n.exists(`monitoring.tak.process.${process.name}`) ? t(`monitoring.tak.process.${process.name}`) : process.name}
                </li>
              ))}
            </ul>
          </div>
        )}
        {tak.processes_error && snapshot.agent.status === "ok" && <p className="text-muted-foreground">{t("monitoring.tak.processesUnknown")}</p>}

        <div className="space-y-2">
          <h3 className="font-semibold">{t("monitoring.tak.versionTitle")}</h3>
          <dl>
            <Field label={t("monitoring.tak.installed")}>
              <span translate="no">{tak.installed_version || tak.version || t("monitoring.unknown")}</span>
            </Field>
            <Field label={t("monitoring.tak.latestKnown")}>
              <span translate="no">{tak.latest_known_version || t("monitoring.tak.notRecorded")}</span>
            </Field>
            {tak.logs_bytes !== null && <Field label={t("monitoring.tak.logs")}>{formatBytes(tak.logs_bytes)}</Field>}
          </dl>
          {tak.newer_known && (
            <Alert>
              <TriangleAlertIcon />
              <AlertTitle>{t("monitoring.tak.newerTitle", { version: tak.latest_known_version })}</AlertTitle>
              <AlertDescription>{t("monitoring.tak.newerText")}</AlertDescription>
            </Alert>
          )}
          {tak.other_zip_versions.length > 0 && (
            <Alert>
              <TriangleAlertIcon />
              <AlertTitle>{t("monitoring.tak.zipTitle", { version: formatList(tak.other_zip_versions) })}</AlertTitle>
              <AlertDescription className="space-y-2">
                <p>{t("monitoring.tak.zipText")}</p>
                <Command label={t("monitoring.tak.upgradeLabel")}>{UPGRADE_TAK}</Command>
              </AlertDescription>
            </Alert>
          )}
          {tak.latest_known_error && (
            <p className="font-mono text-xs text-muted-foreground" lang="en">
              {tak.latest_known_error}
            </p>
          )}
          <p className="text-xs text-muted-foreground">
            {repository ? t("monitoring.tak.versionHelp", { repository }) : t("monitoring.tak.versionHelpOff")}
          </p>
        </div>
      </div>
      </Section>
  );
}

function ExpiryCell({ daysLeft, level }: { daysLeft: number; level: Certificate["level"] }) {
  const { t } = useTranslation();
  if (level === "expired") return <Badge variant="critical">{t("monitoring.certs.expired")}</Badge>;
  const text = t("monitoring.certs.daysLeft", { count: daysLeft });
  if (level === "critical") return <Badge variant="critical">{text}</Badge>;
  if (level === "warning") return <Badge variant="warning">{text}</Badge>;
  return <span className="text-muted-foreground">{text}</span>;
}

function CertificatesCard({ snapshot }: { snapshot: Snapshot }) {
  const { t } = useTranslation();
  const clients = snapshot.client_certificates;
  const level = (days: number): Certificate["level"] => (days < 0 ? "expired" : days <= clients.critical_days ? "critical" : days <= clients.warning_days ? "warning" : "ok");
  return (
    <Section
        title={t("monitoring.certs.title")}
        description={<>{t("monitoring.certs.description", { warning: clients.warning_days, critical: clients.critical_days })}</>}
      >
        <div className="space-y-5">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>{t("monitoring.certs.columns.certificate")}</TableHead>
              <TableHead>{t("monitoring.certs.columns.expires")}</TableHead>
              <TableHead />
            </TableRow>
          </TableHeader>
          <TableBody>
            {snapshot.certificates.map((certificate) => (
              <TableRow key={certificate.id}>
                <TableCell className="whitespace-normal">
                  <span className="font-medium">{t(`monitoring.certs.name.${certificate.id}`)}</span>
                  <div className="text-xs text-muted-foreground" translate="no">
                    {certificate.subject}
                    {certificate.issuer && certificate.issuer !== certificate.subject && <span translate="yes"> · {t("monitoring.certs.issuedBy", { issuer: certificate.issuer })}</span>}
                    {certificate.stale && <span translate="yes"> · {t("monitoring.certs.stale")}</span>}
                  </div>
                </TableCell>
                <TableCell>{formatDate(certificate.expires_at)}</TableCell>
                <TableCell className="text-right">
                  <ExpiryCell daysLeft={certificate.days_left} level={certificate.level} />
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>

        <div className="space-y-2 text-sm">
          <h3 className="font-semibold">{t("monitoring.certs.clientsTitle", { count: clients.active })}</h3>
          <p className="text-muted-foreground">
            {clients.expiring_warning === 0
              ? t("monitoring.certs.clientsNone", { days: clients.warning_days })
              : t("monitoring.certs.clientsSoon", { count: clients.expiring_warning, days: clients.warning_days, urgent: clients.expiring_critical, urgentDays: clients.critical_days })}{" "}
            {t("monitoring.certs.clientsHelp")}
          </p>
          {clients.soonest.length > 0 && (
            <details open={clients.expiring_warning > 0}>
              <summary className="cursor-pointer text-muted-foreground">{t("monitoring.certs.clientsNext")}</summary>
              <Table className="mt-1">
                <TableHeader>
                  <TableRow>
                    <TableHead>{t("monitoring.certs.columns.access")}</TableHead>
                    <TableHead>{t("monitoring.certs.columns.team")}</TableHead>
                    <TableHead>{t("monitoring.certs.columns.origin")}</TableHead>
                    <TableHead>{t("monitoring.certs.columns.expires")}</TableHead>
                    <TableHead />
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {clients.soonest.map((certificate, index) => (
                    <TableRow key={`${certificate.username}-${index}`}>
                      <TableCell className="font-mono text-xs" translate="no">
                        {certificate.username}
                      </TableCell>
                      <TableCell>
                        <Link to={`/teams/${certificate.team_id}`} className="hover:underline">
                          {certificate.team_name}
                        </Link>
                      </TableCell>
                      <TableCell className="text-muted-foreground">{t(`monitoring.certs.origin.${certificate.source}`)}</TableCell>
                      <TableCell>{formatDate(certificate.expires_at)}</TableCell>
                      <TableCell className="text-right">
                        <ExpiryCell daysLeft={certificate.days_left} level={level(certificate.days_left)} />
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </details>
          )}
        </div>
      </div>
      </Section>
  );
}

function PlatformCard({ snapshot, reload }: { snapshot: Snapshot; reload: () => Promise<unknown> }) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const [syncing, setSyncing] = useState(false);
  const platform = snapshot.platform;
  const { reconcile, mail } = platform;
  const mailFailing = mail.last_error !== null;
  const le = snapshot.letsencrypt;

  async function handOver() {
    setSyncing(true);
    try {
      const result = await api.syncLetsEncrypt();
      toast.success(result.outcome === "updated" ? t("monitoring.letsencrypt.updated") : t("monitoring.letsencrypt.unchanged"));
      await reload();
    } catch (e) {
      notifyError(e);
    } finally {
      setSyncing(false);
    }
  }

  return (
    <Section
        title={t("monitoring.platform.title")}
        description={<>{t("monitoring.platform.description")}</>}
      >
        <div className="space-y-4 text-sm">
        <dl>
          <Field label={t("app.name")}>
            <State state={platform.release.status === "update_available" ? "warning" : "ok"}>{t("monitoring.release.installedIs", { version: platform.release.installed })}</State>
          </Field>
          <Field label={t("monitoring.platform.directory")}>
            <State state={platform.directory_open && reconcile.directory_reachable ? "ok" : "bad"}>{platform.directory_open && reconcile.directory_reachable ? t("admin.sync.reachable") : t("admin.sync.unreachable")}</State>
          </Field>
          <Field label={t("monitoring.platform.lastSync")}>{reconcile.last_ok_at ? formatRelative(reconcile.last_ok_at) : t("admin.accounts.never")}</Field>
          <Field label={t("monitoring.platform.drift")}>
            <span className={platform.drift_24h > 0 ? "font-medium text-destructive" : ""}>{t("monitoring.platform.driftValue", { day: platform.drift_24h, week: platform.drift_7d })}</span>
          </Field>
          <Field label={t("monitoring.platform.schedule")}>
            <State state={platform.overdue_events.length === 0 ? "ok" : "bad"}>{platform.overdue_events.length === 0 ? t("monitoring.platform.scheduleOk") : t("monitoring.platform.scheduleLate", { count: platform.overdue_events.length })}</State>
          </Field>
          <Field label={t("monitoring.platform.mail")}>
            <State state={!mail.configured || mailFailing ? "bad" : "ok"}>{!mail.configured ? t("monitoring.platform.mailOff") : mailFailing ? t("monitoring.platform.mailFailing") : t("monitoring.platform.mailOk")}</State>
          </Field>
          <Field label={t("monitoring.platform.mailFailures")}>{t("monitoring.platform.mailFailuresValue", { hour: mail.failures_last_hour, day: mail.failures_24h })}</Field>
        </dl>
        {platform.overdue_events.length > 0 && (
          <ul className="list-disc space-y-0.5 pl-5">
            {platform.overdue_events.map((event) => (
              <li key={`${event.group}-${event.boundary}`}>
                {event.boundary === "end"
                  ? t("monitoring.platform.eventNotEnded", { event: event.name, when: formatRelative(event.due_at) })
                  : t("monitoring.platform.eventNotStarted", { event: event.name, when: formatRelative(event.due_at) })}
              </li>
            ))}
          </ul>
        )}
        {mail.last_error && (
          <p className="font-mono text-xs text-destructive" lang="en">
            {mail.last_error}
          </p>
        )}
        {reconcile.errors.length > 0 && (
          <ul className="list-disc pl-5 font-mono text-xs text-destructive" lang="en">
            {reconcile.errors.map((error) => (
              <li key={error}>{error}</li>
            ))}
          </ul>
        )}
        {le?.enabled && (
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-md bg-card p-3">
            <span className="inline-flex items-center gap-1.5">
              <StateDot state={le.handed_over ? "ok" : "warning"} />
              {!le.certificate_found ? t("monitoring.letsencrypt.noCertificate") : le.handed_over ? t("monitoring.letsencrypt.handedOver") : t("monitoring.letsencrypt.pending")}
            </span>
            <Button variant="outline" size="sm" disabled={syncing || !le.certificate_found} onClick={() => void handOver()}>
              {syncing ? t("common.working") : t("monitoring.letsencrypt.handOver")}
            </Button>
          </div>
        )}
      </div>
      </Section>
  );
}

function AgentNotice({ snapshot }: { snapshot: Snapshot }) {
  const { t } = useTranslation();
  if (snapshot.agent.status === "ok") return null;
  const disabled = snapshot.agent.status === "disabled";
  return (
    <Alert variant="destructive">
      <TriangleAlertIcon />
      <AlertTitle>{disabled ? t("monitoring.agent.disabledTitle") : t("monitoring.agent.unreachableTitle")}</AlertTitle>
      <AlertDescription className="space-y-2">
        <p>{t("monitoring.agent.text")}</p>
        <Command label={t("monitoring.agent.commandLabel")}>{START_AGENT}</Command>
      </AlertDescription>
    </Alert>
  );
}

/** Whether everything is fine: what calls for the administrator, then the server, TAK Server, the services, the certificates and the platform, in short. */
export function OverviewTab({ data, reload }: { data: Monitoring; reload: () => Promise<unknown> }) {
  const { t } = useTranslation();
  const snapshot = data.snapshot;
  if (!snapshot) {
    return (
      <div className="space-y-6">
        <AttentionSection data={data} reload={reload} />
        <p className="text-sm text-muted-foreground">{t("monitoring.starting")}</p>
      </div>
    );
  }
  return (
    <div className="space-y-9">
      <AgentNotice snapshot={snapshot} />
      <AttentionSection data={data} reload={reload} />
      <div className="grid grid-cols-1 gap-x-12 gap-y-9 xl:grid-cols-2">
        <HostSection snapshot={snapshot} />
        <TakCard snapshot={snapshot} />
      </div>
      <ServicesSummary snapshot={snapshot} />
      <div className="grid grid-cols-1 gap-x-12 gap-y-9 xl:grid-cols-2">
        <CertificatesCard snapshot={snapshot} />
        <PlatformCard snapshot={snapshot} reload={reload} />
      </div>
    </div>
  );
}
