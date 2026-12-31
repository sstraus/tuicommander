/** The close and dismiss mark. The caller picks the size; the colour comes from the text. */
export const CloseIcon = (props: { size: number }) => (
	<svg width={props.size} height={props.size} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
		<path d="m4 3 4 4 4-4 1 1-4 4 4 4-1 1-4-4-4 4-1-1 4-4-4-4 1-1Z" />
	</svg>
);
