import type { Extension } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import type { Accessor, Component } from "solid-js";
import type { ComposeDraft } from "./composeControlLogic";

export type ComposeSendTraceEvent =
	| "pointerdown"
	| "pointermove"
	| "pointerup"
	| "pointerleave"
	| "pointercancel"
	| "touchstart"
	| "touchmove"
	| "touchend"
	| "touchcancel"
	| "click"
	| "queue-open"
	| "send";

export interface ComposeDictation {
	available: boolean;
	recording: Accessor<boolean>;
	toggle: () => void;
	cancel: () => void;
}

/** Host services stay outside the browser-buildable composer module graph. */
export interface ComposerHost {
	t: (key: string, fallback: string) => string;
	createDraft: () => ComposeDraft;
	useImages: (
		view: Accessor<EditorView | undefined>,
		enabled: Accessor<boolean>,
	) => {
		extension: Extension;
		error: Accessor<string | null>;
		pick: (files: File[]) => void;
	};
	useDictation: (options: {
		enabled?: boolean;
		blocked: Accessor<boolean>;
		sessionId: Accessor<string | null>;
		getDraft: Accessor<string>;
		getSelection?: Accessor<{ start: number; end: number }>;
		setDraft: (text: string) => void;
		onRecording?: (recording: boolean) => void;
	}) => ComposeDictation;
	DictationButton: Component<{ dictation: ComposeDictation; disabled?: boolean }>;
	createSendTrace: (
		button: Accessor<HTMLButtonElement | undefined>,
		state: Accessor<{ held: boolean; pressTimer: boolean }>,
	) => { start: (event: Event) => void; record: (type: ComposeSendTraceEvent, event?: Event) => void };
	deferFocus: (element: HTMLElement) => boolean;
	repositoryColor: (path: string) => string | undefined;
	imageUrl: (path: string) => string | null;
	Image: Component<{ src: string | null; caption: string }>;
}
