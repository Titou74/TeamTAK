import { useQuery, useQueryClient } from "@tanstack/react-query";
import { MapPinIcon, PlusIcon, Trash2Icon, TriangleAlertIcon, UploadIcon } from "lucide-react";
import { useId, useRef, useState, type ChangeEvent } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { ConfirmDialog } from "@/components/confirm-dialog";
import { CheckAgainButton, MapRow, MapsByRegion, MapTermsBadge, uploadFiles, UploadResults, useRegionName } from "@/components/maps-section";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Select } from "@/components/ui/select";
import { currentLanguage } from "@/i18n";
import { api } from "@/lib/api";
import { useErrorText, useNotifyError } from "@/lib/hooks";
import { isCountry, sortRegions } from "@/lib/regions";
import type { AdminMapSource, MapUploadResult } from "@/lib/types";

/** Asks which zone maps cover; nothing is chosen beforehand, unless they have one already. */
function RegionDialog({
  title,
  description,
  regions,
  current,
  confirmLabel,
  onConfirm,
  onClose,
}: {
  title: string;
  description: string;
  regions: string[];
  current?: string | null;
  confirmLabel: string;
  onConfirm: (region: string) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const regionName = useRegionName();
  const [region, setRegion] = useState(current ?? "");
  const sorted = sortRegions(regions, regionName, currentLanguage());
  const options = (codes: string[]) =>
    codes.map((code) => (
      <option key={code} value={code}>
        {regionName(code)}
      </option>
    ));
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent closeLabel={t("common.close")}>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        <div className="space-y-2">
          <Label htmlFor={id}>{t("maps.region.label")}</Label>
          <Select id={id} value={region} onChange={(e) => setRegion(e.target.value)}>
            <option value="" disabled>
              {t("maps.region.choose")}
            </option>
            <optgroup label={t("maps.region.wide")}>{options(sorted.filter((code) => !isCountry(code)))}</optgroup>
            <optgroup label={t("maps.region.countries")}>{options(sorted.filter(isCountry))}</optgroup>
          </Select>
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button disabled={region === ""} onClick={() => onConfirm(region)}>
            {confirmLabel}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/** Administration: the map sources the teams and events pick their maps from. */
export function MapCatalogueTab() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const errorText = useErrorText();
  const notifyError = useNotifyError();
  const input = useRef<HTMLInputElement>(null);
  const [uploading, setUploading] = useState(false);
  const [results, setResults] = useState<MapUploadResult[]>([]);
  const regionName = useRegionName();
  const [removing, setRemoving] = useState<AdminMapSource | null>(null);
  const [adding, setAdding] = useState(false);
  const [moving, setMoving] = useState<AdminMapSource | null>(null);
  // The zone chosen for the files about to be picked.
  const region = useRef("");
  const query = useQuery({ queryKey: ["admin", "map-sources"], queryFn: api.mapCatalogue });
  const reload = () => Promise.all([queryClient.invalidateQueries({ queryKey: ["admin", "map-sources"] }), queryClient.invalidateQueries({ queryKey: ["maps"] })]);

  if (query.isPending) return <p className="text-sm text-muted-foreground">{t("common.loading")}</p>;
  if (query.isError) {
    return (
      <Alert variant="destructive">
        <AlertDescription>{errorText(query.error)}</AlertDescription>
      </Alert>
    );
  }
  const { sources, suggestions, regions, limits } = query.data;
  const catalogue = sources.filter((s) => s.team_id === null);
  const ofTeams = sources
    .filter((s) => s.team_id !== null)
    .sort((a, b) => (a.team_name ?? "").localeCompare(b.team_name ?? "", currentLanguage()) || a.name.localeCompare(b.name, currentLanguage()));
  const missing = suggestions.filter((s) => !s.present);

  async function upload(event: ChangeEvent<HTMLInputElement>) {
    const files = [...(event.target.files ?? [])];
    event.target.value = "";
    if (files.length === 0) return;
    setUploading(true);
    try {
      const done = await uploadFiles(files, limits.upload_bytes, (name, data) => api.uploadMapSource(name, data, region.current));
      setResults(done.results);
      const stored = done.results.filter((r) => r.outcome === "added" || r.outcome === "updated").length;
      if (stored > 0) toast.success(t("maps.catalogue.uploaded", { count: stored }));
      if (!done.synced) toast.warning(t("maps.choose.pendingSync"));
    } catch (e) {
      notifyError(e);
    } finally {
      setUploading(false);
      await reload();
    }
  }

  function pickFiles(chosen: string) {
    region.current = chosen;
    setAdding(false);
    input.current?.click();
  }

  async function move(source: AdminMapSource, chosen: string) {
    setMoving(null);
    try {
      await api.setMapSourceRegion(source.id, chosen);
      await reload();
      toast.success(t("maps.region.changed", { name: source.name, region: regionName(chosen) }));
    } catch (e) {
      notifyError(e);
    }
  }

  async function addSuggestion(key: string) {
    try {
      const answer = await api.addMapSuggestions([key]);
      setResults(answer.results);
      await reload();
    } catch (e) {
      notifyError(e);
    }
  }

  async function remove(source: AdminMapSource) {
    try {
      const answer = await api.removeMapSource(source.id);
      await reload();
      if (answer.synced) toast.success(t("maps.catalogue.removed", { name: source.name }));
      else toast.warning(t("maps.choose.pendingSync"));
    } catch (e) {
      notifyError(e);
    }
  }

  const actions = (source: AdminMapSource) => (
    <>
      <span className="text-xs text-muted-foreground">{t("maps.catalogue.uses", { teams: source.teams, events: source.events })}</span>
      {source.team_id === null && (
        <Button
          variant="ghost"
          size="icon-sm"
          aria-label={t("maps.region.change", { name: source.name })}
          title={t("maps.region.change", { name: source.name })}
          onClick={() => setMoving(source)}
        >
          <MapPinIcon />
        </Button>
      )}
      <CheckAgainButton source={source} onChecked={reload} />
      <Button variant="ghost" size="icon-sm" aria-label={t("maps.catalogue.remove", { name: source.name })} onClick={() => setRemoving(source)}>
        <Trash2Icon />
      </Button>
    </>
  );

  return (
    <div className="space-y-4">
      {sources.some((s) => s.terms === "restricted") && (
        <Alert>
          <TriangleAlertIcon />
          <AlertTitle>{t("maps.catalogue.restrictedTitle")}</AlertTitle>
          <AlertDescription>{t("maps.catalogue.restrictedText")}</AlertDescription>
        </Alert>
      )}
      <Card>
        <CardHeader>
          <CardTitle>{t("maps.catalogue.title", { count: catalogue.length })}</CardTitle>
          <CardDescription>{t("maps.catalogue.description")}</CardDescription>
          <CardAction>
            <input
              ref={input}
              type="file"
              multiple
              accept=".xml,.zip,text/xml,application/xml,application/zip"
              className="hidden"
              onChange={(e) => void upload(e)}
            />
            <Button variant="outline" onClick={() => setAdding(true)} disabled={uploading}>
              <UploadIcon />
              {uploading ? t("maps.addSource.checking") : t("maps.catalogue.upload")}
            </Button>
          </CardAction>
        </CardHeader>
        <CardContent className="space-y-4">
          <p className="text-xs text-muted-foreground">{t("maps.catalogue.uploadHelp", { max: limits.files })}</p>
          {results.length > 0 && <UploadResults results={results} />}
          {catalogue.length === 0 ? (
            <p className="text-sm text-muted-foreground">{t("maps.catalogue.none")}</p>
          ) : (
            <MapsByRegion items={catalogue}>
              {(source) => (
                <MapRow key={source.id} source={source}>
                  {actions(source)}
                </MapRow>
              )}
            </MapsByRegion>
          )}
        </CardContent>
      </Card>

      {missing.length > 0 && (
        <Card>
          <CardHeader>
            <CardTitle>{t("maps.suggestions.title")}</CardTitle>
            <CardDescription>{t("maps.suggestions.description")}</CardDescription>
          </CardHeader>
          <CardContent>
            <MapsByRegion items={missing}>
              {(suggestion) => (
                <li key={suggestion.key} className="flex flex-wrap items-center gap-3 py-2.5">
                  <div className="min-w-0 flex-1 space-y-0.5 max-sm:basis-full">
                    <p className="text-sm font-medium">{suggestion.name}</p>
                    <p className="text-xs text-muted-foreground">{t(`maps.suggestion.${suggestion.key}`)}</p>
                  </div>
                  <MapTermsBadge terms={suggestion.terms} />
                  <Button variant="outline" size="sm" onClick={() => void addSuggestion(suggestion.key)}>
                    <PlusIcon />
                    {t("maps.suggestions.add")}
                  </Button>
                </li>
              )}
            </MapsByRegion>
          </CardContent>
        </Card>
      )}

      <Card>
        <CardHeader>
          <CardTitle>{t("maps.teamSources.title", { count: ofTeams.length })}</CardTitle>
          <CardDescription>{t("maps.teamSources.description")}</CardDescription>
        </CardHeader>
        <CardContent>
          {ofTeams.length === 0 ? (
            <p className="text-sm text-muted-foreground">{t("maps.teamSources.none")}</p>
          ) : (
            <ul className="divide-y">
              {ofTeams.map((source) => (
                <MapRow key={source.id} source={source} showOwner>
                  {actions(source)}
                </MapRow>
              ))}
            </ul>
          )}
        </CardContent>
      </Card>

      {adding && (
        <RegionDialog
          title={t("maps.catalogue.upload")}
          description={t("maps.region.uploadHelp")}
          regions={regions}
          confirmLabel={t("maps.region.pickFiles")}
          onConfirm={pickFiles}
          onClose={() => setAdding(false)}
        />
      )}
      {moving && (
        <RegionDialog
          title={t("maps.region.changeTitle", { name: moving.name })}
          description={t("maps.region.changeHelp")}
          regions={regions}
          current={moving.region}
          confirmLabel={t("common.save")}
          onConfirm={(chosen) => void move(moving, chosen)}
          onClose={() => setMoving(null)}
        />
      )}

      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title={t("maps.catalogue.removeTitle", { name: removing?.name ?? "" })}
        description={<p>{t("maps.catalogue.removeText", { teams: removing?.teams ?? 0, events: removing?.events ?? 0 })}</p>}
        confirmLabel={t("maps.catalogue.removeConfirm")}
        destructive
        onConfirm={() => (removing ? remove(removing) : Promise.resolve())}
      />
    </div>
  );
}
