import { createView, Link } from "@vorma/client/react";

export default createView({
	pattern: "/workspace",
	// Blocking shell layout authorizing the `workspace` immediate pack.
	component: (props) => {
		return (
			<section data-workspace-shell="">
				<h2>{props.serverOutput.workspace_name}</h2>
				<nav>
					<Link
						pattern="/workspace/:section"
						params={{ section: "inbox" }}
					>
						Inbox
					</Link>{" "}
					<Link
						pattern="/workspace/:section"
						params={{ section: "tasks" }}
					>
						Tasks
					</Link>{" "}
					<Link pattern="/workspace/notes">Notes (Offline)</Link>
				</nav>
				<props.Outlet />
			</section>
		);
	},
});
