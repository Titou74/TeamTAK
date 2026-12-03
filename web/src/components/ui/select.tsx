import * as React from "react"
import { cn } from "@/lib/utils"

/**
 * The browser's own list of choices, with the look of the fields around it. The text is
 * 16px on a phone, as in the other fields: smaller, iOS zooms the page on focus.
 */
function Select({ className, ...props }: React.ComponentProps<"select">) {
  return (
    <select
      data-slot="select"
      className={cn(
        "h-8 w-full min-w-0 rounded-lg border border-input bg-transparent px-2 text-base transition-colors outline-none focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:bg-muted disabled:opacity-50 md:text-sm pointer-coarse:h-11 dark:bg-foreground/5 dark:disabled:bg-foreground/10",
        className
      )}
      {...props}
    />
  )
}

export { Select }
