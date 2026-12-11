import { convertFileSrc } from "@tauri-apps/api/core";
import { locateFile } from "../../stores/repositories";
import { isTauri } from "../../transport";
import { getRepoConnection } from "../../transportRuntime";
import { isAbsolutePath, normalizePathSegments } from "../../utils/pathUtils";
import { repoImageUrl } from "../../utils/repoImageUrl";

export interface ChatImageSpec {
	caption: string;
	path?: string;
	source?: string;
	sourceUrl?: string;
	reviewId?: string;
}

/** An explicit reply block selects one figure. Tool output does not select figures. */
export function parseChatImage(raw: string): ChatImageSpec | null {
	if (raw.length > 4096) return null;
	try {
		const value: unknown = JSON.parse(raw);
		if (!value || typeof value !== "object") return null;
		const fields = value as Record<string, unknown>;
		const field = (name: string) => (typeof fields[name] === "string" ? fields[name].trim() : undefined);
		const caption = field("caption");
		if (!caption) return null;
		const sourceUrl = field("sourceUrl");
		const reviewId = field("reviewId");
		return {
			caption,
			path: field("path"),
			source: field("source"),
			sourceUrl: sourceUrl && /^https?:\/\//i.test(sourceUrl) ? sourceUrl : undefined,
			reviewId: reviewId && /^[a-zA-Z0-9_-]{1,64}$/.test(reviewId) ? reviewId : undefined,
		};
	} catch {
		return null;
	}
}

/** Only named raster images in registered, transport-owned repositories are auto-loaded. */
export function chatImageUrl(path: string | undefined, connectionId?: string): string | null {
	if (!path || !isAbsolutePath(path) || /^[\\/]{2}/.test(path) || !/\.(?:png|jpe?g|gif|webp|avif)$/i.test(path))
		return null;
	const normalized = normalizePathSegments(path);
	const location = locateFile(normalized);
	if (!location.fsRoot || getRepoConnection(location.repoPath) !== connectionId) return null;
	return isTauri() && !connectionId
		? convertFileSrc(normalized)
		: repoImageUrl(location.fsRoot, location.filePath, location.repoPath);
}
