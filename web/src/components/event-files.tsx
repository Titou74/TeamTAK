// The data packages of an event: what those who run it send to its groups in one go, from
// the event's page, instead of team by team from each team's page.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { DownloadIcon, FileArchiveIcon, PaperclipIcon, SendIcon, Trash2Icon } from "lucide-react";
import { useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { ConfirmDialog } from "@/components/confirm-dialog";
import type { Board } from "@/components/event-groups";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import type { EventFilesApi } from "@/lib/api";
import { saveBlob } from "@/lib/download";
import { formatBytes, formatDateTime, formatList, formatMegabytes } from "@/lib/format";
import { useErrorText, useNotifyError } from "@/lib/hooks";
import type { EventDataPackage, EventFiles, TeamEvent } from "@/lib/types";

type Group = EventFiles["groups"][number];

/** The teams that play in each group, by the group's identifier: who a package sent to it reaches. */
function teamsByGroup(board: Board, groups: Group[]): Map<string, string[]> {
  const first = groups[0]?.id;
  const teams = new Map<string, string[]>();
  for (const team of board.teams) {
    if (team.status !== "host" && team.status !== "accepted") continue;
    if (team.placement?.role === "observer") continue;
    // A team nobody placed plays in the first group.
    const placed = team.placement?.group_id;
    const group = placed && groups.some((g) => g.id === placed) ? placed : first;
    if (group) teams.set(group, [...(teams.get(group) ?? []), team.name]);
  }
  return teams;
}

/** Picks a file and the groups it goes to, then sends it. */
function SendDialog({
  event,
  files,
  board,
  filesApi,
  onClose,
  onSent,
}: {
  event: TeamEvent;
  files: EventFiles;
  board: Board;
  filesApi: EventFilesApi;
  onClose: () => void;
  onSent: () => Promise<unknown>;
}) {
  const { t } = useTranslation();
  const notifyError = useNotifyError();
  const input = useRef<HTMLInputElement>(null);
  const [file, setFile] = useState<File | null>(null);
  // Every group unless the organiser unticks some.
  const [left, setLeft] = useState<Set<string>>(() => new Set());
  const [pending, setPending] = useState(false);
  const { groups } = files;
  const teams = teamsByGroup(board, groups);
  const chosen = groups.filter((group) => !left.has(group.id));
  const tooLarge = file !== null && file.size > files.max_bytes;

  function toggle(id: string, on: boolean) {
    const next = new Set(left);
    if (on) next.delete(id);
    else next.add(id);
    setLeft(next);
  }

  async function submit(submitted: FormEvent) {
    submitted.preventDefault();
    if (!file || tooLarge || chosen.length === 0) return;
    setPending(true);
    try {
      // Every group: said without naming them, so that one added a moment ago is in.
      const sent = await filesApi.send(file, chosen.length === groups.length ? undefined : chosen.map((group) => group.id));
      await onSent();
      const to = sent.every_group ? t("events.page.files.toEvery") : formatList(groups.filter((g) => sent.group_ids.includes(g.id)).map((g) => g.name));
      const said = { name: sent.name, groups: to };
      toast.success(sent.wrapped ? t("events.page.files.sentWrapped", said) : t("events.page.files.sent", said));
      onClose();
    } catch (e) {
      notifyError(e);
      await onSent();
    } finally {
      setPending(false);
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-xl" closeLabel={t("common.close")}>
        <form onSubmit={(e) => void submit(e)} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>{t("events.page.files.send.title", { event: event.name })}</DialogTitle>
            <DialogDescription>{t("events.page.files.send.description", { size: formatMegabytes(files.max_mb) })}</DialogDescription>
          </DialogHeader>
          <div className="space-y-1.5">
            <p className="text-sm font-medium">{t("events.page.files.send.file")}</p>
            <input ref={input} type="file" className="hidden" onChange={(e) => setFile(e.target.files?.[0] ?? null)} />
            <div className="flex flex-wrap items-center gap-3">
              <Button type="button" variant="outline" onClick={() => input.current?.click()}>
                <PaperclipIcon />
                {file ? t("events.page.files.send.change") : t("events.page.files.send.pick")}
              </Button>
              {file && (
                <p className="min-w-0 flex-1 truncate text-sm">
                  {file.name} <span className="text-muted-foreground">· {formatBytes(file.size)}</span>
                </p>
              )}
            </div>
            {tooLarge && <p className="text-sm text-destructive">{t("files.tooLarge", { size: formatMegabytes(files.max_mb) })}</p>}
          </div>
          {groups.length > 1 ? (
            <fieldset className="space-y-1.5">
              <legend className="text-sm font-medium">{t("events.page.files.send.groups")}</legend>
              <ul className="max-h-[40vh] divide-y overflow-y-auto rounded-lg border px-3">
                {groups.map((group) => {
                  const playing = teams.get(group.id) ?? [];
                  return (
                    <li key={group.id}>
                      <label className="flex cursor-pointer items-start gap-3 py-2.5">
                        <input type="checkbox" className="mt-0.5 size-4 accent-primary" checked={!left.has(group.id)} onChange={(e) => toggle(group.id, e.target.checked)} />
                        <span className="min-w-0 flex-1">
                          <span className="block text-sm font-medium">{group.name}</span>
                          <span className="block text-xs text-muted-foreground">{playing.length > 0 ? formatList(playing) : t("events.page.files.send.noTeam")}</span>
                        </span>
                      </label>
                    </li>
                  );
                })}
              </ul>
              {chosen.length === 0 && <p className="text-sm text-destructive">{t("events.page.files.send.noGroup")}</p>}
            </fieldset>
          ) : (
            <p className="text-sm text-muted-foreground">{t("events.page.files.send.oneGroup")}</p>
          )}
          <p className="text-xs text-muted-foreground">{t("events.page.files.send.observers")}</p>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" disabled={pending || !file || tooLarge || chosen.length === 0}>
              <SendIcon />
              {pending ? t("files.sending") : chosen.length === groups.length ? t("events.page.files.send.submitEvery") : t("events.page.files.send.submit", { count: chosen.length })}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function PackageRow({ file, groups, onDownload, onRemove }: { file: EventDataPackage; groups: Group[]; onDownload: () => void; onRemove: () => void }) {
  const { t } = useTranslation();
  const holding = groups.filter((group) => file.group_ids.includes(group.id));
  return (
    <li className="flex flex-wrap items-center gap-3 py-2.5">
      <FileArchiveIcon className="size-4 shrink-0 text-muted-foreground" />
      <div className="min-w-0 flex-1 space-y-0.5">
        <p className="truncate text-sm font-medium">{file.name}</p>
        <p className="text-xs text-muted-foreground">
          {formatBytes(file.size)} · {formatDateTime(file.submitted_at)}
          {file.sender && <> · {t("events.page.files.sentBy", { name: file.sender })}</>}
        </p>
      </div>
      {/* With a single group there is nothing to tell apart. */}
      {file.every_group ? (
        groups.length > 1 && <Badge variant="secondary">{t("events.page.files.everyGroup")}</Badge>
      ) : holding.length > 0 ? (
        holding.map((group) => (
          <Badge key={group.id} variant="outline">
            {group.name}
          </Badge>
        ))
      ) : (
        <Badge variant="outline" title={t("events.page.files.noGroupLeftHelp")}>
          {t("events.page.files.noGroupLeft")}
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

/** The data packages sent to the groups of the event, and the sending of one, for those who run it. */
export function EventFilesCard({ event, board, filesApi, scope }: { event: TeamEvent; board: Board; filesApi: EventFilesApi; scope: string }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const errorText = useErrorText();
  const notifyError = useNotifyError();
  const [sending, setSending] = useState(false);
  const [removing, setRemoving] = useState<EventDataPackage | null>(null);
  const queryKey = ["event-files", scope, event.id];
  const query = useQuery({ queryKey, queryFn: filesApi.list, retry: false, refetchInterval: 60_000 });
  const files = query.data;
  // The team pages list them too, for the teams of the groups they went to.
  const reload = () => Promise.all([queryClient.invalidateQueries({ queryKey }), queryClient.invalidateQueries({ queryKey: ["files"] })]);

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

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t("events.page.files.title")}</CardTitle>
        <CardDescription>{t("events.page.files.description")}</CardDescription>
        {files?.can_send && (
          <CardAction>
            <Button variant="outline" onClick={() => setSending(true)}>
              <SendIcon />
              {t("events.page.files.send.action")}
            </Button>
          </CardAction>
        )}
      </CardHeader>
      <CardContent className="space-y-2">
        {query.isPending && <p className="text-sm text-muted-foreground">{t("common.loading")}</p>}
        {query.isError && (
          <Alert variant="destructive">
            <AlertDescription>{errorText(query.error)}</AlertDescription>
          </Alert>
        )}
        {files &&
          (files.packages.length === 0 ? (
            <p className="text-sm text-muted-foreground">{t("events.page.files.none")}</p>
          ) : (
            <ul className="divide-y">
              {files.packages.map((file) => (
                <PackageRow key={file.key} file={file} groups={files.groups} onDownload={() => void download(file)} onRemove={() => setRemoving(file)} />
              ))}
            </ul>
          ))}
        {files && event.phase === "scheduled" && <p className="text-xs text-muted-foreground">{t("events.page.files.scheduledHelp")}</p>}
        {files?.can_send && <p className="text-xs text-muted-foreground">{t("events.page.files.help")}</p>}
      </CardContent>
      {sending && files && <SendDialog event={event} files={files} board={board} filesApi={filesApi} onClose={() => setSending(false)} onSent={reload} />}
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title={t("files.delete.title", { name: removing?.name ?? "" })}
        description={<p>{t("events.page.files.deleteText")}</p>}
        confirmLabel={t("files.delete.confirm")}
        destructive
        onConfirm={() => (removing ? remove(removing) : Promise.resolve())}
      />
    </Card>
  );
}
