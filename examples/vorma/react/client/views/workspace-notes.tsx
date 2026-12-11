import { createView } from "@vorma/client/react";
import { useState } from "react";

export default createView({
	pattern: "/workspace/notes",
	component: () => {
		const [note, setNote] = useState("");
		return (
			<article data-workspace-notes="">
				<h3>Local Workspace Notes</h3>
				<p>
					This client-only immediate route requires zero server
					requests.
				</p>
				<input
					type="text"
					value={note}
					placeholder="Write a local note..."
					onChange={(event) => setNote(event.target.value)}
				/>
				<p data-note-preview="">{note}</p>
			</article>
		);
	},
});
