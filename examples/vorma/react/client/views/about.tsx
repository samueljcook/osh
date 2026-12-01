import { createView } from "@vorma/client/react";

export default createView({
	pattern: "/about",
	component: () => {
		return <p>The root counter retains its value during navigation.</p>;
	},
});
