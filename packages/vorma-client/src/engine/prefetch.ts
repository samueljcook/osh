import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Scope from "effect/Scope";
import { checkOnlyClientOnlySearchChanged } from "../protocol/search.ts";
import type { RouteRecord } from "../protocol/wire.ts";
import { getActiveCandidate } from "./candidate-slot.ts";
import type { ClientCtx } from "./ctx.ts";
import { PrefetchError } from "./errors.ts";
import type {
	Observer,
	PrefetchEnd,
	PrefetchExit,
	PrefetchState,
} from "./prefetch-state.ts";
import {
	decidePrefetchRelease,
	endPrefetch,
	transitionPrefetch,
} from "./prefetch-state.ts";
import type { Preparation } from "./prepare.ts";
import { startPreparation } from "./prepare.ts";
import type { PageSelection } from "./retained-outputs.ts";
import {
	resolvePageStaleTimeMillis,
	retainOutputs,
	retireOutputs,
} from "./retained-outputs.ts";
import { addSyncFinalizer, checkScopeClosed, closeScope } from "./runtime.ts";
import { getCoreState, patchState, reportBuildSkew } from "./state.ts";
import { readDestination } from "./targets.ts";
import type { BuildSkew, PrefetchResult } from "./types.ts";

export type PrefetchEntry = {
	readonly destination: string;
	readonly href: string;
	state: PrefetchState;
	routes:
		| { readonly kind: "pending"; readonly excluded: Set<string> }
		| {
				readonly kind: "received";
				readonly records: ReadonlyArray<RouteRecord>;
		  };
};

function updatePrefetchState(ctx: ClientCtx): void {
	const preparing = [...ctx.prefetchEntries.values()]
		.filter((entry) => {
			return (
				entry.state.kind === "starting" ||
				entry.state.kind === "preparing"
			);
		})
		.map((entry) => {
			return { href: entry.href };
		});
	const current = getCoreState(ctx).prefetches;
	if (
		current.length === preparing.length &&
		current.every((item, index) => item.href === preparing[index]?.href)
	) {
		return;
	}
	patchState(ctx, { prefetches: preparing });
}

function settleObservers(observers: Set<Observer>, exit: PrefetchExit): void {
	const pendingObservers = [...observers];
	for (const observer of pendingObservers) {
		observers.delete(observer);
		observer.resolve(exit);
	}
}

/** Transfers preparation ownership before publishing or invoking cleanup. */
function endEntry(
	ctx: ClientCtx,
	entry: PrefetchEntry,
	exit: PrefetchEnd,
): Preparation | undefined {
	const state = entry.state;
	if (state.kind === "ended") {
		return undefined;
	}
	const ended = endPrefetch(state, exit);
	entry.state = ended;
	if (ctx.prefetchEntries.get(entry.destination) === entry) {
		ctx.prefetchEntries.delete(entry.destination);
	}
	const preparation =
		state.kind === "starting" ? undefined : state.preparation;
	const takenByNav =
		Exit.isSuccess(ended.exit) && ended.exit.value.kind === "taken-by-nav";
	if (!takenByNav && preparation !== undefined) {
		closeScope(preparation.scope);
	}
	closeScope(state.scope);
	settleObservers(state.observers, ended.exit);
	updatePrefetchState(ctx);
	return preparation;
}

export function retirePreparationsAndOutputs(ctx: ClientCtx): void {
	retireOutputs(ctx);
	const entries = [...ctx.prefetchEntries.values()];
	for (const entry of entries) {
		endEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
	}
}

/** Records a page build-skew response and retires cached page preparations and outputs. */
export function recordBuildSkewAndRetire(
	ctx: ClientCtx,
	skew: BuildSkew,
): void {
	reportBuildSkew(ctx, skew);
	retirePreparationsAndOutputs(ctx);
}

export function evictPrefetches(
	ctx: ClientCtx,
	selection: PageSelection,
): void {
	for (const entry of Array.from(ctx.prefetchEntries.values())) {
		if (
			selection.destinations.has(entry.destination) ||
			(entry.routes.kind === "received" &&
				entry.routes.records.some((record) =>
					selection.patterns.has(record.pattern),
				))
		) {
			endEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
		} else if (entry.routes.kind === "pending") {
			for (const pattern of selection.patterns) {
				entry.routes.excluded.add(pattern);
			}
		}
	}
}

function retireUnheldEntries(ctx: ClientCtx, keep: PrefetchEntry): void {
	const entries = [...ctx.prefetchEntries.values()];
	for (const entry of entries) {
		if (
			entry !== keep &&
			entry.state.kind !== "ended" &&
			entry.state.handles.size === 0
		) {
			endEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
		}
	}
}

function openEntry(ctx: ClientCtx, url: URL, handle: object): PrefetchEntry {
	const starting: Extract<PrefetchState, { kind: "starting" }> = {
		kind: "starting",
		scope: Scope.forkUnsafe(ctx.scope, "sequential"),
		handles: new Set([handle]),
		observers: new Set(),
	};
	const entry: PrefetchEntry = {
		destination: readDestination(url),
		href: url.href,
		state: starting,
		routes: { kind: "pending", excluded: new Set() },
	};
	ctx.prefetchEntries.set(entry.destination, entry);
	retireUnheldEntries(ctx, entry);
	if (entry.state.kind === "ended") {
		return entry;
	}
	const preparation = startPreparation(ctx, {
		url,
		requestKind: "prefetch",
		historyState: undefined,
		mayPrestartLoaders: true,
		acceptRoutes: (records) => {
			const pending = entry.routes;
			entry.routes = { kind: "received", records };
			if (
				pending.kind === "pending" &&
				records.some((record) => pending.excluded.has(record.pattern))
			) {
				endEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
				return false;
			}
			return true;
		},
	});
	if (entry.state !== starting || checkScopeClosed(starting.scope)) {
		closeScope(preparation.scope);
		if (entry.state === starting) {
			endEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
		}
		return entry;
	}
	entry.state = transitionPrefetch(starting, { kind: "start", preparation });
	updatePrefetchState(ctx);
	ctx.runtime.forkInScope(
		starting.scope,
		Effect.map(preparation.ready, (ready) => {
			const state = entry.state;
			if (!ready || state.kind !== "preparing") {
				return;
			}
			entry.state = transitionPrefetch(state, { kind: "ready" });
			updatePrefetchState(ctx);
			settleObservers(state.observers, Exit.succeed({ kind: "ready" }));
		}),
	);
	ctx.runtime.forkInScope(
		starting.scope,
		Effect.map(preparation.outcome, (outcome) => {
			if (entry.state.kind === "ended") {
				return;
			}
			if (outcome.kind === "prepared") {
				const pageStaleMillis = resolvePageStaleTimeMillis(
					outcome.entries,
				);
				if (
					outcome.error === undefined &&
					pageStaleMillis !== undefined &&
					getCoreState(ctx).lifecycle === "ready" &&
					outcome.generation === ctx.generation
				) {
					retainOutputs(ctx, {
						prepared: outcome,
						ttlMillis: pageStaleMillis,
					});
				}
				return;
			}
			endEntry(
				ctx,
				entry,
				outcome.kind === "aborted"
					? Exit.succeed({ kind: "superseded" })
					: Exit.fail(
							new PrefetchError({
								reason: "failed",
								msg: "Prefetch preparation failed.",
								cause: outcome,
							}),
						),
			);
			if (outcome.kind === "build-skew") {
				recordBuildSkewAndRetire(ctx, outcome.skew);
			}
		}),
	);
	return entry;
}

function releaseHandle(
	ctx: ClientCtx,
	entry: PrefetchEntry,
	handle: object,
): void {
	const state = entry.state;
	if (state.kind === "ended") {
		return;
	}
	state.handles.delete(handle);
	switch (decidePrefetchRelease(state)) {
		case "unchanged":
			return;
		case "retire":
			endEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
			return;
		case "keep":
			retireUnheldEntries(ctx, entry);
	}
}

function acquireEntry(ctx: ClientCtx, url: URL, handle: object): PrefetchEntry {
	const entry = ctx.prefetchEntries.get(readDestination(url));
	if (entry === undefined || entry.state.kind === "ended") {
		return openEntry(ctx, url, handle);
	}
	entry.state.handles.add(handle);
	return entry;
}

function checkDestinationActiveOrCommitted(ctx: ClientCtx, url: URL): boolean {
	const destination = readDestination(url);
	const frame = getCoreState(ctx).frame;
	if (
		frame !== undefined &&
		(destination === frame.destination ||
			checkOnlyClientOnlySearchChanged({
				currentUrl: new URL(frame.href),
				nextUrl: url,
				clientOnlySearchShapes: frame.clientOnlySearchShapes,
			}))
	) {
		return true;
	}
	const candidate = getActiveCandidate(ctx);
	return (
		candidate !== undefined &&
		destination === readDestination(new URL(candidate.intent.href))
	);
}

/** Prepares a destination as an interruptible Effect; interruption releases caller ownership. */
export function prefetchDestinationEffect(
	ctx: ClientCtx,
	input: { readonly url: URL },
): Effect.Effect<PrefetchResult, PrefetchError> {
	return Effect.callback<PrefetchResult, PrefetchError>((resume) => {
		const coreState = getCoreState(ctx);
		if (coreState.lifecycle !== "ready" || coreState.frame === undefined) {
			resume(Effect.interrupt);
			return;
		}
		if (checkDestinationActiveOrCommitted(ctx, input.url)) {
			resume(Effect.succeed({ kind: "not-needed" }));
			return;
		}
		const handle = {};
		const entry = acquireEntry(ctx, input.url, handle);
		const active = entry.state;
		if (active.kind === "ended") {
			resume(active.exit);
			return;
		}
		const scope = Scope.forkUnsafe(active.scope, "sequential");
		const observers = active.observers;
		type CallerState =
			| { readonly kind: "pending" }
			| { readonly kind: "keeping"; readonly keepers: Set<object> }
			| { readonly kind: "ended" };
		let state: CallerState = { kind: "pending" };

		function finish(exit: PrefetchExit): void {
			const previous = state;
			if (previous.kind === "ended") {
				return;
			}
			state = { kind: "ended" };
			observers.delete(observer);
			if (previous.kind === "keeping") {
				previous.keepers.delete(handle);
			}
			closeScope(scope);
			if (previous.kind === "pending") {
				resume(exit);
			}
		}

		const observer: Observer = {
			resolve(exit) {
				if (state.kind !== "pending") {
					return;
				}
				if (!Exit.isSuccess(exit) || exit.value.kind !== "ready") {
					finish(exit);
					return;
				}
				const current = entry.state;
				if (current.kind !== "ready") {
					finish(
						current.kind === "ended"
							? current.exit
							: Exit.succeed({ kind: "superseded" }),
					);
					return;
				}
				const { keepers } = current;
				keepers.add(handle);
				state = { kind: "keeping", keepers };
				releaseHandle(ctx, entry, handle);
				resume(Effect.succeed({ kind: "ready" }));
			},
		};

		addSyncFinalizer(scope, () => {
			finish(
				getCoreState(ctx).lifecycle === "disposed"
					? Exit.interrupt()
					: entry.state.kind === "ended"
						? entry.state.exit
						: Exit.succeed({ kind: "superseded" }),
			);
		});

		if (checkScopeClosed(scope)) {
			return;
		}
		if (entry.state.kind === "ready") {
			observer.resolve(Exit.succeed({ kind: "ready" }));
		} else if (entry.state.kind === "ended") {
			finish(entry.state.exit);
		} else {
			entry.state.observers.add(observer);
		}

		return Effect.sync(() => {
			const previous = state;
			finish(Exit.interrupt());
			if (previous.kind === "pending") {
				releaseHandle(ctx, entry, handle);
			} else if (
				previous.kind === "keeping" &&
				decidePrefetchRelease(entry.state) === "retire"
			) {
				endEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
			}
		});
	});
}

/**
 * Holds speculative work until the returned function releases its ownership.
 * Skips destinations that are already committed or actively being navigated to.
 */
export function holdPrefetch(ctx: ClientCtx, url: URL): () => void {
	const coreState = getCoreState(ctx);
	if (
		coreState.lifecycle !== "ready" ||
		coreState.frame === undefined ||
		checkDestinationActiveOrCommitted(ctx, url)
	) {
		return () => undefined;
	}
	const handle = {};
	const entry = acquireEntry(ctx, url, handle);
	let ownership: "held" | "released" = "held";
	return () => {
		if (ownership === "released") {
			return;
		}
		ownership = "released";
		releaseHandle(ctx, entry, handle);
	};
}

/**
 * Holds an already-active prefetch for `destination` without starting a new
 * request, returning a release function when a live entry exists.
 */
export function holdExistingPrefetch(
	ctx: ClientCtx,
	destination: string,
): (() => void) | undefined {
	const entry = ctx.prefetchEntries.get(destination);
	if (entry === undefined || entry.state.kind === "ended") {
		return undefined;
	}
	const handle = {};
	entry.state.handles.add(handle);
	let ownership: "held" | "released" = "held";
	return () => {
		if (ownership === "released") {
			return;
		}
		ownership = "released";
		releaseHandle(ctx, entry, handle);
	};
}

/** Transfers preparation ownership to navigation and ends prefetch observers. */
export function takePrefetchForNav(
	ctx: ClientCtx,
	destination: string,
): { readonly preparation: Preparation } | undefined {
	const entry = ctx.prefetchEntries.get(destination);
	if (entry === undefined) {
		return undefined;
	}
	const preparation = endEntry(
		ctx,
		entry,
		Exit.succeed({ kind: "taken-by-nav" }),
	);
	return preparation === undefined ? undefined : { preparation };
}
