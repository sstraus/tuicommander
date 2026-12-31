import { createEffect, createMemo, createSignal, lazy, on, onCleanup, onMount, Show, Suspense } from "solid-js";
import { registerModal } from "../../stores/modalStack";
import {
	answerWorkflowApproval,
	refreshWorkflowApproval,
	subscribeWorkflowApprovals,
	workflowApprovals,
} from "../../stores/workflowApprovals";
import d from "../shared/dialog.module.css";
import { Button } from "../ui/Button";
import { Disclosure } from "../ui/Disclosure";
import { Textarea } from "../ui/Textarea";

// The host mounts at startup on desktop and mobile, but the markdown renderer is
// needed only while a question is open. A static import puts the renderer and its
// dependencies in the initial mobile load graph (about 70 kB gzip, over the budget).
const ContentRenderer = lazy(() => import("../ui/ContentRenderer").then((m) => ({ default: m.ContentRenderer })));

/** Shared by desktop and mobile; resolving elsewhere removes the selected question. */
export function WorkflowApprovalHost(props: {
	/** Shows **Open run** where the client can show a run. */
	onOpenRun?: (project: string, run: string) => void;
}) {
	const [busy, setBusy] = createSignal(false);
	const [error, setError] = createSignal("");
	let dialog: HTMLDivElement | undefined;
	let field: HTMLTextAreaElement | undefined;
	const selected = workflowApprovals.selected;
	const selectedId = createMemo(() => selected()?.id);
	const [clarification, setClarification] = createSignal("");
	// The id is a memo: a refresh of the same question must not clear the text.
	createEffect(on(selectedId, () => setClarification("")));
	const asksClarification = () => {
		const request = selected()?.approval.operator_request;
		return (
			request !== null &&
			typeof request === "object" &&
			!Array.isArray(request) &&
			typeof request.question === "string" &&
			request.question.trim() !== ""
		);
	};
	const tooLong = () => new TextEncoder().encode(clarification()).length > 2_000;
	const cannotSubmit = () => asksClarification() && (!clarification().trim() || tooLong());
	createEffect(() => {
		const questions = workflowApprovals.pending();
		if (!questions.length) return;
		const due = Math.min(...questions.map((q) => q.expiresAtClient));
		const timer = setTimeout(
			() => {
				for (const question of questions)
					void refreshWorkflowApproval(question.project, question.run).catch((cause) => setError(String(cause)));
			},
			Math.max(1000, Math.min(2_147_483_647, due - Date.now())),
		);
		onCleanup(() => clearTimeout(timer));
	});
	onMount(() => {
		const stop = subscribeWorkflowApprovals();
		void stop.catch((cause) => setError(String(cause)));
		onCleanup(() => {
			void stop.then((fn) => fn()).catch((cause) => setError(String(cause)));
		});
	});
	createEffect(() => {
		selected();
		setError("");
	});
	// Per question, not per refresh: a refresh must not take the caret out of the clarification,
	// and the next question must not inherit the focus on an answer button.
	createEffect(() => {
		if (selectedId())
			registerModal(
				() => workflowApprovals.open(undefined),
				() => dialog,
				{ ignoreEnter: true },
			);
	});
	// After the dialog root takes the focus: only a question that the user opened focuses the field.
	createEffect(() => {
		if (!selectedId() || !workflowApprovals.openedByUser()) return;
		queueMicrotask(() => {
			if (!workflowApprovals.openedByUser()) return;
			if (field?.isConnected) field.focus();
			workflowApprovals.consumeFocus();
		});
	});
	async function answer(accept: boolean) {
		const question = selected();
		if (!question || busy() || (accept && cannotSubmit())) return;
		setBusy(true);
		try {
			await answerWorkflowApproval(question, accept, accept && asksClarification() ? clarification() : undefined);
		} catch (cause) {
			setError(String(cause));
		} finally {
			setBusy(false);
		}
	}
	return (
		<>
			<Show when={selected()}>
				{(question) => (
					<div class={d.overlay}>
						<div
							ref={dialog}
							class={`${d.popover} ${d.workflowApproval}`}
							role="dialog"
							aria-modal="true"
							aria-label="Workflow approval"
						>
							<div class={d.header}>
								<h4>{question().name} · approval</h4>
							</div>
							<div class={d.body}>
								<Suspense fallback={<p>{question().approval.question.title}</p>}>
									<div data-markdown-density="compact">
										<ContentRenderer content={question().approval.question.title} untrustedContent />
									</div>
								</Suspense>
								<Show when={question().approval.operator_request}>
									<Disclosure summary="Exact operator request">
										<pre>{JSON.stringify(question().approval.operator_request, null, 2)}</pre>
									</Disclosure>
								</Show>
								<Show when={asksClarification()}>
									<label>
										Clarification
										<Textarea
											ref={field}
											value={clarification()}
											readOnly={busy()}
											aria-invalid={tooLong() ? "true" : undefined}
											onInput={(event) => setClarification(event.currentTarget.value)}
										/>
									</label>
									<Show when={tooLong()}>
										<p role="alert">Clarification must fit in 2,000 UTF-8 bytes.</p>
									</Show>
								</Show>
								<Show when={error()}>
									<p role="alert">{error()}</p>
								</Show>
							</div>
							<div class={`${d.actions} ${d.archiveActions}`}>
								<Show when={props.onOpenRun}>
									{(openRun) => (
										<Button
											variant="ghost"
											class={d.leadingAction}
											onClick={() => {
												const { project, run } = question();
												workflowApprovals.open(undefined);
												openRun()(project, run);
											}}
										>
											Open run
										</Button>
									)}
								</Show>
								<Button onClick={() => workflowApprovals.open(undefined)}>Later</Button>
								<Button disabled={busy()} onClick={() => void answer(false)}>
									Decline
								</Button>
								<Button variant="primary" disabled={busy() || cannotSubmit()} onClick={() => void answer(true)}>
									{asksClarification() ? "Submit clarification" : "Approve"}
								</Button>
							</div>
						</div>
					</div>
				)}
			</Show>
		</>
	);
}
