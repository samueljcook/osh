import { createView } from "@vorma/client/react";

export default createView({
	pattern: "/_index",
	component: (props) => <p>{props.serverOutput}</p>,
});
