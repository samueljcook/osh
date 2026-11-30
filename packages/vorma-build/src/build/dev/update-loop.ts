import {
	mergeDevWork,
	NO_DEV_WORK,
	testDevWorkRequested,
	type DevWork,
} from "./work.js";

export type RunningUpdate<Signal> = {
	readonly kind: "running";
	readonly work: DevWork;
	readonly queued: DevWork;
	readonly superseded: Signal;
	readonly phase: "supersedable" | "restarting-vite";
};

export type UpdateLoop<Signal> =
	| { readonly kind: "idle"; readonly queued: DevWork; readonly wake: Signal }
	| RunningUpdate<Signal>;

export function startUpdate<Signal>(
	work: DevWork,
	superseded: Signal,
): RunningUpdate<Signal> {
	return {
		kind: "running",
		work,
		queued: NO_DEV_WORK,
		superseded,
		phase: "supersedable",
	};
}

export function enqueueUpdate<Signal>(
	current: UpdateLoop<Signal>,
	work: DevWork,
) {
	if (!testDevWorkRequested(work)) {
		return { state: current, notify: undefined };
	}
	const queued = mergeDevWork({ left: current.queued, right: work });
	const notify =
		current.kind === "idle"
			? current.wake
			: work.serverWork && current.phase === "supersedable"
				? current.superseded
				: undefined;
	return { state: { ...current, queued }, notify };
}

/** Server work can interrupt a build as soon as Vite finishes its restart. */
export function changeUpdatePhase<Signal>(
	current: RunningUpdate<Signal>,
	phase: RunningUpdate<Signal>["phase"],
) {
	return {
		state: { ...current, phase },
		notify:
			phase === "supersedable" && current.queued.serverWork
				? current.superseded
				: undefined,
	};
}

export function finishUpdate<Signal>(
	current: RunningUpdate<Signal>,
	outcome: "completed" | "superseded",
	wake: Signal,
): UpdateLoop<Signal> {
	return {
		kind: "idle",
		wake,
		queued:
			outcome === "superseded"
				? mergeDevWork({ left: current.work, right: current.queued })
				: current.queued,
	};
}
