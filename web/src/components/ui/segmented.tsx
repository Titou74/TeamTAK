import { cn } from "@/lib/utils"

/** A choice between a few views of the same thing, one always on. It scrolls where it does not fit. */
function Segmented<T extends string | number>({
  label,
  options,
  value,
  onChange,
  className,
}: {
  label: string
  options: { value: T; label: string }[]
  /** None of them when undefined: what is shown is not in the list. */
  value: T | undefined
  onChange: (value: T) => void
  className?: string
}) {
  return (
    <div
      role="group"
      aria-label={label}
      className={cn("inline-flex max-w-full gap-0.5 overflow-x-auto rounded-md bg-foreground/8 p-0.5 [scrollbar-width:none]", className)}
    >
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          aria-pressed={option.value === value}
          onClick={() => onChange(option.value)}
          className="min-h-8 shrink-0 rounded-sm px-2.5 text-sm font-semibold whitespace-nowrap text-muted-foreground transition-colors outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset aria-pressed:bg-card aria-pressed:text-foreground pointer-coarse:min-h-10"
        >
          {option.label}
        </button>
      ))}
    </div>
  )
}

export { Segmented }
