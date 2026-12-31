/** iOS reveals a covered field about 30 ms after the keyboard resize; this bounds a reveal that never comes. */
const REVEAL_WAIT_MS = 300;
/** `offsetTop` keeps its old value for some frames after `scrollTo(0, 0)`; measure again after this. */
const UNPAN_WAIT_MS = 100;

function setShell(height: number, top: number): void {
	document.documentElement.style.setProperty("--app-height", `${height}px`);
	document.documentElement.style.setProperty("--app-top", `${top}px`);
}

/**
 * Keeps the fixed shell (`--app-height`, `--app-top`) on the visible area. Returns the cleanup.
 *
 * With the keyboard open, iOS moves the page up itself to reveal the focused field. A full-height shell
 * is then correct without script: the composer sits on the keyboard. A short shell on a moved page is not:
 * the composer lands under the status bar and stays there while the page is busy. So the shell shrinks in
 * the same step that undoes the move, never before it.
 */
export function trackShellViewport(): () => void {
	const vv = window.visualViewport;
	if (!vv) return () => {};
	let raf = 0;
	let timer: ReturnType<typeof setTimeout> | undefined;
	const measure = () => setShell(vv.height, vv.offsetTop);
	const measureIn = (ms: number) => {
		clearTimeout(timer);
		timer = setTimeout(measure, ms);
	};
	const revealPending = () => {
		const field = document.activeElement;
		if (!field || field === document.body || window.innerHeight <= vv.height + 1) return false;
		return field.getBoundingClientRect().bottom > vv.height + 1;
	};
	const update = () => {
		cancelAnimationFrame(raf);
		clearTimeout(timer);
		if (window.scrollY > 0) {
			window.scrollTo(0, 0);
			setShell(vv.height, 0);
			measureIn(UNPAN_WAIT_MS);
		} else if (revealPending()) measureIn(REVEAL_WAIT_MS);
		else raf = requestAnimationFrame(measure);
	};
	const onVisible = () => {
		if (document.visibilityState === "visible") update();
	};

	update();
	vv.addEventListener("resize", update);
	vv.addEventListener("scroll", update);
	window.addEventListener("scroll", update);
	// A restored document may have new geometry without a viewport event.
	window.addEventListener("pageshow", update);
	document.addEventListener("visibilitychange", onVisible);
	document.addEventListener("resume", update);
	return () => {
		vv.removeEventListener("resize", update);
		vv.removeEventListener("scroll", update);
		window.removeEventListener("scroll", update);
		window.removeEventListener("pageshow", update);
		document.removeEventListener("visibilitychange", onVisible);
		document.removeEventListener("resume", update);
		cancelAnimationFrame(raf);
		clearTimeout(timer);
	};
}
