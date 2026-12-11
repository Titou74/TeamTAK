// The data packages of an event, group by group: each group has its own, and the observers
// theirs. Those who run the event send them from here, instead of going through a team of
// each group.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { DownloadIcon, EyeIcon, FileArchiveIcon, Trash2Icon } from "lucide-react";
import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { ConfirmDialog } from "@/components/confirm-dialog";
import type { Board } from "@/components/event-groups";
import { UploadButton } from "@/components/files-section";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import type { EventFilesApi } from "@/lib/api";
import { saveBlob } from "@/lib/download";
import { formatBytes, formatDateTime, formatList, formatMegabytes } from "@/lib/format";
import { useErrorText, useNotifyError } from "@/lib/hooks";
import type { EventDataPackage, EventFiles, TeamEvent } from "@/lib/types";

/** What names the observers where a group has its identifier. */
const OBSERVERS = "observers";

/** Who plays in each group, by the group's identifier, and who observes: who a package reaches. */
function whoIsWhere(board: Board, groups: EventFiles["groups"]): { players: Map<string, string[]>; observers: string[] } {
  const first = groups[0]?.id;
  const known = (id: string | null | undefined) => (id && groups.some((group) => group.id === id) ? id : first);
  const players = new Map<string, string[]>();
  const observers: string[] = [];
  for (const team of board.teams) {
    if (team.status !== "host" && team.status !== "accepted") continue;
    if (team.placement?.role === "observer") observers.push(team.name);
    else {
      // A team nobody placed plays in the first group.
      const group = known(team.placement?.group_id);
      if (group) players.set(group, [...(players.get(group) ?? []), team.name]);
    }
    // Its accesses placed apart from it, among the observers.
    for (const access of team.accesses) {
      if (access.placement?.role === "observer") observers.push(access.username);
    }
  }
  return { players, observers };
}

function PackageRow({ file, onDownload, onRemove }: { file: EventDataPackage; onDownload: () => void; onRemove: () => void }) {
  const { t } = useTranslation();
  return (
    <li className="flex flex-wrap items-center gap-3 py-2">
      <FileArchiveIcon className="size-4 shrink-0 text-muted-foreground" />
      <div className="min-w-0 flex-1 space-y-0.5">
        <p className="truncate text-sm font-medium">{file.name}</p>
        <p className="text-xs text-muted-foreground">
          {formatBytes(file.size)} · {formatDateTime(file.submitted_at)}
          {file.sender && <> · {t("events.page.files.sentBy", { name: file.sender })}</>}
        </p>
      </div>
      {file.shared && (
        <Badge variant="secondary" title={t("events.page.files.sharedHelp")}>
          {t("events.page.files.shared")}
        </Badge>
      )}
      <Button variant="ghost" size="icon-sm" aria-label={t("files.download", { name: file.name })} title={t("files.download", { name: file.name })} onClick={onDownload}>
        <DownloadIcon />
      </Button>
      <Button variant="ghost" size="icon-sm" aria-label={t("files.delete.action", { name: file.name })} title={t("files.delete.action", { name: file.name })} onClick={onRemove}>
        <Trash2Icon />
      </Button>
    </li>
  );
}

/** One group of the event, or its observers: who it is, its data packages, and the sending of one. */
function Section({
  title,
  who,
  note,
  packages,
  empty,
  send,
  onDownload,
  onRemove,
}: {
  title: ReactNode;
  /** Who gets its packages. */
  who: string;
  note?: ReactNode;
  packages: EventDataPackage[];
  empty: string;
  /** Absent once nothing more can be sent. */
  send?: ReactNode;
  onDownload: (file: EventDataPackage) => void;
  onRemove: (file: EventDataPackage) => void;
}) {
  return (
    <section className="space-y-1 rounded-lg border p-3">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <div className="min-w-0 flex-1">
          <h3 className="flex items-center gap-1.5 text-sm font-semibold">{title}</h3>
          <p className="text-xs text-muted-foreground">{who}</p>
        </div>
        {send}
      </div>
      {note && <p className="text-xs text-muted-foreground">{note}</p>}
      {packages.length === 0 ? (
        <p className="py-1 text-sm text-muted-foreground">{empty}</p>
      ) : (
        <ul className="divide-y">
          {packages.map((file) => (
            <PackageRow key={file.key} file={file} onDownload={() => onDownload(file)} onRemove={() => onRemove(file)} />
          ))}
        </ul>
      )}
    </section>
  );
}

/** The data packages of each group of the event and of its observers, for those who run it. */
export function EventFilesCard({ event, board, filesApi, scope }: { event: TeamEvent; board: Board; filesApi: EventFilesApi; scope: string }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const errorText = useErrorText();
  const notifyError = useNotifyError();
  const [removing, setRemoving] = useState<EventDataPackage | null>(null);
  const queryKey = ["event-files", scope, event.id];
  const query = useQuery({ queryKey, queryFn: filesApi.list, retry: false, refetchInterval: 60_000 });
  const files = query.data;
  // The team pages list them too, for the teams of the group they went to.
  const reload = () => Promise.all([queryClient.invalidateQueries({ queryKey }), queryClient.invalidateQueries({ queryKey: ["files"] })]);

  /** Sends a file to one group (its identifier) or to the observers; `said` is what the confirmation reads. */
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

  const where = files ? whoIsWhere(board, files.groups) : null;
  return (
    <Card>
      <CardHeader>
        <CardTitle>{t("events.page.files.title")}</CardTitle>
        <CardDescription>{t("events.page.files.description")}</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        {query.isPending && <p className="text-sm text-muted-foreground">{t("common.loading")}</p>}
        {query.isError && (
          <Alert variant="destructive">
            <AlertDescription>{errorText(query.error)}</AlertDescription>
          </Alert>
        )}
        {files &&
          where &&
          files.groups.map((group) => {
            const playing = where.players.get(group.id) ?? [];
            return (
              <Section
                key={group.id}
                title={group.name}
                who={playing.length > 0 ? formatList(playing) : t("events.page.files.group.noTeam")}
                packages={group.packages}
                empty={t("events.page.files.group.none")}
                send={
                  files.can_send && (
                    <UploadButton
                      label={t("events.page.files.group.send", { group: group.name })}
                      busyLabel={t("files.sending")}
                      onFile={(file) => send(file, group.id, (name) => t("events.page.files.sent", { name, group: group.name }))}
                    />
                  )
                }
                onDownload={(file) => void download(file)}
                onRemove={setRemoving}
              />
            );
          })}
        {files?.observers && where && (
          <Section
            title={
              <>
                <EyeIcon className="size-4 text-muted-foreground" />
                {t("events.page.files.observers.title")}
              </>
            }
            who={where.observers.length > 0 ? formatList(where.observers) : t("events.page.files.observers.nobody")}
            note={
              <>
                {t("events.page.files.observers.help")} <span className="font-mono wrap-anywhere text-foreground">{files.observers.channel}</span>
              </>
            }
            packages={files.observers.packages}
            empty={t("events.page.files.observers.none")}
            send={
              files.can_send && (
                <UploadButton
                  label={t("events.page.files.observers.send")}
                  busyLabel={t("files.sending")}
                  onFile={(file) => send(file, OBSERVERS, (name) => t("events.page.files.sentObservers", { name }))}
                />
              )
            }
            onDownload={(file) => void download(file)}
            onRemove={setRemoving}
          />
        )}
        {files && files.orphaned.length > 0 && (
          <Section
            title={t("events.page.files.orphaned.title")}
            who={t("events.page.files.orphaned.help")}
            packages={files.orphaned}
            empty=""
            onDownload={(file) => void download(file)}
            onRemove={setRemoving}
          />
        )}
        {files && event.phase === "scheduled" && <p className="text-xs text-muted-foreground">{t("events.page.files.scheduledHelp")}</p>}
        {files?.can_send && <p className="text-xs text-muted-foreground">{t("events.page.files.help", { size: formatMegabytes(files.max_mb) })}</p>}
      </CardContent>
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title={t("files.delete.title", { name: removing?.name ?? "" })}
        description={<p>{removing?.shared ? t("events.page.files.deleteSharedText") : t("events.page.files.deleteText")}</p>}
        confirmLabel={t("files.delete.confirm")}
        destructive
        onConfirm={() => (removing ? remove(removing) : Promise.resolve())}
      />
    </Card>
  );
}
