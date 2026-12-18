import { createMemo, lazy, Show, Suspense } from "solid-js";
import { automationsUi } from "../../stores/automations";
import { repositoriesStore } from "../../stores/repositories";
import { getRepoConnection } from "../../transportRuntime";

const Dialog = lazy(() => import("./AutomationsDialog").then((module) => ({ default: module.AutomationsDialog })));
function OwnedDialog() {
	const owner = createMemo(() =>
		automationsUi.requestedDefinition() || automationsUi.botFilter()
			? undefined
			: (automationsUi.requestedRun() || automationsUi.requestedRuns()) && automationsUi.runOwner()
				? automationsUi.runOwner()?.connectionId
				: getRepoConnection(repositoriesStore.state.activeRepoPath),
	);
	const dialog = createMemo(() => ({ connectionId: owner() }));
	return (
		<Show when={dialog()} keyed>
			{(route) => <Dialog connectionId={route.connectionId} onClose={automationsUi.close} />}
		</Show>
	);
}
export function AutomationsHost() {
	return (
		<Show when={automationsUi.visible()}>
			<Suspense>
				<OwnedDialog />
			</Suspense>
		</Show>
	);
}
