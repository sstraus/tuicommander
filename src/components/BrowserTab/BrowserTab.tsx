import { type Component, createEffect, createSignal, on, onCleanup, onMount, Show } from "solid-js";
import { t } from "../../i18n";
import { appLogger } from "../../stores/appLogger";
import { type BrowserTab as BrowserTabData, mdTabsStore } from "../../stores/mdTabs";
import { readClipboard, writeClipboard } from "../../utils/clipboard";
import { handleOpenUrl } from "../../utils/openUrl";
import { ContextMenu, type ContextMenuItem } from "../ContextMenu";
import { Button } from "../ui/Button";
import { Dropdown } from "../ui/Dropdown";
import { Input } from "../ui/Input";
import { Switch } from "../ui/Switch";
import { AgentOverlay, Icon, NoBrowser, PageDialog, SelectList } from "./BrowserOverlays";
import s from "./BrowserTab.module.css";
import {
	BROWSER_NOT_INSTALLED,
	type BrowserEvent,
	browserClose,
	browserDesign,
	browserDrawn,
	browserInput,
	browserNavigate,
	browserOpen,
	browserResize,
	browserSetAgentControl,
	type DesignView,
	subscribeEvents,
	subscribeFrames,
	type UiInput,
} from "./browserClient";
import { DesignPanel } from "./DesignPanel";
import { attachEventBridge } from "./eventBridge";
import { createFrameCanvas, type FrameCanvas } from "./frameCanvas";
import { handlePageEvent } from "./pageEvents";
import { hostOf, normalizeAddress } from "./url";
import { useChromeDownload } from "./useChromeDownload";

export const RESIZE_DEBOUNCE_MS = 100;
const DOWNLOAD_PAGE = "https://www.google.com/chrome/";
const DEVICES = [
	{ id: "responsive", label: "Responsive (fill)", width: 0 },
	{ id: "tablet", label: "Tablet · 768", width: 768 },
	{ id: "mobile", label: "Mobile · 390", width: 390 },
];

const P = {
	back: "M10 3 5 8l5 5 1-1-4-4 4-4z",
	fwd: "m6 3 5 5-5 5-1-1 4-4-4-4z",
	reload: "M8 2a6 6 0 1 0 6 6h-1.5A4.5 4.5 0 1 1 8 3.5c1.2 0 2.3.5 3.2 1.3L9 7h5V2l-1.7 1.7A6 6 0 0 0 8 2z",
	ext: "M9 2h5v5h-1.5V4.6L8 9.1 6.9 8l4.5-4.5H9zM3 4h4v1.5H4.5v6h6V9H12v4H3z",
	mobile: "M5 1h6v14H5zm1.5 1.5v9h3v-9z",
	pick: "M2 2l4.5 12 1.8-4.7L13 7.5zM9 9l4 4-1 1-4-4z",
	dots: "M3 7h2v2H3zm4 0h2v2H7zm4 0h2v2h-2z",
};

interface PageInfo {
	url: string;
	canGoBack: boolean;
	canGoForward: boolean;
}
type Phase = "opening" | "ready" | "no-browser" | "error" | "closed";
type Pending<E extends BrowserEvent["type"]> = Extract<BrowserEvent, { type: E }>;

export const BrowserTab: Component<{ tab: BrowserTabData; onClose?: () => void; visible?: () => boolean }> = (
	props,
) => {
	let canvasRef!: HTMLCanvasElement;
	let viewportRef!: HTMLDivElement;
	let proxyRef!: HTMLTextAreaElement;
	let addressRef: HTMLInputElement | undefined;
	let deviceRef: HTMLDivElement | undefined;
	let moreRef: HTMLDivElement | undefined;
	let frames: FrameCanvas | undefined;
	let disposed = false;
	// Set after an await in `open()`, outside any owner: released by hand.
	let stopEvents: (() => void) | undefined;
	let resizeTimer: ReturnType<typeof setTimeout> | undefined;

	const [phase, setPhase] = createSignal<Phase>("opening");
	const [errorText, setErrorText] = createSignal("");
	const [notice, setNotice] = createSignal("");
	// The backend page is gone for good: re-attaching to it can never work again.
	let attachable = true;
	const [backendId, setBackendId] = createSignal<string>();
	const [page, setPage] = createSignal<PageInfo>({ url: props.tab.url, canGoBack: false, canGoForward: false });
	const [address, setAddress] = createSignal(props.tab.url);
	const [addressFocused, setAddressFocused] = createSignal(false);
	const [ready, setReady] = createSignal<Pending<"ready">>();
	const [viewport, setViewport] = createSignal({ width: 0, height: 0, dpr: 1 });
	const [agent, setAgent] = createSignal<Pending<"agent_action">>();
	const [agentControl, setAgentControl] = createSignal(false);
	const [design, setDesign] = createSignal<DesignView>({ armed: false, cards: [] });
	const [designError, setDesignError] = createSignal<string>();
	const [designClosed, setDesignClosed] = createSignal(false);
	const [select, setSelect] = createSignal<Pending<"select_open">>();
	const [dialog, setDialog] = createSignal<Pending<"dialog">>();
	const [menu, setMenu] = createSignal<{ x: number; y: number }>();
	const [deviceOpen, setDeviceOpen] = createSignal(false);
	const [moreOpen, setMoreOpen] = createSignal(false);
	const [device, setDevice] = createSignal("responsive");
	const [pageVisible, setPageVisible] = createSignal(document.visibilityState !== "hidden");
	const streaming = () => (props.visible?.() ?? true) && pageVisible();

	// Consent is the owner's, per tab and host: it ends when the page moves to another host.
	const changeAgentControl = (on: boolean) => {
		const id = backendId();
		if (!id) return;
		setAgentControl(on);
		browserSetAgentControl(id, on).catch((err) => {
			setAgentControl(false);
			appLogger.warn("app", "browser: agent control failed", err);
		});
	};
	const markClosed = (reason?: string) => {
		attachable = false;
		setBackendId(undefined);
		setErrorText(reason ?? t("browserTab.closedText", "The browser page behind this tab no longer exists."));
		setPhase("closed");
	};
	// A failed command on a page that no longer exists must show the closed
	// state, not leave a live-looking tab that ignores every click.
	const checkAlive = (id: string, isCurrent = () => !disposed && backendId() === id) =>
		browserDesign(id, { op: "state" }).then(
			() => true,
			() => {
				if (isCurrent()) markClosed();
				return false;
			},
		);
	const send = (input: UiInput) => {
		const id = backendId();
		if (id)
			browserInput(id, input).catch((err) => {
				appLogger.warn("app", "browser: input failed", err);
				void checkAlive(id);
			});
	};
	let navigation = 0;
	const navigate = (nav: Parameters<typeof browserNavigate>[1]) => {
		const id = backendId();
		if (!id) return;
		const request = ++navigation;
		const isCurrent = () => !disposed && navigation === request && backendId() === id;
		setNotice("");
		browserNavigate(id, nav).catch(async (err) => {
			appLogger.warn("app", "browser: navigate failed", err);
			if (isCurrent() && (await checkAlive(id, isCurrent)) && isCurrent()) setNotice(String(err));
		});
	};

	function onEvent(ev: BrowserEvent) {
		switch (ev.type) {
			case "ready":
				return setReady(ev);
			case "navigated": {
				if (agentControl() && hostOf(ev.url) !== hostOf(page().url)) setAgentControl(false);
				setPage({ url: ev.url, canGoBack: ev.canGoBack, canGoForward: ev.canGoForward });
				if (!addressFocused()) setAddress(ev.url);
				return void mdTabsStore.updateBrowser(props.tab.id, { url: ev.url, title: ev.title });
			}
			case "cursor":
				canvasRef.style.cursor = ev.cursor;
				return;
			case "select_open":
				return setSelect(ev);
			case "select_close":
				return setSelect((cur) => (cur?.id === ev.id ? undefined : cur));
			case "dialog":
				return setDialog(ev);
			case "dialog_closed":
				return setDialog((cur) => (cur?.id === ev.id ? undefined : cur));
			case "popup":
			case "file_chooser":
			case "download":
				return handlePageEvent(ev, { tabId: backendId(), repoPath: props.tab.repoPath });
			case "agent_action":
				return setAgent(ev.phase === "start" ? ev : undefined);
			case "clipboard_write":
				writeClipboard(ev.text).catch((err) => appLogger.warn("app", "browser: clipboard write failed", err));
				return;
			case "design":
				setDesignError(ev.error);
				if (ev.armed) setDesignClosed(false);
				return setDesign({ armed: ev.armed, cards: ev.cards });
			case "closed":
				return markClosed(ev.reason);
			case "notice":
				return setNotice(ev.message);
		}
	}

	async function open() {
		setPhase("opening");
		let result: Awaited<ReturnType<typeof browserOpen>>;
		try {
			result =
				props.tab.attachId && attachable
					? { tabId: props.tab.attachId }
					: await browserOpen(page().url, props.tab.repoPath);
		} catch (err) {
			if (disposed) return;
			appLogger.error("app", "browser: open failed", err);
			setErrorText(String(err));
			return setPhase("error");
		}
		if ("tabId" in result && disposed) {
			browserClose(result.tabId).catch(() => {});
			return;
		}
		if ("error" in result) {
			setErrorText(result.error.message);
			return setPhase(result.error.code === BROWSER_NOT_INSTALLED ? "no-browser" : "error");
		}
		const id = result.tabId;
		setBackendId(id);
		setPhase("ready");
		stopEvents?.();
		stopEvents = subscribeEvents(id, onEvent);
		// An attached page can close before this tab mounts; its `closed` event is then lost.
		browserDesign(id, { op: "state" }).then(setDesign, () => {
			if (backendId() === id) markClosed();
		});
	}

	const chromeDownload = useChromeDownload(() => void open());

	function flushResize() {
		const id = backendId();
		const { width, height, dpr } = viewport();
		if (!id || width <= 0 || height <= 0) return;
		browserResize(id, width, height, dpr).catch((err) => appLogger.warn("app", "browser: resize failed", err));
	}
	function scheduleResize() {
		clearTimeout(resizeTimer);
		resizeTimer = setTimeout(flushResize, RESIZE_DEBOUNCE_MS);
	}

	onMount(() => {
		frames = createFrameCanvas(canvasRef, (seq) => {
			const id = backendId();
			if (id) browserDrawn(id, seq).catch((err) => appLogger.warn("app", "browser: drawn ack failed", err));
		});
		const detach = attachEventBridge(canvasRef, {
			send,
			readClipboard,
			keyTarget: proxyRef,
			onContextMenu: (p) => setMenu({ x: p.clientX, y: p.clientY }),
		});
		const observer = new ResizeObserver((entries) => {
			const box = entries[0]?.contentRect;
			if (!box) return;
			setViewport({ width: Math.round(box.width), height: Math.round(box.height), dpr: window.devicePixelRatio || 1 });
			scheduleResize();
		});
		observer.observe(viewportRef);
		const onVisibility = () => setPageVisible(document.visibilityState !== "hidden");
		document.addEventListener("visibilitychange", onVisibility);
		if (!props.tab.url) addressRef?.focus();
		void open();
		onCleanup(() => {
			disposed = true;
			stopEvents?.();
			detach();
			observer.disconnect();
			document.removeEventListener("visibilitychange", onVisibility);
			clearTimeout(resizeTimer);
			frames?.dispose();
			const id = backendId();
			if (id) browserClose(id).catch((err) => appLogger.warn("app", "browser: close failed", err));
		});
	});

	// The screencast runs only while the tab is shown in a foreground window.
	createEffect(() => {
		const id = backendId();
		if (!id || !streaming()) return;
		const stop = subscribeFrames(id, (frame) => frames?.push(frame));
		onCleanup(stop);
	});
	createEffect(on(backendId, (id) => id && scheduleResize()));

	const submitAddress = () => {
		const url = normalizeAddress(address());
		if (url) navigate({ url });
	};
	const copyUrl = () =>
		writeClipboard(page().url).catch((err) => appLogger.warn("app", "browser: copy URL failed", err));
	const menuItems = (): ContextMenuItem[] => [
		{ label: t("browserTab.menu.copy", "Copy"), action: () => send({ type: "copy" }) },
		{
			label: t("browserTab.menu.paste", "Paste"),
			separator: true,
			action: () =>
				void readClipboard().then(
					(text) => send({ type: "paste", text }),
					() => {},
				),
		},
		{
			label: t("browserTab.menu.back", "Back"),
			disabled: !page().canGoBack,
			action: () => navigate({ action: "back" }),
		},
		{ label: t("browserTab.menu.reload", "Reload"), separator: true, action: () => navigate({ action: "reload" }) },
		{ label: t("browserTab.menu.external", "Open in external browser"), action: () => handleOpenUrl(page().url) },
		{ label: t("browserTab.menu.copyUrl", "Copy page URL"), action: copyUrl },
	];
	const deviceWidth = () => DEVICES.find((d) => d.id === device())?.width || 0;
	/** Hide the panel and stop picking. The cards stay in the backend; Pick shows them again. */
	const closeDesign = () => {
		setDesignClosed(true);
		const id = backendId();
		if (id && design().armed) browserDesign(id, { op: "arm", on: false }).then(setDesign, () => {});
	};
	const failed = () => phase() === "no-browser" || phase() === "error" || phase() === "closed";

	return (
		<div class={s.root} data-testid="browser-tab" data-browser-tab>
			<div class={s.toolbar}>
				<Button
					shape="icon"
					variant="ghost"
					aria-label={t("browserTab.back", "Back")}
					disabled={!page().canGoBack}
					onClick={() => navigate({ action: "back" })}
				>
					<Icon path={P.back} />
				</Button>
				<Button
					shape="icon"
					variant="ghost"
					aria-label={t("browserTab.forward", "Forward")}
					disabled={!page().canGoForward}
					onClick={() => navigate({ action: "forward" })}
				>
					<Icon path={P.fwd} />
				</Button>
				<Button
					shape="icon"
					variant="ghost"
					aria-label={t("browserTab.reload", "Reload")}
					onClick={() => navigate({ action: "reload" })}
				>
					<Icon path={P.reload} />
				</Button>
				<Input
					ref={addressRef}
					class={s.address}
					compact
					spellcheck={false}
					aria-label={t("browserTab.address", "Address")}
					placeholder={t("browserTab.addressPlaceholder", "Search or enter address")}
					value={address()}
					onInput={(e) => setAddress(e.currentTarget.value)}
					onFocus={(e) => {
						setAddressFocused(true);
						e.currentTarget.select();
					}}
					onBlur={() => setAddressFocused(false)}
					onKeyDown={(e) => {
						if (e.key === "Enter") submitAddress();
						else if (e.key === "Escape") setAddress(page().url);
					}}
				/>
				<Show when={agent()}>
					{(a) => (
						<span class={s.pill} role="status">
							<span class={s.pillDot} />
							{a().label}
						</span>
					)}
				</Show>
				<label class={s.agentToggle}>
					{t("browserTab.agentControl", "Agent control")}
					<Switch checked={agentControl()} onChange={(e) => changeAgentControl(e.currentTarget.checked)} />
				</label>
				<Button
					shape="icon"
					variant="ghost"
					aria-label={t("browserTab.design.pick", "Pick an element")}
					aria-pressed={design().armed}
					title={t("browserTab.design.pick", "Pick an element")}
					onClick={() => {
						const id = backendId();
						setDesignClosed(false);
						if (id) browserDesign(id, { op: "arm", on: !design().armed }).then(setDesign, () => {});
					}}
				>
					<Icon path={P.pick} />
				</Button>
				<div ref={deviceRef}>
					<Button
						shape="icon"
						variant="ghost"
						aria-label={t("browserTab.device", "Device size")}
						onClick={() => setDeviceOpen((v) => !v)}
					>
						<Icon path={P.mobile} />
					</Button>
				</div>
				<Dropdown
					visible={deviceOpen()}
					items={DEVICES.map(({ id, label }) => ({ id, label }))}
					selected={device()}
					anchor={() => deviceRef?.getBoundingClientRect()}
					aria-label={t("browserTab.device", "Device size")}
					onSelect={(id) => {
						setDevice(id);
						setDeviceOpen(false);
					}}
					onClose={() => setDeviceOpen(false)}
				/>
				<Button
					shape="icon"
					variant="ghost"
					aria-label={t("browserTab.external", "Open in external browser")}
					onClick={() => handleOpenUrl(page().url)}
				>
					<Icon path={P.ext} />
				</Button>
				<div ref={moreRef}>
					<Button
						shape="icon"
						variant="ghost"
						aria-label={t("browserTab.more", "More")}
						onClick={() => setMoreOpen((v) => !v)}
					>
						<Icon path={P.dots} />
					</Button>
				</div>
				<Dropdown
					visible={moreOpen()}
					items={[
						{ id: "copy-url", label: t("browserTab.menu.copyUrl", "Copy page URL") },
						{ id: "close", label: t("browserTab.closePage", "Close page") },
					]}
					anchor={() => moreRef?.getBoundingClientRect()}
					aria-label={t("browserTab.more", "More")}
					onSelect={(id) => {
						setMoreOpen(false);
						if (id === "copy-url") copyUrl();
						else props.onClose?.();
					}}
					onClose={() => setMoreOpen(false)}
				/>
			</div>

			<Show when={phase() === "no-browser"}>
				<NoBrowser
					onCheckAgain={() => void open()}
					onDownload={() => handleOpenUrl(DOWNLOAD_PAGE)}
					onInstall={chromeDownload.start}
					install={chromeDownload.state()}
				/>
			</Show>
			<Show when={phase() === "error"}>
				<div class={s.state}>
					<div class={s.box} role="alert">
						<h4>{t("browserTab.errorTitle", "The browser could not be started")}</h4>
						<p>{errorText()}</p>
						<div class={s.row}>
							<Button onClick={() => void open()}>{t("browserTab.retry", "Try again")}</Button>
						</div>
					</div>
				</div>
			</Show>
			<Show when={phase() === "closed"}>
				<div class={s.state}>
					<div class={s.box} role="alert">
						<h4>{t("browserTab.closedTitle", "This page is closed")}</h4>
						<p>{errorText()}</p>
						<div class={s.row}>
							<Button onClick={() => void open()}>{t("browserTab.openAgain", "Open again")}</Button>
							<Button variant="ghost" onClick={() => props.onClose?.()}>
								{t("browserTab.closeTab", "Close tab")}
							</Button>
						</div>
					</div>
				</div>
			</Show>
			<Show when={notice() && !failed()}>
				<div class={s.notice} role="alert">
					<span>{notice()}</span>
					<Button
						shape="icon"
						variant="ghost"
						aria-label={t("browserTab.dismissNotice", "Dismiss")}
						onClick={() => setNotice("")}
					>
						×
					</Button>
				</div>
			</Show>
			<div class={s.main} hidden={failed()}>
				<div class={s.stage}>
					<div ref={viewportRef} class={s.viewport} style={{ width: deviceWidth() ? `${deviceWidth()}px` : "100%" }}>
						<canvas
							ref={canvasRef}
							class={s.canvas}
							style={{ width: "100%", height: "100%" }}
							tabindex={0}
							aria-label={t("browserTab.page", "Web page")}
						/>
						<textarea
							ref={proxyRef}
							class={s.keyProxy}
							tabindex={-1}
							aria-label={t("browserTab.keyInput", "Keyboard input")}
							autocomplete="off"
							spellcheck={false}
						/>
						<AgentOverlay target={agent()?.target} pointer={agent()?.pointer} />
						<Show when={select()}>
							{(sel) => (
								<SelectList
									x={sel().x}
									y={sel().y}
									width={sel().width}
									options={sel().options}
									onPick={(value) => {
										send({ type: "select_pick", id: sel().id, value });
										setSelect(undefined);
										proxyRef.focus();
									}}
								/>
							)}
						</Show>
						<Show when={dialog()}>
							{(d) => (
								<PageDialog
									kind={d().kind}
									origin={d().origin}
									message={d().message}
									defaultPrompt={d().defaultPrompt}
									onReply={(accept, text) => {
										send({ type: "dialog_reply", id: d().id, accept, text });
										setDialog(undefined);
										proxyRef.focus();
									}}
								/>
							)}
						</Show>
					</div>
				</div>
				<Show when={backendId() && !designClosed() && (design().armed || design().cards.length > 0 || designError())}>
					<DesignPanel
						tabId={backendId() as string}
						view={design()}
						error={designError()}
						onView={setDesign}
						onClose={closeDesign}
					/>
				</Show>
			</div>
			<Show when={ready()}>
				{(r) => (
					<div class={s.strip}>
						<span class={s.ok}>● {r().browser}</span>
						<span>
							{viewport().width} × {viewport().height} @{viewport().dpr}x
						</span>
						<span>{t("browserTab.paused", "paused when hidden")}</span>
						<Show when={r().downloadsDir}>
							<span class={s.stripEnd}>Downloads → {r().downloadsDir}</span>
						</Show>
					</div>
				)}
			</Show>
			<ContextMenu
				items={menuItems()}
				x={menu()?.x ?? 0}
				y={menu()?.y ?? 0}
				visible={menu() !== undefined}
				closeOnOutsideContextMenu
				onClose={() => setMenu(undefined)}
			/>
		</div>
	);
};
