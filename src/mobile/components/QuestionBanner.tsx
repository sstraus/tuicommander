import { For, Show } from "solid-js";
import type { SessionInfo } from "../useSessions";
import { phonePresentation } from "../utils/deriveStatus";
import styles from "./QuestionBanner.module.css";

interface QuestionBannerProps {
	sessions: SessionInfo[];
	onNavigate: (sessionId: string) => void;
}

function truncate(text: string, max: number): string {
	if (text.length <= max) return text;
	return text.slice(0, max - 1) + "\u2026";
}

function BannerItem(props: { session: SessionInfo; onNavigate: (sessionId: string) => void }) {
	const repo = () => props.session.cwd?.split("/").filter(Boolean).pop() ?? "Unknown repository";
	return (
		<button
			type="button"
			data-control-layout="row"
			class={styles.banner}
			onClick={() => props.onNavigate(props.session.session_id)}
		>
			<span class={styles.agent}>{props.session.display_name || props.session.state?.agent_type || "Terminal"}</span>
			<span class={styles.repo}>{repo()}</span>
			<span class={styles.question}>{truncate(props.session.state?.question_text ?? "Awaiting input", 80)}</span>
		</button>
	);
}

export function waitingSessions(sessions: SessionInfo[]): SessionInfo[] {
	return sessions.filter((session) => phonePresentation(session.state).needsYou);
}

export function QuestionBanner(props: QuestionBannerProps) {
	const questioners = () => waitingSessions(props.sessions);

	return (
		<Show when={questioners().length > 0}>
			<div class={styles.container}>
				<For each={questioners()}>{(session) => <BannerItem session={session} onNavigate={props.onNavigate} />}</For>
			</div>
		</Show>
	);
}
