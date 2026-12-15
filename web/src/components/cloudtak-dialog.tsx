import { ChevronRightIcon, ExternalLinkIcon } from "lucide-react";
import { useId, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import { Button, buttonVariants } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import type { MyTeam } from "@/lib/types";

interface CloudTakDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  url: string;
  teams: MyTeam[];
}

/**
 * Shown before CloudTAK opens from the menu. Its sign-in page does not say which account it asks
 * for, and people try the one they use here, which has no password: this says that it is a team's
 * access, and the way to it.
 */
export function CloudTakDialog({ open, onOpenChange, url, teams }: CloudTakDialogProps) {
  const { t } = useTranslation();
  const pathId = useId();
  const close = () => onOpenChange(false);
  const link = (to: string, label: string) => (
    <Link to={to} onClick={close} className="rounded-sm font-medium underline underline-offset-3 hover:text-primary">
      {label}
    </Link>
  );
  // Only an active team has accesses. With several, the person chooses theirs on the home page.
  const active = teams.filter((team) => team.status === "active");
  const path: ReactNode[] = [
    link("/", t("nav.teams")),
    active.length === 1 ? link(`/teams/${active[0].id}`, active[0].name) : t("cloudtak.yourTeam"),
    t("team.tabs.access"),
    t("access.tabs.cloudtak"),
  ];

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-h-[92svh] overflow-y-auto sm:max-w-md" closeLabel={t("common.close")}>
        <DialogHeader>
          <DialogTitle>{t("cloudtak.title")}</DialogTitle>
          <DialogDescription>{t("cloudtak.text")}</DialogDescription>
        </DialogHeader>
        <div className="space-y-2 rounded-lg border bg-card p-3">
          <p id={pathId} className="font-medium">
            {t("cloudtak.where")}
          </p>
          <ol aria-labelledby={pathId} className="flex flex-wrap items-center gap-x-1 gap-y-0.5">
            {path.map((step, index) => (
              <li key={index} className="flex min-w-0 items-center gap-1">
                <span className="min-w-0 break-words">{step}</span>
                {index < path.length - 1 && <ChevronRightIcon aria-hidden className="size-3.5 shrink-0 text-muted-foreground" />}
              </li>
            ))}
          </ol>
        </div>
        <p className="text-xs text-muted-foreground">{t("cloudtak.newTab")}</p>
        <DialogFooter>
          <Button type="button" variant="outline" onClick={close}>
            {t("common.cancel")}
          </Button>
          <a href={url} target="_blank" rel="noreferrer" className={buttonVariants()} onClick={close}>
            <ExternalLinkIcon />
            {t("access.cloudtak.open")}
          </a>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
