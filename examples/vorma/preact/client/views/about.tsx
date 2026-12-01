import { createView } from "@vorma/client/preact";

export default createView({
	pattern: "/about",
	component: () => {
		return <p>The root counter retains its value during navigation.</p>;
	},
});
