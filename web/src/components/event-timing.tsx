// When an event ends or starts, said first and large: on its page and on the home page.
import { useTranslation } from "react-i18next";

import { formatRelative, formatShortDateTime, formatTime } from "@/lib/format";
import type { TeamEvent } from "@/lib/types";
import { cn } from "@/lib/utils";

function sameDay(a: Date, b: Date): boolean {
  return a.toDateString() === b.toDateString();
}

/** An instant as people say it: the time alone today, with the day otherwise. */
function moment(iso: string): string {
  return sameDay(new Date(iso), new Date()) ? formatTime(iso) : formatShortDateTime(iso);
}

/** "Ends at 6:00 PM", "in 3 hours". Nothing for an event that is over: its page says so already. */
export function EventDeadline({ event, className }: { event: TeamEvent; className?: string }) {
  const { t } = useTranslation();
  if (event.phase !== "running" && event.phase !== "scheduled") return null;
  const at = event.phase === "running" ? event.ends_at : event.starts_at;
  const today = sameDay(new Date(at), new Date());
  return (
    <p className={cn("shrink-0 sm:text-right", className)}>
      <span className="block text-lg leading-tight font-extrabold">
        {today ? t(`events.deadline.today.${event.phase}`, { when: moment(at) }) : t(`events.deadline.later.${event.phase}`, { when: moment(at) })}
      </span>
      <span className="text-sm text-muted-foreground">{formatRelative(at)}</span>
    </p>
  );
}

/** The share of an event that is behind us, from 0 to 100. */
function elapsed(event: TeamEvent): number {
  const start = new Date(event.starts_at).getTime();
  const end = new Date(event.ends_at).getTime();
  return Math.min(100, Math.max(0, ((Date.now() - start) / Math.max(1, end - start)) * 100));
}

/** How far an event under way has gone. The deadline says the same in words. */
export function EventProgress({ event, className }: { event: TeamEvent; className?: string }) {
  if (event.phase !== "running") return null;
  const done = elapsed(event);
  return (
    <div aria-hidden className={cn("flex items-center gap-3 text-sm font-semibold tabular-nums", className)}>
      <span>{moment(event.starts_at)}</span>
      <span className="h-2 flex-1 overflow-hidden rounded-full bg-foreground/12">
        <span className="block h-full bg-primary" style={{ width: `${done}%` }} />
      </span>
      <span>{moment(event.ends_at)}</span>
    </div>
  );
}
