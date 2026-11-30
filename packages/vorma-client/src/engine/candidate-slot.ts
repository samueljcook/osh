import type {
	Candidate,
	ClientCtx,
	DepartedEntryLocation,
	NavMachine,
} from "./ctx.js";

/** Projects the candidate that owns the running navigation state. */
export function getActiveCandidate(ctx: ClientCtx): Candidate | undefined {
	const machine = ctx.navMachine;
	return machine.kind === "running" ? machine.candidate : undefined;
}

/** Checks whether the navigation machine is idle and ready to start revalidation work. */
export function checkNavIdle(ctx: ClientCtx): boolean {
	return ctx.navMachine.kind === "idle";
}

type NavEvent =
	| { readonly kind: "activate"; readonly candidate: Candidate }
	| { readonly kind: "vacate" }
	| { readonly kind: "return"; readonly departed: DepartedEntryLocation }
	| { readonly kind: "moved" }
	| { readonly kind: "dispose" };

/** A disposed slot is terminal. Only a running traversal can start a history return. */
export function transitionNav(
	machine: NavMachine,
	event: NavEvent,
): NavMachine {
	if (machine.kind === "disposed") {
		return machine;
	}
	switch (event.kind) {
		case "activate":
			return { kind: "running", candidate: event.candidate };
		case "vacate":
			return machine.kind === "idle" ? machine : { kind: "idle" };
		case "return":
			return machine.kind === "running" &&
				(machine.candidate.role.kind === "traversal" ||
					machine.candidate.role.kind === "redirected-traversal")
				? {
						kind: "returning-history",
						departed: event.departed,
						phase: "initiating",
					}
				: machine;
		case "moved":
			return machine.kind === "returning-history" &&
				machine.phase === "initiating"
				? { ...machine, phase: "awaiting-popstate" }
				: machine;
		case "dispose":
			return { kind: "disposed" };
	}
}
