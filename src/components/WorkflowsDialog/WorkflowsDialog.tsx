import { type Component, Show } from "solid-js";
import { registerModal } from "../../stores/modalStack";
import { storiesUi } from "../../stores/storiesUi";
import { workflowsUi } from "../../stores/workflowsUi";
import s from "../StoriesDialog/StoriesDialog.module.css";
import d from "../shared/dialog.module.css";
import { Button } from "../ui/Button";
import { IconClose } from "../ui/PanelWindowControls";
import { NeutralDesigner } from "../WorkflowDesigner/NeutralDesigner";
import w from "../WorkflowDesigner/WorkflowDesigner.module.css";

/** Workflows space (Boss Q6=A): neutral definitions next to Plans and stories.
 *  It never needs a selected plan or story. */
export const WorkflowsDialog: Component<{ project: string; onClose: () => void }> = (props) => {
	let modalRoot: HTMLDivElement | undefined;
	registerModal(
		() => props.onClose(),
		() => modalRoot,
	);
	return (
		<div class={d.overlay} onClick={() => props.onClose()}>
			<div
				ref={modalRoot}
				class={s.dialog}
				role="dialog"
				aria-modal="true"
				aria-label="Workflows"
				onClick={(event) => event.stopPropagation()}
			>
				{/* The designer owns the only header row; the dialog adds its navigation to it. */}
				<Show when={props.project} keyed>
					{(project) => (
						<NeutralDesigner
							project={project}
							title="Workflows"
							actions={
								<>
									<span class={w.headerDivider} />
									<Button
										variant="ghost"
										onClick={() => {
											// Close first: Stories returns the focus to where it was when it opened.
											workflowsUi.close();
											storiesUi.open(project);
										}}
									>
										Plans and stories
									</Button>
									<Button shape="icon" variant="ghost" aria-label="Close Workflows" onClick={() => props.onClose()}>
										<IconClose />
									</Button>
								</>
							}
						/>
					)}
				</Show>
			</div>
		</div>
	);
};
