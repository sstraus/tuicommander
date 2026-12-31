import { clientPlatform } from "../transport/clientPlatform";
import { getRemoteBaseUrl, withRemoteToken } from "../transportRuntime";

/** Read bounded binary pages from the owning host without decoding them as text. */
export async function readBrowserFileBlob(
	root: string,
	file: string,
	connectionId: string | undefined,
	options: { maxBytes: number; expectedSize?: number; type?: string; signal?: AbortSignal },
): Promise<Blob> {
	const origin = connectionId ? getRemoteBaseUrl(connectionId) : clientPlatform().baseUrl();
	if (!origin) throw new Error("Connection unavailable");
	const url = new URL("/fs/read", origin);
	url.searchParams.set("repoPath", root);
	url.searchParams.set("file", file);
	const parts: ArrayBuffer[] = [];
	let size = options.expectedSize;
	let offset = 0;
	do {
		if (size !== undefined && size > options.maxBytes) throw new Error("File exceeds the browser size limit");
		url.searchParams.set("offset", String(offset));
		const res = await fetch(withRemoteToken(url.toString(), connectionId), { signal: options.signal });
		if (!res.ok) throw new Error(`File read failed (${res.status})`);
		const page: { offset: number; totalSize: number; bytesRead: number; data: string } = await res.json();
		size ??= page.totalSize;
		if (size > options.maxBytes) throw new Error("File exceeds the browser size limit");
		const bytes = Uint8Array.from(atob(page.data), (char) => char.charCodeAt(0));
		if (
			page.offset !== offset ||
			page.totalSize !== size ||
			page.bytesRead !== bytes.length ||
			bytes.length > size - offset ||
			(offset < size && !bytes.length)
		)
			throw new Error("File size changed during read");
		parts.push(bytes.buffer);
		offset += bytes.length;
	} while (offset < size);
	return new Blob(parts, { type: options.type ?? "application/octet-stream" });
}
