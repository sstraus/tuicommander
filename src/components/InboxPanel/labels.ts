export function inboxStatusLabel(status: string): string {
	return status.charAt(0).toUpperCase() + status.slice(1).replaceAll("_", " ");
}
