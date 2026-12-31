import type { Component } from "solid-js";
import { shortenHomePath } from "../../platform";
import e from "./editor-header.module.css";

/** Keep the filename visible without changing the path used by file actions. */
export const FilePathLabel: Component<{ path: string; fullPath?: string; class?: string }> = (props) => (
	<span class={`${e.filename} ${props.class ?? ""}`} title={props.fullPath ?? props.path}>
		<bdi dir="ltr">{shortenHomePath(props.path)}</bdi>
	</span>
);
