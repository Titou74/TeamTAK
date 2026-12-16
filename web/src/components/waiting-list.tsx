// The list of what waits for the person: on the home page and at the top of the monitoring.
import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";

import { cn } from "@/lib/utils";

/** `alarm`: something is broken. `call`: something waits for the person. `quiet`: worth knowing. */
export type WaitingTone = "alarm" | "call" | "quiet";

const TONES: Record<WaitingTone, string> = {
  alarm: "bg-alarm text-white",
  call: "bg-call text-call-foreground",
  quiet: "bg-secondary text-secondary-foreground",
};

/** The only coloured part of a line: yellow or red nowhere else on the page. */
export function WaitingMark({ icon: Icon, tone, className }: { icon: LucideIcon; tone: WaitingTone; className?: string }) {
  return (
    <span className={cn("grid size-9 shrink-0 place-items-center rounded-md", TONES[tone], className)}>
      <Icon aria-hidden className="size-5" />
    </span>
  );
}

/** How many things wait, beside the name of a page or of a tab. */
export function WaitingCount({ count, tone = "call", label, className }: { count: number; tone?: "alarm" | "call"; label: string; className?: string }) {
  return (
    <span
      className={cn("inline-grid h-5.5 min-w-5.5 place-items-center rounded-full px-1.5 text-xs leading-none font-bold tabular-nums", TONES[tone], className)}
      aria-label={label}
    >
      {count}
    </span>
  );
}

export function WaitingList({ label, children }: { label?: string; children: ReactNode }) {
  return (
    <ul aria-label={label} className="divide-y rounded-lg bg-card px-4 sm:px-5">
      {children}
    </ul>
  );
}

/** One thing that waits: what it is, in a sentence, and the way to deal with it. */
export function WaitingItem({ icon, tone, title, text, children }: { icon: LucideIcon; tone: WaitingTone; title: ReactNode; text?: ReactNode; children?: ReactNode }) {
  return (
    <li className="flex items-start gap-x-3 gap-y-2.5 py-3.5 max-sm:flex-wrap sm:items-center sm:gap-x-4">
      <WaitingMark icon={icon} tone={tone} />
      <div className="min-w-0 flex-1 max-sm:basis-[calc(100%-3rem)]">
        <p className="text-base leading-snug font-bold wrap-anywhere">{title}</p>
        {text && <p className="text-sm text-muted-foreground">{text}</p>}
      </div>
      {children && <div className="flex shrink-0 flex-wrap gap-2 max-sm:pl-12">{children}</div>}
    </li>
  );
}
