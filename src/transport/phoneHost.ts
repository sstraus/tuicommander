/** Reads of the phone client that have no command in the command table. */
import type { LogWindow, VersionResponse } from "../types/phone.gen";
import { buildHttpUrl, HttpRpcError } from "./http";

async function read(name: string, path: string, signal?: AbortSignal): Promise<unknown> {
	const response = await fetch(buildHttpUrl(path), { signal });
	if (!response.ok) throw new HttpRpcError(name, response.status, await response.text().catch(() => ""));
	return response.json();
}

/** Terminal log lines: the last `limit` lines, or `limit` lines from `offset`. */
export async function readLogWindow(
	sessionId: string,
	{ limit, offset }: { limit: number; offset?: number },
	signal?: AbortSignal,
): Promise<Partial<LogWindow>> {
	const from = offset === undefined ? "" : `&offset=${offset}`;
	const path = `/sessions/${sessionId}/output?format=log${from}&limit=${limit}`;
	return (await read("log window", path, signal)) as Partial<LogWindow>;
}

/** The build of the host. An older host has no `phone` field. */
export async function readHostVersion(): Promise<Partial<VersionResponse>> {
	return (await read("host version", "/api/version")) as Partial<VersionResponse>;
}
