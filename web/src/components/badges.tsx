import { useTranslation } from "react-i18next";

import { Badge } from "@/components/ui/badge";
import { cn } from "@/lib/utils";
import type { EventPhase, TeamMode, TeamRole, TeamStatus } from "@/lib/types";

/** The dot of a state badge: the colour says how things are, the word beside it says what. */
function Dot({ className }: { className: string }) {
  return <span aria-hidden className={cn("size-1.5 shrink-0 rounded-full", className)} />;
}

export function StatusBadge({ status }: { status: TeamStatus }) {
  const { t } = useTranslation();
  const variant = status === "pending" ? "secondary" : status === "rejected" ? "destructive" : "outline";
  return (
    <Badge variant={variant}>
      {status === "active" && <Dot className="bg-success" />}
      {status === "pending" && <Dot className="bg-warning" />}
      {t(`status.${status}`)}
    </Badge>
  );
}

export function EventPhaseBadge({ phase }: { phase: EventPhase }) {
  const { t } = useTranslation();
  const variant = phase === "running" ? "success" : phase === "scheduled" ? "secondary" : phase === "cancelled" ? "destructive" : "outline";
  return (
    <Badge variant={variant}>
      {phase === "running" && <Dot className="bg-success" />}
      {t(`events.phase.${phase}`)}
    </Badge>
  );
}

export function RoleBadge({ role }: { role: TeamRole }) {
  const { t } = useTranslation();
  return <Badge variant={role === "leader" ? "secondary" : "outline"}>{t(`role.${role}`)}</Badge>;
}

/** In place of the connection mode, for a team without members that holds one shared access. */
export function VirtualBadge() {
  const { t } = useTranslation();
  return <Badge variant="secondary">{t("team.virtual.badge")}</Badge>;
}

export function ModeBadge({ mode }: { mode: TeamMode }) {
  const { t } = useTranslation();
  return <Badge variant="outline">{t(`mode.${mode}.name`)}</Badge>;
}
