import { createQueryAtom } from "@vorma/client";
import {
	callApiEndpointCommand,
	createView,
	viewPropsSchema,
} from "@vorma/client/effect-ui";
import * as AsyncResult from "effect/reactivity/AsyncResult";
import * as Schema from "effect/Schema";
import * as Command from "effect/ui/Command";
import * as Html from "effect/ui/html/Html";
import * as UiAtom from "effect/ui/UiAtom";
import * as UiSchema from "effect/ui/UiSchema";

const PingQuery = UiAtom.share(
	createQueryAtom({
		kind: "query",
		method: "GET",
		pattern: "/api/ping",
	}),
	{ name: "ExamplePingQuery" },
);

const HomeMessage = UiSchema.TaggedEnum({
	ClickedSaveNote: {},
	NoteSaved: { saved: Schema.String },
	NoteFailed: {},
});

const HomeView = Html.component({
	name: "HomeView",
	props: viewPropsSchema("/_index"),
	model: Schema.Struct({
		savedNote: Schema.UndefinedOr(Schema.String),
	}),
	message: HomeMessage,
	reads: {
		ping: PingQuery,
	},
}).make({
	init: () => {
		return { savedNote: undefined };
	},
	update: ($, message) => {
		return HomeMessage.match(message, {
			ClickedSaveNote: () => {
				return $.run(
					callApiEndpointCommand({
						kind: "mutation",
						method: "POST",
						pattern: "/api/note",
						input: { text: "hello" },
					}).pipe(
						Command.match({
							onSuccess: (result) => {
								return result.kind === "success"
									? HomeMessage.NoteSaved({
											saved: result.output.saved,
										})
									: HomeMessage.NoteFailed();
							},
							onFailure: () => HomeMessage.NoteFailed(),
						}),
					),
				);
			},
			NoteSaved: ({ saved }) => {
				return { savedNote: saved };
			},
			NoteFailed: () => $.model,
		});
	},
	view: (h, model) => {
		const pingText = AsyncResult.isSuccess(h.reads.ping)
			? h.reads.ping.value.output.status
			: "loading";
		return h.section(
			h.p(h.props.serverOutput),
			h.p(`Ping: ${pingText}`),
			h.button
				.attr("type", "button")
				.on("click", HomeMessage.ClickedSaveNote())
				.children("Save note"),
			model.savedNote === undefined
				? null
				: h.p(`Saved: ${model.savedNote}`),
		);
	},
});

export default createView({
	pattern: "/_index",
	component: HomeView,
});
