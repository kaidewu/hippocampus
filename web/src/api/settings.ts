import { queryOptions } from "@tanstack/react-query";
import type { PasswordChange, SettingsResponse } from "../types/api";
import { apiFetch } from "./client";

export const getSettings = () => apiFetch<SettingsResponse>("/api/settings");

export const settingsQueryOptions = () => queryOptions({ queryKey: ["settings"] as const, queryFn: getSettings });

export const revokeDevice = (tokenId: string) =>
  apiFetch<void>(`/api/settings/devices/${encodeURIComponent(tokenId)}`, { method: "DELETE" });

export const changePassword = (body: PasswordChange) =>
  apiFetch<void>("/api/settings/password", { method: "POST", body });
