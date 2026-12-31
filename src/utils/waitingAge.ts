/** Short age label: "now", "4m", "2h", "195d". */
export function waitingAge(since: number, now = Date.now()): string {
	const minutes = Math.floor((now - since) / 60_000);
	if (minutes < 1) return "now";
	if (minutes < 60) return `${minutes}m`;
	const hours = Math.floor(minutes / 60);
	if (hours < 24) return `${hours}h`;
	return `${Math.floor(hours / 24)}d`;
}
