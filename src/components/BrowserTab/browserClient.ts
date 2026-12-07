/**
 * The ONLY module the Browser tab uses to reach the backend (story 3248-86fd).
 *
 * Commands map 1:1 to the Tauri/HTTP commands implemented by story 3246
 * (`browser_open`, `browser_close`, `browser_resize`, `browser_input`,
 * `browser_drawn`, `browser_navigate`). Frames and page events are streams:
 * `subscribeFrames` / `subscribeEvents` hide whether they ride a Tauri Channel
 * or the `/browser/{tab}/stream` WebSocket.
 *
 * Stream lifecycle contract: the screencast runs while at least one frame
 * subscriber exists. Unsubscribing (tab hidden, window backgrounded) stops the
 * stream; subscribing again resumes it and the backend sends a fresh frame.
 */
import { invoke } from "../../invoke";

// ---------------------------------------------------------------------------
// Input (frontend → backend). Mirrors `UiInput` in src-tauri/src/browser/input.rs.
// All coordinates are CSS pixels relative to the canvas top-left.
// ---------------------------------------------------------------------------

/** Modifier bitmask, CDP order: Alt=1, Ctrl=2, Meta=4, Shift=8. */
export const MOD_ALT = 1;
export const MOD_CTRL = 2;
export const MOD_META = 4;
export const MOD_SHIFT = 8;

export type PointerKind = "move" | "down" | "up" | "leave";
export type PointerButton = "none" | "left" | "middle" | "right" | "back" | "forward";
export type KeyKind = "down" | "up";

export type UiInput =
	| {
			type: "pointer";
			kind: PointerKind;
			x: number;
			y: number;
			button: PointerButton;
			/** DOM `MouseEvent.buttons` mask: left=1 right=2 middle=4 back=8 forward=16. */
			buttons: number;
			/** 1, 2 or 3 (double / triple click). */
			clicks: number;
			mods: number;
	  }
	| { type: "wheel"; x: number; y: number; dx: number; dy: number; mods: number }
	| {
			type: "key";
			kind: KeyKind;
			/** `KeyboardEvent.key` / `.code`, raw. */
			key: string;
			code: string;
			repeat: boolean;
			mods: number;
	  }
	/** `done:false` = composition update, `done:true` = composition end (final text). */
	| { type: "ime"; text: string; done: boolean }
	| { type: "copy" }
	| { type: "cut" }
	| { type: "paste"; text: string }
	| { type: "context_menu"; x: number; y: number }
	/** Answer to a `select_open` event; `value: null` = dismissed. */
	| { type: "select_pick"; id: string; value: string | null }
	/** Answer to a `dialog` event. `text` is the prompt() reply. */
	| { type: "dialog_reply"; id: string; accept: boolean; text?: string };

// ---------------------------------------------------------------------------
// Frames and page events (backend → frontend)
// ---------------------------------------------------------------------------

export interface BrowserFrame {
	/** Monotonic sequence; echoed back by `browserDrawn` once painted. */
	seq: number;
	/** Frame size in device pixels: up to 2x the canvas CSS size on a Retina display. */
	width: number;
	height: number;
	/** JPEG bytes. */
	bytes: Uint8Array;
}

/** A picked element, bounded and one line (the backend owns the full payload). */
export interface DesignCard {
	id: string;
	tag: string;
	selector: string;
	url: string;
	comment: string;
}

export interface DesignView {
	armed: boolean;
	cards: DesignCard[];
}

export interface DesignAgent {
	sessionId: string;
	label: string;
}

export type DesignCommand =
	| { op: "state" }
	| { op: "arm"; on: boolean }
	| { op: "comment"; id: string; comment: string }
	| { op: "remove"; id: string }
	| { op: "send"; sessionId: string };

export interface SelectOption {
	value: string;
	label: string;
	selected?: boolean;
	disabled?: boolean;
}

export type BrowserEvent =
	/** Process is up; feeds the status strip. */
	| { type: "ready"; browser: string; viewportWidth: number; viewportHeight: number; downloadsDir?: string }
	/** Committed navigation or load-state change. */
	| { type: "navigated"; url: string; title: string; canGoBack: boolean; canGoForward: boolean; loading: boolean }
	/** Computed CSS cursor under the pointer. */
	| { type: "cursor"; cursor: string }
	/** Native `<select>` popup replacement; (x, y) is the select's bottom-left corner in CSS pixels, where the list opens; width is its width. */
	| { type: "select_open"; id: string; x: number; y: number; width: number; options: SelectOption[] }
	| { type: "select_close"; id: string }
	/** alert / confirm / prompt / beforeunload. */
	| {
			type: "dialog";
			id: string;
			kind: "alert" | "confirm" | "prompt" | "beforeunload";
			origin: string;
			message: string;
			defaultPrompt?: string;
	  }
	/**
	 * Agent action overlay. `start` shows the pill, the target box (CSS pixels,
	 * optional) and the ghost pointer; `end` clears them.
	 */
	| {
			type: "agent_action";
			phase: "start" | "end";
			/** e.g. `Claude is clicking “Save changes”`. */
			label: string;
			target?: { x: number; y: number; width: number; height: number; ref?: string };
			pointer?: { x: number; y: number };
	  }
	/** Page-initiated or Copy/Cut result: text to put on the OS clipboard. */
	| { type: "clipboard_write"; text: string }
	/** The page closed its own dialog (navigation, timeout): drop the dialog UI. */
	| { type: "dialog_closed"; id: string }
	/** `window.open` / `target=_blank`: a new backend tab, already attached; show it as a Browser tab. */
	| { type: "popup"; tabId: string; url: string }
	/** An `<input type=file>` wants files: pick with the native dialog, answer with `browserFileChooserReply`. */
	| { type: "file_chooser"; id: string; multiple: boolean }
	/** Download of this tab; saved in the OS Downloads folder (`path` when completed). */
	| {
			type: "download";
			id: string;
			state: "started" | "progress" | "completed" | "canceled";
			filename: string;
			received: number;
			total: number;
			path?: string;
	  }
	/** Chrome for Testing download; arrives on tab id "0" (see `CHROME_DOWNLOAD_STREAM`). */
	| {
			type: "chrome_download";
			state: "downloading" | "extracting" | "completed" | "failed";
			received: number;
			total: number;
			message?: string;
	  }
	/** Design Mode pick state of the tab; `error`: the last pick failed. */
	| ({ type: "design"; error?: string } & DesignView)
	/** The page or its process went away. */
	| { type: "closed"; reason?: string }
	/** Something the owner must see on the tab, e.g. a refused navigation. */
	| { type: "notice"; message: string };

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

export type BrowserOpenResult = { tabId: string } | { error: { code: string; message: string } };

export type BrowserNavigate = { url: string } | { action: "back" | "forward" | "reload" };

export const BROWSER_NOT_INSTALLED = "browser_not_installed";

export function browserOpen(url: string, repoPath?: string): Promise<BrowserOpenResult> {
	return invoke<BrowserOpenResult>("browser_open", { url, repoPath });
}

/** The tab id the tab-less Chrome for Testing download events travel on. */
export const CHROME_DOWNLOAD_STREAM = "0";

/** Starts the consented download; progress arrives as `chrome_download` events. Rejects when unsupported. */
export function browserChromeDownload(): Promise<void> {
	return invoke<void>("browser_chrome_download");
}

export function browserClose(tabId: string): Promise<void> {
	return invoke<void>("browser_close", { tabId });
}

export function browserResize(tabId: string, width: number, height: number, dpr: number): Promise<void> {
	return invoke<void>("browser_resize", { tabId, width, height, dpr });
}

export function browserInput(tabId: string, input: UiInput): Promise<void> {
	return invoke<void>("browser_input", { tabId, input });
}

/** Design Mode picks of the tab: arm one pick, edit cards, send them through the agent idle gate. */
export function browserDesign(tabId: string, command: DesignCommand): Promise<DesignView> {
	return invoke<DesignView>("browser_design", { tabId, command });
}

/** Live agents of the tab's repository that can receive cards. */
export function browserDesignAgents(tabId: string): Promise<{ agents: DesignAgent[] }> {
	return invoke<{ agents: DesignAgent[] }>("browser_design", { tabId, command: { op: "agents" } });
}

export function browserDrawn(tabId: string, seq: number): Promise<void> {
	return invoke<void>("browser_drawn", { tabId, seq });
}

/** Answer a `file_chooser` event; `null` paths = the user cancelled. */
export function browserFileChooserReply(tabId: string, id: string, paths: string[] | null): Promise<void> {
	return invoke<void>("browser_file_chooser_reply", { tabId, id, paths });
}

/** Owner consent for agents (eval, other hosts) on the tab's current host. Desktop window only. */
export function browserSetAgentControl(tabId: string, on: boolean): Promise<void> {
	return invoke<void>("browser_set_agent_control", { tabId, on });
}

export function browserNavigate(tabId: string, nav: BrowserNavigate): Promise<void> {
	return invoke<void>("browser_navigate", { tabId, ...nav });
}

export { subscribeEvents, subscribeFrames } from "./browserStream";
