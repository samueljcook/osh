import { createView, useUrlSync } from "@vorma/client/react";
import { useState } from "react";

export default createView({
	pattern: "/about",
	component: () => {
		const [showDetails, setShowDetails] = useState(false);
		useUrlSync({
			pattern: "/about",
			hash: showDetails ? "details" : "",
			replace: true,
		});
		return (
			<section>
				<p>The root counter retains its value during navigation.</p>
				<button type="button" onClick={() => setShowDetails(true)}>
					Show details
				</button>
			</section>
		);
	},
});
