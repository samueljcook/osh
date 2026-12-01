import { createView } from "@vorma/client/preact";

export default createView({
	pattern: "/_index",
	component: (props) => <p>{props.serverOutput}</p>,
});
