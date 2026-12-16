import type { ReactNode } from "react";

import { cn } from "@/lib/utils";

/**
 * A part of a page under its title, laid on the page itself: a card is kept for what has to stand
 * apart. What can be done to the part is beside its title.
 */
export function Section({ title, action, description, className, children }: { title: ReactNode; action?: ReactNode; description?: ReactNode; className?: string; children?: ReactNode }) {
  return (
    <section className={cn("space-y-3", className)}>
      <div>
        <div className="flex min-h-9 flex-wrap items-center justify-between gap-x-4 gap-y-2">
          <h2 className="text-xl font-extrabold tracking-tight">{title}</h2>
          {action && <div className="flex max-w-full min-w-0 flex-wrap items-center gap-2">{action}</div>}
        </div>
        {description && <div className="mt-1 max-w-[75ch] text-sm text-muted-foreground">{description}</div>}
      </div>
      {children}
    </section>
  );
}
