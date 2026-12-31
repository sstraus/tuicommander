import { convertFileSrc } from "@tauri-apps/api/core";
import { locateFile } from "../stores/repositories";
import { isTauri } from "../transport";
import { clientPlatform } from "../transport/clientPlatform";
import { getRemoteBaseUrl, getRepoConnection, withRemoteToken } from "../transportRuntime";
import { isAbsolutePath, joinPath, normalizePathSegments, pathBasename, pathDirname } from "./pathUtils";

/** Browser URL of a repository image, served by the authenticated `/fs/markdown-image` route. */
export function repoImageUrl(repoPath: string, file: string, ownerRepoPath = repoPath): string {
	const connectionId = getRepoConnection(ownerRepoPath);
	const base = connectionId ? getRemoteBaseUrl(connectionId) : undefined;
	const url = new URL("/fs/markdown-image", base ?? clientPlatform().baseUrl());
	url.searchParams.set("repoPath", repoPath);
	url.searchParams.set("file", file);
	return withRemoteToken(url.toString(), connectionId);
}

/** Resolve browser assets against registered roots, including linked worktrees. */
export function browserLocalImageUrl(path: string, localFileTab = false): string | null {
	const location = locateFile(path);
	if (location.fsRoot) return repoImageUrl(location.fsRoot, location.filePath, location.repoPath);
	// An explicitly opened local image tab already names its source directory.
	// The existing HTTP image route still authenticates and confines the image to it.
	return localFileTab && isAbsolutePath(path) ? repoImageUrl(pathDirname(path), pathBasename(path)) : null;
}

/** A literal trailing slash keeps relative URLs outside the encoded directory segment. */
export function localHtmlBaseUrl(dirPath: string): string {
	return `${convertFileSrc(dirPath.replace(/\/$/, ""))}/`;
}

/** The serialized `src` attribute back to the filesystem filename: HTML entities first, then URL escapes. */
function decodeImagePath(attribute: string): string {
	const text = document.createElement("textarea");
	text.innerHTML = attribute;
	return text.value.replace(/(?:%[0-9a-f]{2})+/gi, (escaped) => {
		try {
			return decodeURIComponent(escaped);
		} catch {
			return escaped; // malformed escape: keep as written
		}
	});
}

/** Keep unavailable local images visible without issuing a doomed browser request. */
export function rewriteLocalImages(html: string, baseDir?: string, imageSrc?: (path: string) => string): string {
	if (isTauri() && !baseDir && !imageSrc) return html;
	return html.replace(
		/<img\b[^>]*\ssrc=(?:"([^"]*)"|'([^']*)'|([^\s>]+))[^>]*>/gi,
		(tag, doubleQuoted: string | undefined, singleQuoted: string | undefined, unquoted: string | undefined) => {
			const path = decodeImagePath(doubleQuoted ?? singleQuoted ?? unquoted ?? "");
			if (/^(https?:\/\/|\/\/|data:|asset:\/\/)/i.test(path)) return tag;
			const local = isAbsolutePath(path) ? path : baseDir ? joinPath(baseDir, path) : path;
			const src = imageSrc
				? imageSrc(path)
				: isTauri()
					? convertFileSrc(normalizePathSegments(local))
					: browserLocalImageUrl(local);
			if (!src || (!isTauri() && !/^(https?:\/\/|\/\/|data:)/i.test(src))) {
				return '<span role="img" aria-label="Image unavailable">Image unavailable: outside open repositories.</span>';
			}
			return tag.replace(/\ssrc=(?:"[^"]*"|'[^']*'|[^\s>]+)/i, () => ` src="${src}"`);
		},
	);
}

/** Route local HTML images and leave unavailable relative iframe pages empty in browsers. */
export function rewriteLocalHtmlAssets(html: string, dirPath: string): string {
	html = html.replace(/(<iframe\b[^>]*?\s)src=(?!["']?(?:https?:|\/\/|data:|blob:|about:))/gi, "$1data-local-src=");
	return rewriteLocalImages(
		html,
		dirPath,
		(path) =>
			browserLocalImageUrl(normalizePathSegments(isAbsolutePath(path) ? path : joinPath(dirPath, path)), true) ?? "",
	);
}
