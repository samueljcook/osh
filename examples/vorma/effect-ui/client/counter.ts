import * as Schema from "effect/Schema";
import * as Html from "effect/ui/html/Html";
import * as UiSchema from "effect/ui/UiSchema";

const CounterMessage = UiSchema.TaggedEnum({
	ClickedIncrement: {},
});

export const RenderCounter = Html.component({
	name: "RenderCounter",
	model: Schema.Number,
	message: CounterMessage,
}).make({
	init: () => 0,
	update: ($) => $.model + 1,
	view: (h, count) => {
		return h.button
			.attr("type", "button")
			.on("click", CounterMessage.ClickedIncrement())
			.children(`Count: ${count}`);
	},
});
