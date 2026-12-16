// The services of the platform, by what they are for, with the version of TeamTAK above them.
import { CircleArrowUpIcon, RefreshCwIcon } from "lucide-react";
import { type ReactNode, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { ConfirmDialog } from "@/components/confirm-dialog";
import { Section } from "@/components/section";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { WaitingMark } from "@/components/waiting-list";
import { api } from "@/lib/api";
import { formatBytes, formatDate, formatPercent, formatRelative } from "@/lib/format";
import { useNotifyError } from "@/lib/hooks";
import type { CloudTakView, Monitoring, Release, Service, VideoView } from "@/lib/monitoring-types";
import { byServiceGroup } from "@/lib/service-groups";

import { Command, Field, QuietMark, State, StateDot } from "./shared";

// Commands shown to the administrator, to run over SSH. The platform never runs them.
const PULL_IMAGES = "cd deploy && docker compose pull && docker compose up -d && docker image prune -f";
/** Installs that release, whatever the mode. `version` is a release's version as the server
 * reads it from its tag (`1.0.4`): nothing for the shell to interpret. */
const updateTeamtak = (version: string) => `sudo deploy/scripts/backup.sh && sudo ./install.sh --release ${version}`;
/** Adds CloudTAK to this installation, which stays on the release it runs; the script asks for
 * CloudTAK's address. */
const ADD_CLOUDTAK = "sudo ./install.sh --release current --cloudtak on";

/** An image as the eye compares it: without its registry, its digest shortened. */
function shortImage(image: string): string {
  return (image.split("/").at(-1) ?? image).replace(/@sha256:([0-9a-f]{12})[0-9a-f]+$/, "@sha256:$1…");
}

export function serviceState(service: Service): "ok" | "warning" | "bad" | "unknown" {
  if (!service.present) return "bad";
  if (service.state !== "running") return "bad";
  if (service.health === "unhealthy") return "warning";
  if (service.health === "starting") return "unknown";
  return "ok";
}

/** A newer image that an administrator can move the service to from here. */
export function canUpdateImage(service: Service): boolean {
  return service.updatable && service.present && service.update.status === "update_available";
}

/** What a service is for, in a few words; nothing for one this version does not know. */
export function useServiceRole() {
  const { t, i18n } = useTranslation();
  return (service: string) => (i18n.exists(`monitoring.services.role.${service}`) ? t(`monitoring.services.role.${service}`) : null);
}

/** Restarting a service, or moving it to a newer image, after a confirmation that says what stops. */
export function useServiceActions(reload: () => Promise<unknown>) {
  const { t, i18n } = useTranslation();
  const notifyError = useNotifyError();
  const [restarting, setRestarting] = useState<Service | null>(null);
  const [updating, setUpdating] = useState<Service | null>(null);

  async function restart(service: Service) {
    try {
      const result = await api.restartService(service.service);
      if (result.restarted) toast.success(t("monitoring.services.restarted", { service: service.service }));
      else toast.info(t("monitoring.services.restartAccepted", { service: service.service }));
      await reload();
    } catch (e) {
      notifyError(e);
    }
  }

  // Answers when the image is pulled and the service runs again: a minute or more.
  async function update(service: Service) {
    try {
      const result = await api.updateServiceImage(service.service);
      if (result.updated) toast.success(t("monitoring.services.imageUpdated", { service: service.service }));
      else if (service.service === "caddy") toast.info(t("monitoring.services.imageUpdateAccepted", { service: service.service }));
      else toast.info(t("monitoring.services.imageUnchanged", { service: service.service }));
      await reload();
    } catch (e) {
      notifyError(e);
    }
  }

  const restartWarning = (service: string) =>
    i18n.exists(`monitoring.services.restartText.${service}`) ? t(`monitoring.services.restartText.${service}`) : t("monitoring.services.restartText.other");
  const dialogs = (
    <>
      <ConfirmDialog
        open={restarting !== null}
        onOpenChange={(open) => !open && setRestarting(null)}
        title={t("monitoring.services.restartTitle", { service: restarting?.service ?? "" })}
        description={<p>{restartWarning(restarting?.service ?? "")}</p>}
        confirmLabel={t("monitoring.services.restart")}
        destructive
        onConfirm={() => (restarting ? restart(restarting) : Promise.resolve())}
      />
      <ConfirmDialog
        open={updating !== null}
        onOpenChange={(open) => !open && setUpdating(null)}
        title={t("monitoring.services.updateImageTitle", { service: updating?.service ?? "" })}
        description={
          <>
            <p>{t("monitoring.services.updateImageText", { image: shortImage(updating?.image ?? "") })}</p>
            <p>{restartWarning(updating?.service ?? "")}</p>
          </>
        }
        confirmLabel={t("monitoring.services.updateImage")}
        destructive
        onConfirm={() => (updating ? update(updating) : Promise.resolve())}
      />
    </>
  );
  return { askRestart: setRestarting, askUpdate: setUpdating, dialogs };
}

function ServiceRow({ service, onRestart, onUpdate }: { service: Service; onRestart: () => void; onUpdate: () => void }) {
  const { t, i18n } = useTranslation();
  const role = useServiceRole()(service.service);
  const state = serviceState(service);
  const stateLabel = () => {
    if (!service.present) return t("monitoring.services.state.missing");
    const text = i18n.exists(`monitoring.services.state.${service.state}`) ? t(`monitoring.services.state.${service.state}`) : (service.state ?? "");
    // "Running" says it all when the health check agrees.
    return service.health && service.health !== "healthy" && service.state === "running" ? `${text} · ${t(`monitoring.services.health.${service.health}`)}` : text;
  };
  const figure = (value: string | null) => (
    <TableCell className="text-right tabular-nums">{value ?? <span className="text-muted-foreground">–</span>}</TableCell>
  );
  const newer = service.update.status === "update_available";
  return (
    <TableRow>
      <TableCell className="whitespace-normal">
        <span className="font-bold" translate="no">
          {service.service}
        </span>
        {role && <div className="text-xs text-muted-foreground">{role}</div>}
      </TableCell>
      <TableCell className="whitespace-normal">
        <State state={state}>{stateLabel()}</State>
        <div className="text-xs text-muted-foreground">
          {service.started_at && service.state === "running" && t("monitoring.services.since", { when: formatRelative(service.started_at) })}
          {service.restart_count > 0 && (
            <>
              {" · "}
              <span className={service.recent_restarts > 0 ? "text-destructive" : ""}>
                {t("monitoring.services.restarts", { count: service.restart_count })}
                {service.recent_restarts > 0 && <> {t("monitoring.services.recentRestarts", { count: service.recent_restarts })}</>}
              </span>
            </>
          )}
        </div>
      </TableCell>
      {figure(service.cpu_percent === null ? null : formatPercent(service.cpu_percent, service.cpu_percent < 10 ? 1 : 0))}
      {figure(service.memory_bytes === null ? null : formatBytes(service.memory_bytes))}
      {figure(service.disk_bytes === null ? null : formatBytes(service.disk_bytes))}
      <TableCell className="whitespace-normal">
        <span className="font-mono text-xs wrap-anywhere" translate="no" title={service.image}>
          {shortImage(service.image)}
        </span>
        {service.present && (
          <div
            className="flex items-center gap-1.5 text-xs text-muted-foreground"
            title={[
              service.image_created && t("monitoring.services.built", { date: formatDate(service.image_created) }),
              service.update.checked_at && t("monitoring.services.checked", { when: formatRelative(service.update.checked_at) }),
            ]
              .filter(Boolean)
              .join(" · ")}
          >
            {newer && <QuietMark icon={CircleArrowUpIcon} />}
            <span className={newer ? "font-semibold text-foreground" : undefined}>{t(`monitoring.services.update.${service.update.status}`)}</span>
          </div>
        )}
      </TableCell>
      <TableCell className="text-right">
        <div className="flex flex-wrap justify-end gap-1.5">
          {canUpdateImage(service) && (
            <Button variant="outline" size="sm" onClick={onUpdate}>
              {t("monitoring.services.updateImage")}
            </Button>
          )}
          {service.restartable && service.present && (
            <Button variant="ghost" size="sm" onClick={onRestart}>
              {t("monitoring.services.restart")}
            </Button>
          )}
        </div>
      </TableCell>
    </TableRow>
  );
}

/** How many services of a list run, in words and with the colour of the worst of them. */
export function RunningCount({ services }: { services: Service[] }) {
  const { t } = useTranslation();
  const states = services.map(serviceState);
  const worst = states.includes("bad") ? "bad" : states.includes("warning") ? "warning" : "ok";
  return <State state={worst}>{t("monitoring.services.running", { count: services.length, running: states.filter((state) => state !== "bad").length })}</State>;
}

function ServicesSection({ data, reload }: { data: Monitoring; reload: () => Promise<unknown> }) {
  const { t } = useTranslation();
  const { askRestart, askUpdate, dialogs } = useServiceActions(reload);
  const snapshot = data.snapshot;
  if (!snapshot || snapshot.agent.status !== "ok") return null;
  const services = snapshot.services.services;
  return (
    <Section title={t("monitoring.services.title")} action={<RunningCount services={services} />}>
      {snapshot.services.error && (
        <Alert variant="destructive">
          <AlertTitle>{t("monitoring.services.dockerError")}</AlertTitle>
          <AlertDescription className="font-mono text-xs" lang="en">
            {snapshot.services.error}
          </AlertDescription>
        </Alert>
      )}
      {byServiceGroup(services, (service) => service.service).map(({ group, items }) => (
        <section key={group} className="rounded-lg bg-card px-4 pt-4 pb-2 sm:px-5">
          <div className="mb-2 flex flex-wrap items-start justify-between gap-x-4 gap-y-1">
            <div>
              <h3 className="text-lg leading-tight font-extrabold tracking-tight">{t(`monitoring.services.group.${group}.title`)}</h3>
              <p className="text-sm text-muted-foreground">{t(`monitoring.services.group.${group}.text`)}</p>
            </div>
            <RunningCount services={items} />
          </div>
          {/* The groups are separate tables: fixed widths keep their columns in line. */}
          <Table className="min-w-4xl table-fixed">
            <TableHeader>
              <TableRow>
                <TableHead className="w-[20%]">{t("monitoring.services.columns.service")}</TableHead>
                <TableHead className="w-[17.5%]">{t("monitoring.services.columns.state")}</TableHead>
                <TableHead className="w-[9.5%] text-right">{t("monitoring.services.usage.cpu")}</TableHead>
                <TableHead className="w-[8%] text-right">{t("monitoring.services.usage.memory")}</TableHead>
                <TableHead className="w-[7%] text-right">{t("monitoring.services.usage.disk")}</TableHead>
                <TableHead className="w-[22%]">{t("monitoring.services.columns.image")}</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {items.map((service) => (
                <ServiceRow key={service.service} service={service} onRestart={() => askRestart(service)} onUpdate={() => askUpdate(service)} />
              ))}
            </TableBody>
          </Table>
        </section>
      ))}
      <details className="text-sm">
        <summary className="w-fit cursor-pointer rounded-sm font-semibold text-muted-foreground">{t("monitoring.services.updateHelpTitle")}</summary>
        <div className="mt-2 max-w-[75ch] space-y-2 text-muted-foreground">
          <p>{t("monitoring.services.updateHelp")}</p>
          <Command label={t("monitoring.services.updateCommandLabel")}>{PULL_IMAGES}</Command>
        </div>
      </details>
      {dialogs}
    </Section>
  );
}

/** How to move to a newer TeamTAK: what it changes, then the command. The platform does not update itself. */
function ReleaseSteps({ latest }: { latest: NonNullable<Release["latest"]> }) {
  const { t } = useTranslation();
  return (
    <div className="space-y-2 text-sm">
      <p>
        {t("monitoring.release.updateText")}{" "}
        <a href={latest.url} target="_blank" rel="noreferrer" className="font-semibold text-primary underline underline-offset-3">
          {t("monitoring.release.notes")}
        </a>
      </p>
      <Command label={t("monitoring.release.commandLabel")}>{updateTeamtak(latest.version)}</Command>
    </div>
  );
}

export function ReleaseDialog({ release, open, onOpenChange }: { release: Release; open: boolean; onOpenChange: (open: boolean) => void }) {
  const { t } = useTranslation();
  if (!release.latest) return null;
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-2xl" closeLabel={t("common.close")}>
        <DialogHeader>
          <DialogTitle>{t("monitoring.release.updateTitle", { version: release.latest.version })}</DialogTitle>
          <DialogDescription>{t("monitoring.release.installedIs", { version: release.installed })}</DialogDescription>
        </DialogHeader>
        <ReleaseSteps latest={release.latest} />
      </DialogContent>
    </Dialog>
  );
}

/** The version that runs, whether it is the latest, and the way to ask GitHub again. */
function ReleaseBlock({ release, reload }: { release: Release; reload: () => Promise<unknown> }) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const [checking, setChecking] = useState(false);
  const latest = release.latest;
  const newer = release.status === "update_available" && latest !== null;

  async function checkAgain() {
    setChecking(true);
    try {
      const { release: checked } = await api.checkRelease();
      if (checked.error) toast.error(t("monitoring.release.checkFailed"));
      else if (checked.status === "update_available" && checked.latest) toast.info(t("monitoring.release.updateTitle", { version: checked.latest.version }));
      else toast.success(t("monitoring.release.noNewer"));
      await reload();
    } catch (e) {
      notifyError(e);
    } finally {
      setChecking(false);
    }
  }

  let known: ReactNode;
  if (release.status === "off") known = t("monitoring.release.off");
  else if (release.status === "unknown") known = t("monitoring.release.unknown");
  else if (release.status === "no_release" || !latest) known = t("monitoring.release.none");
  else known = t("monitoring.release.latestIs", { version: latest.version, date: formatDate(latest.published_at) });
  return (
    <section className="flex flex-wrap items-start gap-x-6 gap-y-3 rounded-lg bg-card p-4 sm:px-5">
      {newer && <WaitingMark icon={CircleArrowUpIcon} tone="call" className="-mr-2" />}
      <div className="min-w-0 flex-1 basis-80 space-y-1">
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
          <h2 className="text-lg leading-tight font-extrabold tracking-tight">
            {newer ? t("monitoring.release.updateTitle", { version: latest.version }) : `${t("app.name")} ${release.installed}`}
          </h2>
          {release.status === "up_to_date" && <State state="ok">{t("monitoring.release.upToDate")}</State>}
        </div>
        {newer ? (
          <>
            <p className="text-sm text-muted-foreground">{t("monitoring.release.installedIs", { version: release.installed })}</p>
            <ReleaseSteps latest={latest} />
          </>
        ) : (
          <p className="text-sm text-muted-foreground">{known}</p>
        )}
        {release.checked_at && <p className="text-xs text-muted-foreground">{t("monitoring.release.checkedWhen", { when: formatRelative(release.checked_at) })}</p>}
        {release.error && (
          <p className="font-mono text-xs text-muted-foreground" lang="en">
            {release.error}
          </p>
        )}
        {release.repository && (
          <details className="text-xs text-muted-foreground">
            <summary className="w-fit cursor-pointer rounded-sm">{t("monitoring.release.about")}</summary>
            <p className="mt-1 max-w-[75ch]">{t("monitoring.release.help", { repository: release.repository })}</p>
          </details>
        )}
      </div>
      {release.repository && (
        <Button variant="outline" disabled={checking} onClick={() => void checkAgain()}>
          <RefreshCwIcon className={checking ? "animate-spin" : undefined} />
          {checking ? t("common.working") : t("monitoring.release.checkAgain")}
        </Button>
      )}
    </section>
  );
}

function VideoCard({ video }: { video: VideoView }) {
  const { t } = useTranslation();
  const publishing = video.live.filter((s) => s.publishing).length;
  const readers = video.live.reduce((sum, s) => sum + s.readers, 0);
  return (
    <Section
        title={t("monitoring.video.title")}
        description={<>
          {video.reachable ? t("monitoring.video.live", { count: publishing }) : t("monitoring.video.notAnswering")}
          {video.reachable && <> · {t("monitoring.video.readers", { count: readers })}</>}
          {" · "}
          {t("monitoring.video.declared", { count: video.declared })}
        </>}
      >
        <div className="space-y-3 text-sm">
        <p className="text-muted-foreground">{t("monitoring.video.ports", { rtsp: video.ports.rtsp, rtmp: video.ports.rtmp, srt: video.ports.srt })}</p>
        {video.live.length > 0 && (
          <ul className="divide-y rounded-lg border">
            {video.live.map((stream) => (
              <li key={stream.path} className="flex flex-wrap items-center gap-2 px-3 py-2">
                <StateDot state={stream.publishing ? "ok" : "warning"} />
                <span className="min-w-0 flex-1 truncate">
                  {stream.label ?? stream.path}
                  {stream.team && <span className="text-muted-foreground"> · {stream.team}</span>}
                  <span className="ml-2 font-mono text-xs text-muted-foreground">{stream.path}</span>
                </span>
                <span className="text-xs text-muted-foreground">
                  {stream.publishing
                    ? t("monitoring.video.streamLive", { relative: formatRelative(stream.since), protocol: (stream.protocol ?? "").toUpperCase() })
                    : t("monitoring.video.streamWaiting")}
                  {" · "}
                  {t("monitoring.video.readers", { count: stream.readers })}
                </span>
              </li>
            ))}
          </ul>
        )}
        <p className="text-xs text-muted-foreground">{t("monitoring.video.help")}</p>
      </div>
      </Section>
  );
}

/** CloudTAK, which is optional: whether it works, or how to add it to this installation. */
function CloudTakCard({ cloudtak }: { cloudtak: CloudTakView | null }) {
  const { t } = useTranslation();
  if (!cloudtak) {
    return (
      <Section
        title={t("monitoring.cloudtak.title")}
        description={<>{t("monitoring.cloudtak.notInstalled")}</>}
      >
        <div className="space-y-3 text-sm">
          <p>{t("monitoring.cloudtak.about")}</p>
          <p className="text-muted-foreground">{t("monitoring.cloudtak.addHelp")}</p>
          <Command label={t("monitoring.cloudtak.addLabel")}>{ADD_CLOUDTAK}</Command>
          <p className="text-xs text-muted-foreground">{t("monitoring.cloudtak.addEffect")}</p>
        </div>
      </Section>
    );
  }
  const { ready, error, version } = cloudtak.status;
  return (
    <Section
        title={t("monitoring.cloudtak.title")}
        description={<>
          <span className="inline-flex items-center gap-1.5">
            <StateDot state={ready ? "ok" : "warning"} />
            {ready ? t("monitoring.cloudtak.ready", { version: version ?? t("monitoring.unknown") }) : t("monitoring.cloudtak.notReady")}
          </span>
        </>}
      >
        <div className="space-y-3 text-sm">
        <dl>
          <Field label={t("monitoring.cloudtak.address")}>
            <span className="break-all" translate="no">
              {cloudtak.url}
            </span>
          </Field>
        </dl>
        {error && (
          <p className="font-mono text-xs break-words text-destructive" lang="en">
            {error}
          </p>
        )}
        <p className="text-xs text-muted-foreground">{t("monitoring.cloudtak.help")}</p>
      </div>
      </Section>
  );
}

/** The services by what they are for, under the version of TeamTAK, then the video server and CloudTAK. */
export function ServicesTab({ data, reload }: { data: Monitoring; reload: () => Promise<unknown> }) {
  const { t } = useTranslation();
  const snapshot = data.snapshot;
  if (!snapshot) return <p className="text-sm text-muted-foreground">{t("monitoring.starting")}</p>;
  return (
    <div className="space-y-9">
      <ReleaseBlock release={snapshot.platform.release} reload={reload} />
      <ServicesSection data={data} reload={reload} />
      <div className="grid gap-x-12 gap-y-9 xl:grid-cols-2">
        {snapshot.video && <VideoCard video={snapshot.video} />}
        <CloudTakCard cloudtak={data.cloudtak} />
      </div>
    </div>
  );
}
