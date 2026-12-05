import { ErrorBoundary, lazy, Suspense } from "solid-js";
import { appLogger } from "../../stores/appLogger";
import type { CodeEditorTabProps } from "./CodeEditorTab";

const CodeEditorTab = lazy(() => import("./CodeEditorTab").then((module) => ({ default: module.CodeEditorTab })));

export function CodeEditorTabHost(props: CodeEditorTabProps) {
	return (
		<ErrorBoundary
			fallback={(error) => {
				appLogger.error("editor", "Editor tab failed", error);
				return <p role="alert">Could not load the editor. Other tabs are still available.</p>;
			}}
		>
			<Suspense>
				<CodeEditorTab {...props} />
			</Suspense>
		</ErrorBoundary>
	);
}
