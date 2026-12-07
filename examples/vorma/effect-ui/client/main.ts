import {
	createVormaClient,
	defaultErrorPropsSchema,
} from "@vorma/client/effect-ui";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";
import * as Html from "effect/ui/html/Html";

const DefaultError = Html.component({
	name: "DefaultError",
	props: defaultErrorPropsSchema(),
	model: Schema.Struct({}),
	message: Schema.Never,
}).make({
	init: () => {
		return {};
	},
	update: ($) => $.model,
	view: (h) => h.p.attr("role", "alert").children(h.props.error.kind),
});

const client = createVormaClient({
	defaultErrorComponent: DefaultError,
});

export default client;

Effect.runFork(Layer.launch(client.layer));
