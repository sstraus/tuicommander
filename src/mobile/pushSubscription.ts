/** Re-register an existing browser subscription; Enabled requires a server receipt. */
let restoring: Promise<boolean> | undefined;
export function restorePushSubscription(): Promise<boolean> {
	return (restoring ??= restore().finally(() => {
		restoring = undefined;
	}));
}
async function restore(): Promise<boolean> {
	if (!("serviceWorker" in navigator) || !("PushManager" in window)) return false;
	const reg = await navigator.serviceWorker.ready;
	let sub = await reg.pushManager.getSubscription();
	if (!sub) return false;
	const response = await fetch("/api/push/vapid-key");
	if (!response.ok) throw new Error(`Push key check failed: ${response.status}`);
	const { publicKey, enabled } = (await response.json()) as { publicKey: string; enabled: boolean };
	if (!enabled) return false;
	const bytes = Uint8Array.from(atob(publicKey.replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0));
	const current = sub.options.applicationServerKey;
	if (!current || new Uint8Array(current).some((byte, i) => byte !== bytes[i]) || current.byteLength !== bytes.length) {
		await sub.unsubscribe();
		sub = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: bytes });
	}
	const saved = await fetch("/api/push/subscribe", {
		method: "POST",
		headers: { "Content-Type": "application/json" },
		body: JSON.stringify(sub.toJSON()),
	});
	if (!saved.ok) throw new Error(`Server subscribe failed: ${saved.status}`);
	return true;
}
