import { createSignal } from "solid-js";

/** Whether the phone shows the open Needs you list above the page. Its requests need no second card below. */
const [listOpen, setListOpen] = createSignal(false);

export const needsYouPanel = { listOpen, setListOpen };
