import { type Component, Show } from "solid-js";
import { storiesUi } from "../../stores/storiesUi";
import { workflowsUi } from "../../stores/workflowsUi";
import s from "../StoriesDialog/StoriesDialog.module.css";
import d from "../shared/dialog.module.css";
import { Button } from "../ui/Button";
import { NeutralDesigner } from "../WorkflowDesigner/NeutralDesigner";
import w from "../WorkflowDesigner/WorkflowDesigner.module.css";

/** Workflows space (Boss Q6=A): neutral definitions next to Plans and stories.
 *  It never needs a selected plan or story. */
export const WorkflowsDialog: Component<{ project: string; onClose: () => void }> = (props) => (
	<div class={d.overlay} onClick={() => props.onClose()}>
		<div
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
						actions={
							<>
								<span class={w.headerDivider} />
								<Button
									variant="ghost"
									onClick={() => {
										storiesUi.open(props.project);
										workflowsUi.close();
									}}
								>
									Plans and stories
								</Button>
								<Button shape="icon" variant="ghost" aria-label="Close Workflows" onClick={() => props.onClose()}>
									<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
										<path d="M4.1 3L8 6.9 11.9 3l1.1 1.1L9.1 8l3.9 3.9-1.1 1.1L8 9.1 4.1 13 3 11.9 6.9 8 3 4.1z" />
									</svg>
								</Button>
							</>
						}
					/>
				)}
			</Show>
		</div>
	</div>
);
