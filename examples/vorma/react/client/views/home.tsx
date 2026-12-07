import { useAtomValue } from "@effect/atom-react/Hooks";
import { createQueryAtom } from "@vorma/client";
import { createView, useVormaClient } from "@vorma/client/react";
import * as Effect from "effect/Effect";
import * as AsyncResult from "effect/reactivity/AsyncResult";
import { useState } from "react";

const pingQueryAtom = createQueryAtom({
	kind: "query",
	method: "GET",
	pattern: "/api/ping",
});

export default createView({
	pattern: "/_index",
	component: (props) => {
		const client = useVormaClient();
		const ping = useAtomValue(pingQueryAtom);
		const [savedNote, setSavedNote] = useState<string | undefined>(
			undefined,
		);
		const pingText = AsyncResult.isSuccess(ping)
			? ping.value.output.status
			: "loading";

		function handleSaveNote(): void {
			Effect.runFork(
				client
					.callApiEndpoint({
						kind: "mutation",
						method: "POST",
						pattern: "/api/note",
						input: { text: "hello" },
					})
					.pipe(
						Effect.tap((result) => {
							return Effect.sync(() => {
								if (result.kind === "success") {
									setSavedNote(result.output.saved);
								}
							});
						}),
						Effect.ignore,
					),
			);
		}

		return (
			<section>
				<p>{props.serverOutput}</p>
				<p>Ping: {pingText}</p>
				<button type="button" onClick={handleSaveNote}>
					Save note
				</button>
				{savedNote === undefined ? null : <p>Saved: {savedNote}</p>}
			</section>
		);
	},
});
