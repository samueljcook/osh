import { createView, Link, viewPropsSchema } from "@vorma/client/effect-ui";
import * as Schema from "effect/Schema";
import * as Html from "effect/ui/html/Html";

const WorkspaceShellView = Html.component({
	name: "WorkspaceShellView",
	props: viewPropsSchema("/workspace"),
	model: Schema.Struct({}),
	message: Schema.Never,
	slots: ["outlet"],
}).make({
	init: () => {
		return {};
	},
	update: ($) => $.model,
	view: (h) => {
		return h.section.attr("data-workspace-shell", "").children(
			h.h2(h.props.serverOutput.workspace_name),
			h.nav(
				Link(h, {
					key: "inbox",
					props: {
						pattern: "/workspace/:section",
						params: { section: "inbox" },
					},
					view: (link) => link.anchor(h.a).children("Inbox"),
				}),
				" ",
				Link(h, {
					key: "tasks",
					props: {
						pattern: "/workspace/:section",
						params: { section: "tasks" },
					},
					view: (link) => link.anchor(h.a).children("Tasks"),
				}),
				" ",
				Link(h, {
					key: "notes",
					props: { pattern: "/workspace/notes" },
					view: (link) =>
						link.anchor(h.a).children("Notes (Offline)"),
				}),
			),
			h.slots.outlet,
		);
	},
});

export default createView({
	pattern: "/workspace",
	// Blocking shell layout authorizing the `workspace` immediate pack.
	component: WorkspaceShellView,
});
