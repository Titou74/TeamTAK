// The data packages of an event, as each card of its board shows them: every group has its
// own, and the observers theirs. Those who run the event send them from here, instead of
// going through a team of each group.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { DownloadIcon, FileArchiveIcon, Trash2Icon } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { ConfirmDialog } from "@/components/confirm-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { UploadButton } from "@/components/upload-button";
import type { EventFilesApi } from "@/lib/api";
import { saveBlob } from "@/lib/download";
import { formatBytes, formatDateTime, formatMegabytes } from "@/lib/format";
import { useNotifyError } from "@/lib/hooks";
import type { EventDataPackage, EventFiles } from "@/lib/types";

/** What names the observers where a group has its identifier. */
const OBSERVERS = "observers";

/** The data packages of an event, and what can be done with them. */
export interface EventPackages {
  /** Undefined until they are read, or when they cannot be. */
  files: EventFiles | undefined;
  pending: boolean;
  error: unknown;
  /** Sends a file to one group (its identifier) or to the observers; `said` is what the confirmation reads. */
  send: (file: File, group: string, said: (name: string) => string) => Promise<void>;
  download: (file: EventDataPackage) => Promise<void>;
  remove: (file: EventDataPackage) => Promise<void>;
}

/** Reads the data packages of an event for those who run it; undefined for everyone else. */
export function useEventPackages({ eventId, filesApi, scope, enabled }: { eventId: string; filesApi: EventFilesApi; scope: string; enabled: boolean }): EventPackages | undefined {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const notifyError = useNotifyError();
  const queryKey = ["event-files", scope, eventId];
  const query = useQuery({ queryKey, queryFn: filesApi.list, enabled, retry: false, refetchInterval: 60_000 });
  const files = query.data;
  // The team pages list them too, for the teams of the group they went to.
  const reload = () => Promise.all([queryClient.invalidateQueries({ queryKey }), queryClient.invalidateQueries({ queryKey: ["files"] })]);

  async function send(file: File, group: string, said: (name: string) => string) {
    if (!files) return;
    if (file.size > files.max_bytes) {
      toast.error(t("files.tooLarge", { size: formatMegabytes(files.max_mb) }));
      return;
    }
    try {
      const sent = await filesApi.send(file, group);
      await reload();
      toast.success(said(sent.name));
    } catch (e) {
      notifyError(e);
      await reload();
    }
  }

  async function download(file: EventDataPackage) {
    try {
      const { name, blob } = await filesApi.content(file.key);
      saveBlob(name, blob);
    } catch (e) {
      notifyError(e);
    }
  }

  async function remove(file: EventDataPackage) {
    try {
      await filesApi.remove(file.key);
      await reload();
      toast.success(t("files.delete.done", { name: file.name }));
    } catch (e) {
      notifyError(e);
      await reload();
    }
  }

  return enabled ? { files, pending: query.isPending, error: query.error, send, download, remove } : undefined;
}

function PackageRow({ file, onDownload, onRemove }: { file: EventDataPackage; onDownload: () => void; onRemove: () => void }) {
  const { t } = useTranslation();
  return (
    <li className="flex items-start gap-2 py-2">
      <FileArchiveIcon className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
      <div className="min-w-0 flex-1">
        <p className="text-sm font-medium wrap-anywhere">{file.name}</p>
        <p className="text-xs text-muted-foreground">
          {formatBytes(file.size)} · {formatDateTime(file.submitted_at)}
          {file.sender && <> · {t("events.page.files.sentBy", { name: file.sender })}</>}
        </p>
        {file.shared && (
          <Badge variant="secondary" className="mt-1" title={t("events.page.files.sharedHelp")}>
            {t("events.page.files.shared")}
          </Badge>
        )}
      </div>
      <div className="flex shrink-0 gap-0.5">
        <Button variant="ghost" size="icon-sm" aria-label={t("files.download", { name: file.name })} title={t("files.download", { name: file.name })} onClick={onDownload}>
          <DownloadIcon />
        </Button>
        <Button variant="ghost" size="icon-sm" aria-label={t("files.delete.action", { name: file.name })} title={t("files.delete.action", { name: file.name })} onClick={onRemove}>
          <Trash2Icon />
        </Button>
      </div>
    </li>
  );
}

/** Some data packages, each to download or to remove, after a confirmation. */
function PackageList({ packages, from }: { packages: EventDataPackage[]; from: EventPackages }) {
  const { t } = useTranslation();
  const [removing, setRemoving] = useState<EventDataPackage | null>(null);
  return (
    <>
      <ul className="divide-y">
        {packages.map((file) => (
          <PackageRow key={file.key} file={file} onDownload={() => void from.download(file)} onRemove={() => setRemoving(file)} />
        ))}
      </ul>
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title={t("files.delete.title", { name: removing?.name ?? "" })}
        description={<p>{removing?.shared ? t("events.page.files.deleteSharedText") : t("events.page.files.deleteText")}</p>}
        confirmLabel={t("files.delete.confirm")}
        destructive
        onConfirm={() => (removing ? from.remove(removing) : Promise.resolve())}
      />
    </>
  );
}

/**
 * The data packages of one card of the board, a group's or the observers', and the sending of
 * one: whoever prepares a group finds its teams and its files in the same place.
 */
export function ColumnPackages({ from, group }: { from: EventPackages; /** Null for the observers. */ group: { id: string; name: string } | null }) {
  const { t } = useTranslation();
  const { files } = from;
  const own = group ? files?.groups.find((known) => known.id === group.id) : files?.observers;
  return (
    <div className="space-y-1 px-3 py-2.5">
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5">
        <h4 className="text-xs font-medium text-muted-foreground">{group ? t("events.page.files.title") : t("events.page.files.observers.title")}</h4>
        {own && files?.can_send && (
          <UploadButton
            label={t("files.packages.send")}
            name={group ? t("events.page.files.group.send", { group: group.name }) : t("events.page.files.observers.send")}
            busyLabel={t("files.sending")}
            onFile={(file) =>
              group
                ? from.send(file, group.id, (name) => t("events.page.files.sent", { name, group: group.name }))
                : from.send(file, OBSERVERS, (name) => t("events.page.files.sentObservers", { name }))
            }
          />
        )}
      </div>
      {!own ? (
        <p className="text-sm text-muted-foreground">{t("common.loading")}</p>
      ) : own.packages.length === 0 ? (
        <p className="text-sm text-muted-foreground">{t("events.page.files.none")}</p>
      ) : (
        <PackageList packages={own.packages} from={from} />
      )}
    </div>
  );
}

/** The data packages of the groups that were deleted since: they only wait to be removed. */
export function OrphanedPackages({ from }: { from: EventPackages }) {
  const { t } = useTranslation();
  const orphaned = from.files?.orphaned ?? [];
  if (orphaned.length === 0) return null;
  return (
    <section className="space-y-1 rounded-lg border border-dashed p-3">
      <h3 className="text-sm font-semibold">{t("events.page.files.orphaned.title")}</h3>
      <p className="text-xs text-muted-foreground">{t("events.page.files.orphaned.help")}</p>
      <PackageList packages={orphaned} from={from} />
    </section>
  );
}

/** What a data package is here, said once for every card. */
export function PackagesHelp({ from, scheduled }: { from: EventPackages; scheduled: boolean }) {
  const { t } = useTranslation();
  if (!from.files) return null;
  return (
    <p className="text-xs text-muted-foreground">
      {t("events.page.files.description")} {from.files.can_send && t("events.page.files.help", { size: formatMegabytes(from.files.max_mb) })}{" "}
      {scheduled && t("events.page.files.scheduledHelp")}
    </p>
  );
}
