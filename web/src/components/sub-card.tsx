// A card inside a card of an event's board: one thing the group has, its teams or its files.
import type { ReactNode } from "react";

/**
 * A list under its own title, with what can be done to the list next to the title. The title
 * has no icon: the lines of the list have theirs, and it would read as one of them. Its line is
 * as high with a button as without, so that two of these side by side start their lists together.
 */
export function SubCard({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="min-w-0 rounded-md border bg-card">
      <div className="border-b px-3 py-1.5">
        <div className="flex min-h-7 flex-wrap items-center justify-between gap-x-3 gap-y-1.5 md:pointer-coarse:min-h-11">
          <h4 className="text-sm font-semibold">{title}</h4>
          {action}
        </div>
      </div>
      {children}
    </section>
  );
}
