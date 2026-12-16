import type { ReactNode } from "react";

import { teamMark, type TeamMark as Mark } from "@/lib/team-mark";
import { cn } from "@/lib/utils";

const COLOURS: Record<Mark["tone"], string> = { green: "#0e7a4b", blue: "#1f4fd8", plum: "#8a2b63", ochre: "#9a5a00", ink: "#22302a" };

const DRAWINGS: Record<Mark["shape"], ReactNode> = {
  triangle: <path d="M20 9 31.5 29h-23Z" />,
  disc: <circle cx="20" cy="20" r="10.5" />,
  diamond: <path d="M20 7 32 20 20 33 8 20Z" />,
  bar: <rect x="8" y="13.5" width="24" height="13" />,
  square: <rect x="10.5" y="10.5" width="19" height="19" />,
  ring: <path fillRule="evenodd" d="M20 8.5a11.5 11.5 0 1 0 0 23 11.5 11.5 0 0 0 0-23Zm0 6a5.5 5.5 0 1 1 0 11 5.5 5.5 0 0 1 0-11Z" />,
  half: <path d="M8 26a12 12 0 0 1 24 0Z" />,
  bars: <path d="M8 11h24v7H8ZM8 22h24v7H8Z" />,
};

/** The mark of a team, always beside its name: it is hidden from a screen reader. */
export function TeamMark({ name, className }: { name: string; className?: string }) {
  const { shape, tone } = teamMark(name);
  return (
    <svg viewBox="0 0 40 40" aria-hidden="true" className={cn("size-7 shrink-0", className)} fill={COLOURS[tone]}>
      <rect x=".75" y=".75" width="38.5" height="38.5" rx="5" fill="#fff" stroke="#12201a" strokeOpacity=".28" strokeWidth="1.5" />
      {DRAWINGS[shape]}
    </svg>
  );
}
