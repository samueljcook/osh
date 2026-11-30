type ActiveProcess<Process> = {
	readonly kind: "starting" | "ready";
	readonly process: Process;
};
type StoppingProcess<Process, Signal> = {
	readonly kind: "stopping";
	readonly process: Process;
	readonly completed: Signal;
};
export type ProcessOwnership<Process, Signal> =
	| { readonly kind: "idle" }
	| ActiveProcess<Process>
	| StoppingProcess<Process, Signal>;

export function observeProcessReady<Process, Signal>(
	state: ProcessOwnership<Process, Signal>,
	process: Process,
): ProcessOwnership<Process, Signal> {
	return state.kind === "starting" && state.process === process
		? { kind: "ready", process }
		: state;
}

export function beginProcessStop<Process, Signal>(
	state: ActiveProcess<Process>,
	completed: Signal,
): StoppingProcess<Process, Signal> {
	return { kind: "stopping", process: state.process, completed };
}

export function observeProcessExit<Process, Signal>(
	state: ProcessOwnership<Process, Signal>,
	process: Process,
) {
	if (
		(state.kind === "starting" || state.kind === "ready") &&
		state.process === process
	) {
		return {
			kind: "hold-port",
			active: state,
			reportExit: state.kind === "ready",
		} as const;
	}
	return { kind: "settle-start" } as const;
}

export function finishProcessStop<Process, Signal>(
	state: ProcessOwnership<Process, Signal>,
	stopping: StoppingProcess<Process, Signal>,
): ProcessOwnership<Process, Signal> {
	return state === stopping ? { kind: "idle" } : state;
}
