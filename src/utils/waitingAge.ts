/** Short age label: "now", "4m", "2h". */
export function waitingAge(since: number, now = Date.now()): string {
	const minutes = Math.floor((now - since) / 60_000);
	if (minutes < 1) return "now";
	if (minutes < 60) return `${minutes}m`;
	return `${Math.floor(minutes / 60)}h`;
}
