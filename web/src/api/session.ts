import type { LoginRequest, SessionInfo } from "../types/api";
import { apiFetch } from "./client";

export const getSession = () => apiFetch<SessionInfo>("/api/session");

export const login = (req: LoginRequest) => apiFetch<SessionInfo>("/api/session", { method: "POST", body: req });

export const logout = () => apiFetch<void>("/api/session", { method: "DELETE" });
