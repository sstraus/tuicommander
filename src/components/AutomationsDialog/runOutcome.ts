import { t } from "../../i18n";
import type { RunStatus } from "./contract";

export function runOutcome(status: RunStatus, includeDelivery = true): string {
	switch (status) {
		case "completed":
			return includeDelivery
				? t("automations.noReport", "Completed · no notification")
				: t("automations.completed", "Completed");
		case "failed":
			return t("automations.failed", "Failed");
		case "timed_out":
			return t("automations.timedOut", "Timed out");
		case "interrupted":
			return t("automations.interrupted", "Interrupted");
		case "unknown":
			return t("automations.unknownOutcome", "Outcome unavailable");
		case "skipped_precheck":
			return t("automations.skippedPrecheck", "Skipped: precheck did not pass");
		case "skipped_overlap":
			return t("automations.skippedOverlap", "Skipped: another run was active");
		case "skipped_concurrency":
			return t("automations.skippedConcurrency", "Skipped: concurrency limit reached");
		case "skipped_expired":
			return t("automations.skippedExpired", "Skipped: occurrence expired");
		case "skipped_missed":
			return t("automations.skippedMissed", "Skipped: outside the catch-up window");
		case "skipped_filtered":
			return t("automations.skippedFiltered", "Skipped: occurrence filtered");
		case "skipped_duplicate":
			return t("automations.skippedDuplicate", "Skipped: duplicate occurrence");
		case "needs_you":
			return t("automations.needsYou", "Needs your attention");
		case "reserved":
			return t("automations.reserved", "Reserved");
		case "prechecking":
			return t("automations.prechecking", "Checking prerequisites");
		case "running":
			return t("automations.running", "Running");
	}
}
