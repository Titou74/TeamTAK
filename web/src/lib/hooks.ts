import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { api, ApiError } from "./api";
import { currentEvents, todosOf } from "./todo";
import type { Me } from "./types";

/** The signed-in account, or `null` when nobody is signed in. */
export function useMe() {
  return useQuery<Me | null>({
    queryKey: ["me"],
    queryFn: async () => {
      try {
        return await api.me();
      } catch (e) {
        if (e instanceof ApiError && e.status === 401) return null;
        throw e;
      }
    },
    staleTime: 30_000,
  });
}

/**
 * What the UI needs before anyone is signed in: languages, login timings, the server's name.
 * `refetchOnFocus` asks again each time the tab comes back to the front (the sign-in page, so
 * that a rescue code made in a terminal meanwhile is offered).
 */
export function usePublicConfig({ refetchOnFocus = false }: { refetchOnFocus?: boolean } = {}) {
  return useQuery({
    queryKey: ["config"],
    queryFn: api.config,
    staleTime: Infinity,
    ...(refetchOnFocus && { refetchOnWindowFocus: "always" as const }),
  });
}

/** Turns an API error code into a sentence in the current language. */
export function useErrorText() {
  const { t, i18n } = useTranslation();
  return useCallback(
    (error: unknown): string => {
      const code = error instanceof ApiError ? error.code : "unknown";
      const key = `errors.${code}`;
      return i18n.exists(key) ? t(key) : t("errors.unknown");
    },
    [t, i18n],
  );
}

/** Shows an API error as a toast; a lost session sends the user back to the sign-in page. */
export function useNotifyError() {
  const errorText = useErrorText();
  const queryClient = useQueryClient();
  return useCallback(
    (error: unknown) => {
      if (error instanceof ApiError && error.status === 401) {
        queryClient.setQueryData(["me"], null);
      }
      toast.error(errorText(error));
    },
    [errorText, queryClient],
  );
}

/**
 * What the home page and the menu show of the viewer's teams: what waits for them, and the events
 * of their teams. Every page asks, so each answer is kept a minute; a page that changes something
 * asks again for what it changed.
 */
export function useOverview(me: Me) {
  const teams = me.teams.filter((team) => team.status === "active");
  const kept = { staleTime: 60_000, refetchInterval: 60_000, retry: false } as const;
  const details = useQueries({ queries: teams.map((team) => ({ queryKey: ["team", team.id], queryFn: () => api.team(team.id), ...kept })) });
  const events = useQueries({ queries: teams.map((team) => ({ queryKey: ["team-events", team.id], queryFn: () => api.teamEvents(team.id), ...kept })) });
  const isAdmin = me.account.is_admin;
  const adminTeams = useQuery({ queryKey: ["admin", "teams"], queryFn: api.adminTeams, enabled: isAdmin, ...kept });
  const monitoring = useQuery({ queryKey: ["admin", "monitoring"], queryFn: () => api.monitoring(), enabled: isAdmin, ...kept });

  const eventLists = teams.map((team, index) => ({ teamId: team.id, events: events[index]?.data?.events ?? [] }));
  const todos = todosOf({
    me,
    details: details.flatMap((query) => (query.data ? [query.data] : [])),
    events: eventLists,
    adminTeams: adminTeams.data?.teams,
    alerts: monitoring.data?.alerts.open,
  });
  const loading = [...details, ...events, ...(isAdmin ? [adminTeams, monitoring] : [])].some((query) => query.isPending);
  return { todos, events: currentEvents(me, eventLists), eventLists, details, loading };
}
