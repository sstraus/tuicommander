import { type Component, type JSX, Show } from "solid-js";
import { NeutralDesigner } from "./NeutralDesigner";

export interface WorkflowDesignerProps {
	project: string;
	/** Host actions shown at the end of the designer header. */
	actions?: JSX.Element;
}

export const WorkflowDesigner: Component<WorkflowDesignerProps> = (props) => (
	<Show when={props.project} keyed>
		{(project) => <NeutralDesigner project={project} actions={props.actions} />}
	</Show>
);
