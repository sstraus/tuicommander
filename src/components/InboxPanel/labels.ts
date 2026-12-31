import { t } from "../../i18n";
import type { WaitingItem } from "../../stores/waitingItems";

const question = () => t("agentsSection.waiting.question", "question");
const native = () => t("agentsSection.waiting.native", "native request");
const approval = () => t("agentsSection.waiting.fabbrica", "approval");

const WAITING_LABEL: Record<WaitingItem["kind"], () => string> = {
	manual_check: () => t("agentsSection.waiting.manualCheck", "manual check"),
	help: approval,
	approval,
	outside_request: () => t("agentsSection.waiting.outside", "outside request"),
	bot: () => t("agentsSection.waiting.bot", "needs attention"),
	acp_permission: native,
	acp_question: native,
	workflow: () => t("agentsSection.waiting.workflow", "workflow question"),
	delivery_blocked: () => t("agentsSection.waiting.deliveryBlocked", "delivery blocked"),
	trigger_error: () => t("agentsSection.waiting.trigger", "trigger failed"),
	run_failed: () => t("agentsSection.waiting.runFailed", "run failed"),
	run_timed_out: () => t("agentsSection.waiting.runTimedOut", "run timed out"),
	lost_worker: () => t("agentsSection.waiting.lostWorker", "worker lost"),
	question_ticket: question,
	terminal_question: question,
	progress_question: question,
};

/** The one name of a waiting item, for the sidebar, the Inbox and the phone. */
export const waitingLabel = (kind: WaitingItem["kind"]): string => WAITING_LABEL[kind]();

export function inboxStatusLabel(status: string): string {
	const label = status in WAITING_LABEL ? waitingLabel(status as WaitingItem["kind"]) : status;
	return label.charAt(0).toUpperCase() + label.slice(1).replaceAll("_", " ");
}
