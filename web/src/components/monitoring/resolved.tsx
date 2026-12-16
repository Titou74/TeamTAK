import { useTranslation } from "react-i18next";

import { Section } from "@/components/section";
import { formatDateTimeRange, formatDuration, formatRelative } from "@/lib/format";
import type { Monitoring } from "@/lib/monitoring-types";

import { ResolvedBadge, useAlertText } from "./shared";

/** The alerts that are over, apart from the overview: however many there are, they push nothing down there. */
export function ResolvedTab({ data }: { data: Monitoring }) {
  const { t } = useTranslation();
  const alertText = useAlertText();
  const { resolved } = data.alerts;
  return (
    <Section title={t("alerts.resolvedTitle")} description={t("alerts.resolvedDescription")}>
      {resolved.length === 0 ? (
        <p className="text-sm text-muted-foreground">{t("alerts.resolvedNone")}</p>
      ) : (
        <ul className="divide-y text-sm">
          {resolved.map((alert) => {
            const resolvedAt = alert.resolved_at ?? alert.last_seen_at;
            // "Resolved" comes first, in green: the sentence describes the problem as it was.
            return (
              <li key={alert.id} className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5 py-2">
                <ResolvedBadge />
                <span>{alertText(alert)}</span>
                <span className="text-xs text-muted-foreground" title={formatDateTimeRange(alert.raised_at, resolvedAt)}>
                  {t("alerts.resolvedAfter", { when: formatRelative(resolvedAt), duration: formatDuration(alert.raised_at, resolvedAt) })}
                </span>
              </li>
            );
          })}
        </ul>
      )}
    </Section>
  );
}
