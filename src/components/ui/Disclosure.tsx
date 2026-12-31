import { type JSX, splitProps } from "solid-js";
import { cx } from "../../utils/cx";
import { ChevronIcon } from "./ChevronIcon";
import s from "./Disclosure.module.css";

export interface DisclosureProps extends JSX.DetailsHtmlAttributes<HTMLDetailsElement> {
	summary: JSX.Element;
	summaryClass?: string;
}

/** Native details and summary with the shared chevron. A panel with a header bar uses `PanelSection`. */
export function Disclosure(props: DisclosureProps) {
	const [local, rest] = splitProps(props, ["summary", "summaryClass", "class", "children"]);
	return (
		<details {...rest} class={cx(s.disclosure, local.class)}>
			<summary class={cx(s.summary, local.summaryClass)}>
				<span class={s.chevron}>
					<ChevronIcon />
				</span>
				{local.summary}
			</summary>
			{local.children}
		</details>
	);
}
