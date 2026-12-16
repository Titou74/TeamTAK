// A part of a card of an event's board: one thing the group has, its teams or its files.
import type { ReactNode } from "react";

/**
 * A list under its own title, with what can be done to the list next to the title. The title's
 * line is as high with a button as without, so that two of these side by side start their lists
 * together.
 */
export function SubCard({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="min-w-0 border-t">
      <div className="flex min-h-10 flex-wrap items-center justify-between gap-x-3 gap-y-1.5 pt-1 md:pointer-coarse:min-h-12">
        <h4 className="text-xs font-semibold text-muted-foreground">{title}</h4>
        {action}
      </div>
      {children}
    </section>
  );
}
