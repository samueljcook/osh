import { createView, viewPropsSchema } from "@vorma/client/effect-ui";
import * as Schema from "effect/Schema";
import * as Html from "effect/ui/html/Html";
import * as UiSchema from "effect/ui/UiSchema";

const NotesMsg = UiSchema.TaggedEnum({
	UpdateNote: { text: Schema.String },
});

const WorkspaceNotesView = Html.component({
	name: "WorkspaceNotesView",
	props: viewPropsSchema("/workspace/notes"),
	model: Schema.Struct({ note: Schema.String }),
	message: NotesMsg,
}).make({
	init: () => {
		return { note: "" };
	},
	update: ($, message) => {
		return NotesMsg.match(message, {
			UpdateNote: ({ text }) => {
				return { note: text };
			},
		});
	},
	view: (h, model) => {
		return h.article.attr("data-workspace-notes", "").children(
			h.h3("Local Workspace Notes"),
			h.p(
				"This client-only immediate route requires zero server requests.",
			),
			h.input
				.attr("type", "text")
				.attr("placeholder", "Write a local note...")
				.value(model.note)
				.on("input", (event) =>
					NotesMsg.UpdateNote({ text: event.value }),
				),
			h.p.attr("data-note-preview", "").children(model.note),
		);
	},
});

export default createView({
	pattern: "/workspace/notes",
	component: WorkspaceNotesView,
});
