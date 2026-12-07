import * as Exit from "effect/Exit";
import type * as Scope from "effect/Scope";
import type { PrefetchError } from "./errors.ts";
import type { Preparation } from "./prepare.ts";
import type { PrefetchResult } from "./types.ts";

export type PrefetchExit = Exit.Exit<PrefetchResult, PrefetchError>;

export type Observer = { readonly resolve: (exit: PrefetchExit) => void };
export type PrefetchEnd = PrefetchExit;

type EntryOwners = {
	readonly scope: Scope.Closeable;
	readonly handles: Set<object>;
	readonly observers: Set<Observer>;
};

export type PrefetchState =
	| (EntryOwners & { readonly kind: "starting" })
	| (EntryOwners & {
			readonly kind: "preparing";
			readonly preparation: Preparation;
	  })
	| (EntryOwners & {
			readonly kind: "ready";
			readonly preparation: Preparation;
			readonly keepers: Set<object>;
	  })
	| { readonly kind: "ended"; readonly exit: PrefetchEnd };

type PrefetchEvent =
	| { readonly kind: "start"; readonly preparation: Preparation }
	| { readonly kind: "ready" };

export function transitionPrefetch(
	state: PrefetchState,
	event: PrefetchEvent,
): PrefetchState {
	switch (event.kind) {
		case "start":
			return state.kind === "starting"
				? {
						...state,
						kind: "preparing",
						preparation: event.preparation,
					}
				: state;
		case "ready":
			return state.kind === "preparing"
				? { ...state, kind: "ready", keepers: new Set() }
				: state;
	}
}

export function endPrefetch(
	state: PrefetchState,
	exit: PrefetchEnd,
): Extract<PrefetchState, { kind: "ended" }> {
	if (state.kind === "ended") {
		return state;
	}
	const normalized =
		state.kind === "starting" &&
		Exit.isSuccess(exit) &&
		exit.value.kind === "taken-by-nav"
			? Exit.succeed<PrefetchResult>({ kind: "superseded" })
			: exit;
	return {
		kind: "ended",
		exit: normalized,
	};
}

/** A ready caller can keep one unheld destination until another preparation replaces it. */
export function decidePrefetchRelease(
	state: PrefetchState,
): "unchanged" | "keep" | "retire" {
	if (state.kind === "ended" || state.handles.size > 0) {
		return "unchanged";
	}
	return state.kind === "ready" && state.keepers.size > 0 ? "keep" : "retire";
}
