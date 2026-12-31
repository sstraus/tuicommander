import mobileInput from "../../mobile/components/CommandInput.module.css";
import { ComposeControl } from "../shared/ComposeControl";
import { ComposeInformation } from "../shared/ComposeInformation";
import { type ChatComposeProps, createChatComposePort } from "./chatComposePort";

export function Composer(props: ChatComposeProps) {
	const port = createChatComposePort(props);
	const information = props.mobileAttachments ? () => <ComposeInformation port={port} embedded /> : undefined;
	const control = (
		<ComposeControl
			port={port}
			ref={props.editorRef}
			mobile={props.mobileAttachments}
			mobileInformation={information}
			label="Message"
			placeholder={props.mobileAttachments ? "Message ego..." : "Write a message…"}
		/>
	);
	return props.mobileAttachments ? <div class={mobileInput.form}>{control}</div> : control;
}
