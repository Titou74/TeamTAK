// The button that picks a file and hands it over: a team's files, a mission's, an event's.
import { UploadIcon } from "lucide-react";
import { useRef, useState, type ChangeEvent } from "react";

import { Button } from "@/components/ui/button";

/** Picks a file and hands it over; one button, a hidden input. */
export function UploadButton({
  label,
  name,
  busyLabel,
  onFile,
}: {
  label: string;
  /** The same, said whole for those who do not see what the button is next to. */
  name?: string;
  busyLabel: string;
  onFile: (file: File) => Promise<void>;
}) {
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  async function picked(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    setBusy(true);
    try {
      await onFile(file);
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <input ref={input} type="file" className="hidden" onChange={(e) => void picked(e)} />
      <Button variant="outline" size="sm" aria-label={busy ? undefined : name} title={busy ? undefined : name} onClick={() => input.current?.click()} disabled={busy}>
        <UploadIcon />
        {busy ? busyLabel : label}
      </Button>
    </>
  );
}
