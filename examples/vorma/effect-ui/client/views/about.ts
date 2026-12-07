import { createView, urlSyncSubscription } from "@vorma/client/effect-ui";
import * as Schema from "effect/Schema";
import * as Html from "effect/ui/html/Html";
import * as UiSchema from "effect/ui/UiSchema";

const AboutMessage = UiSchema.TaggedEnum({
	ClickedShowDetails: {},
});

const AboutView = Html.component({
	name: "AboutView",
	model: Schema.Struct({
		showDetails: Schema.Boolean,
	}),
	message: AboutMessage,
}).make({
	init: () => {
		return { showDetails: false };
	},
	subscriptions: ({ model }) => {
		return [
			urlSyncSubscription({
				pattern: "/about",
				hash: model.showDetails ? "details" : "",
				replace: true,
			}),
		];
	},
	update: (_$, message) => {
		return AboutMessage.match(message, {
			ClickedShowDetails: () => {
				return { showDetails: true };
			},
		});
	},
	view: (h) => {
		return h.section(
			h.p("The root counter retains its value during navigation."),
			h.button
				.attr("type", "button")
				.on("click", AboutMessage.ClickedShowDetails())
				.children("Show details"),
		);
	},
});

export default createView({
	pattern: "/about",
	component: AboutView,
});
