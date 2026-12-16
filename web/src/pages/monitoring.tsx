import { useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCwIcon } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router-dom";

import { PageHeader } from "@/components/app-shell";
import { AuditTab } from "@/components/monitoring/audit";
import { BackupsTab } from "@/components/monitoring/backups";
import { HistoryCharts } from "@/components/monitoring/charts";
import { DevicesTab } from "@/components/monitoring/devices";
import { OverviewTab } from "@/components/monitoring/overview";
import { ResolvedTab } from "@/components/monitoring/resolved";
import { canUpdateImage, ServicesTab } from "@/components/monitoring/services";
import { SettingsTab } from "@/components/monitoring/settings";
import { QueryState } from "@/components/monitoring/shared";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { WaitingCount } from "@/components/waiting-list";
import { api } from "@/lib/api";
import { formatRelative } from "@/lib/format";
import { useNotifyError } from "@/lib/hooks";

const TABS = ["overview", "resolved", "services", "history", "devices", "backups", "audit", "settings"] as const;

/**
 * Monitoring, for administrators: the server, the services, TAK Server, certificates,
 * backups, the audit log and their settings. Everything shown is what the platform last saw
 * by itself; "Look now" makes it look again.
 */
export function MonitoringPage() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const notifyError = useNotifyError();
  const [looking, setLooking] = useState(false);
  const query = useQuery({ queryKey: ["admin", "monitoring"], queryFn: () => api.monitoring(), refetchInterval: 15_000 });
  // The tab is in the address: the administration links to the settings, the overview to the other tabs.
  const [params, setParams] = useSearchParams();
  const tab = TABS.find((name) => name === params.get("tab")) ?? "overview";

  async function lookNow() {
    setLooking(true);
    try {
      queryClient.setQueryData(["admin", "monitoring"], await api.monitoring(true));
      await queryClient.invalidateQueries({ queryKey: ["admin", "alerts-summary"] });
    } catch (e) {
      notifyError(e);
    } finally {
      setLooking(false);
    }
  }

  // After an action the platform looks again at once, so the page shows its effect.
  async function reload() {
    try {
      queryClient.setQueryData(["admin", "monitoring"], await api.monitoring(true));
    } catch {
      await queryClient.invalidateQueries({ queryKey: ["admin", "monitoring"] });
    }
  }

  const snapshot = query.data?.snapshot;
  const collectedAt = snapshot?.collected_at;
  const alerts = query.data?.alerts.open ?? [];
  const images = snapshot?.agent.status === "ok" ? snapshot.services.services.filter(canUpdateImage).length : 0;
  const updates = images + (snapshot?.platform.release.status === "update_available" ? 1 : 0);
  return (
    <>
      <PageHeader
        title={t("monitoring.title")}
        description={collectedAt && t("monitoring.lastLook", { when: formatRelative(collectedAt) })}
        actions={
          <Button variant="outline" disabled={looking} onClick={() => void lookNow()}>
            <RefreshCwIcon className={looking ? "animate-spin" : ""} />
            {looking ? t("common.working") : t("monitoring.lookNow")}
          </Button>
        }
      />
      <Tabs value={tab} onValueChange={(next) => setParams(next === "overview" ? {} : { tab: String(next) }, { replace: true })}>
        {/* No gap: the eight tabs then fit a 1280 px wide screen, counts included. */}
        <TabsList className="gap-0">
          <TabsTrigger value="overview">
            {t("monitoring.tabs.overview")}
            {alerts.length > 0 && (
              <WaitingCount count={alerts.length} tone={alerts.some((alert) => alert.severity === "critical") ? "alarm" : "call"} label={t("nav.openAlerts", { count: alerts.length })} />
            )}
          </TabsTrigger>
          <TabsTrigger value="resolved">{t("monitoring.tabs.resolved")}</TabsTrigger>
          <TabsTrigger value="services">
            {t("monitoring.tabs.services")}
            {updates > 0 && <WaitingCount count={updates} label={t("monitoring.updatesWaiting", { count: updates })} />}
          </TabsTrigger>
          <TabsTrigger value="history">{t("monitoring.tabs.history")}</TabsTrigger>
          <TabsTrigger value="devices">{t("monitoring.tabs.devices")}</TabsTrigger>
          <TabsTrigger value="backups">{t("monitoring.tabs.backups")}</TabsTrigger>
          <TabsTrigger value="audit">{t("monitoring.tabs.audit")}</TabsTrigger>
          <TabsTrigger value="settings">{t("monitoring.tabs.settings")}</TabsTrigger>
        </TabsList>
        <TabsContent value="overview" className="pt-5">
          {query.data ? <OverviewTab data={query.data} reload={reload} /> : <QueryState pending={query.isPending} error={query.error} />}
        </TabsContent>
        <TabsContent value="resolved" className="pt-5">
          {query.data ? <ResolvedTab data={query.data} /> : <QueryState pending={query.isPending} error={query.error} />}
        </TabsContent>
        <TabsContent value="services" className="pt-5">
          {query.data ? <ServicesTab data={query.data} reload={reload} /> : <QueryState pending={query.isPending} error={query.error} />}
        </TabsContent>
        <TabsContent value="history" className="pt-5">
          {query.data?.snapshot?.agent.status === "disabled" ? <p className="text-sm text-muted-foreground">{t("monitoring.charts.off")}</p> : <HistoryCharts />}
        </TabsContent>
        <TabsContent value="devices" className="pt-5">
          <DevicesTab />
        </TabsContent>
        <TabsContent value="backups" className="pt-5">
          {query.data ? <BackupsTab data={query.data} /> : <QueryState pending={query.isPending} error={query.error} />}
        </TabsContent>
        <TabsContent value="audit" className="pt-5">
          <AuditTab />
        </TabsContent>
        <TabsContent value="settings" className="pt-5">
          <SettingsTab />
        </TabsContent>
      </Tabs>
    </>
  );
}
