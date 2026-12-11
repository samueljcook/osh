import * as Cause from "effect/Cause";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Scope from "effect/Scope";
import type { RouteEntry } from "./core-state.ts";
import { addSyncFinalizer, createRetainedResource } from "./runtime.ts";
import type { RetainResourceFn } from "./views.ts";

/*
Per-layer Effect `Scope` and reference-counted keyed resource ownership.
Every mounted route layer owns a `LayerResources` instance shared between its
`clientLoader` (when defined) and its mounted view component. Departing layers
release their holds in reverse hierarchical order (innermost child before
parent layout) strictly after the renderer confirms unmount.
*/

/** A reference-counted long-lived Effect resource acquired through `retainResource`. */
export type KeyedResourceRecord = {
	readonly value: unknown;
	readonly retain: () => (() => void) | undefined;
};

/** Reference-counted Effect `Scope` and keyed resource ownership for one route layer. */
export type LayerResources = {
	/** Effect `Scope` owned by this layer; stays open until all frames and caches release it. */
	readonly scope: Scope.Closeable;
	/** True when any finalizer was registered on `scope` or `retainResource` was invoked. */
	readonly used: boolean;
	/** Ref-counted keyed resource helper shared between `clientLoader` and mounted views. */
	readonly retainResource: RetainResourceFn;
	/** Adds a hold on this layer; returns a release callback or `undefined` if already closed. */
	readonly retain: () => (() => void) | undefined;
};

type ResourceLifecycle =
	| {
			readonly kind: "open";
			usedKeyedResource: boolean;
			readonly ownedKeyedResources: Map<KeyedResourceRecord, () => void>;
	  }
	| {
			readonly kind: "closed";
			readonly used: boolean;
	  };

function closeLayerEffectScope(
	scope: Scope.Closeable,
	onCleanupErrorFn: (cause: unknown) => void,
): void {
	const closing = Scope.closeUnsafe(scope, Exit.void);
	if (closing === undefined) {
		return;
	}
	Effect.runCallback(closing, {
		onExit: (exit) => {
			if (Exit.isFailure(exit)) {
				onCleanupErrorFn(Cause.squash(exit.cause));
			}
		},
	});
}

/**
 * Creates a `LayerResources` container owned under `documentScope`.
 * When `preparationScope` is provided, an initial hold binds the layer to
 * `preparationScope` until a committed frame or cache retains it.
 */
export function createLayerResources(input: {
	readonly preparationScope?: Scope.Closeable | undefined;
	readonly documentScope: Scope.Closeable;
	readonly retainedResources: Map<string, KeyedResourceRecord>;
	readonly onCleanupErrorFn: (cause: unknown) => void;
}): LayerResources {
	const scope = Scope.makeUnsafe("sequential");
	let lifecycle: ResourceLifecycle = {
		kind: "open",
		usedKeyedResource: false,
		ownedKeyedResources: new Map(),
	};

	function disposeAll(): void {
		if (lifecycle.kind === "closed") {
			return;
		}
		const used = scope.state._tag === "Open" || lifecycle.usedKeyedResource;
		const releases = Array.from(lifecycle.ownedKeyedResources.values());
		lifecycle.ownedKeyedResources.clear();
		lifecycle = { kind: "closed", used };
		closeLayerEffectScope(scope, input.onCleanupErrorFn);
		for (let index = releases.length - 1; index >= 0; index -= 1) {
			releases[index]!();
		}
	}

	const output = createRetainedResource({
		owner: input.documentScope,
		dispose: disposeAll,
	});
	if (input.preparationScope !== undefined) {
		const releasePreparation = output.retain();
		if (releasePreparation !== undefined) {
			addSyncFinalizer(
				input.preparationScope,
				releasePreparation,
				input.onCleanupErrorFn,
			);
		} else {
			disposeAll();
		}
	}

	function attachExistingRecord(record: KeyedResourceRecord): void {
		if (lifecycle.kind !== "open") {
			return;
		}
		lifecycle.usedKeyedResource = true;
		if (!lifecycle.ownedKeyedResources.has(record)) {
			const release = record.retain();
			if (release !== undefined) {
				lifecycle.ownedKeyedResources.set(record, release);
			}
		}
	}

	function retainKeyedResource<Value, E = never, R = never>(args: {
		readonly key: string;
		readonly acquire: Effect.Effect<Value, E, Scope.Scope | R>;
	}): Effect.Effect<Value, E, R> {
		return Effect.suspend(() => {
			const existing = input.retainedResources.get(args.key);
			if (existing !== undefined) {
				attachExistingRecord(existing);
				return Effect.succeed(existing.value as Value);
			}
			return Effect.uninterruptibleMask((restore) => {
				const resourceScope = Scope.makeUnsafe("sequential");
				return restore(Scope.provide(resourceScope)(args.acquire)).pipe(
					Effect.onExit((exit) => {
						if (Exit.isFailure(exit)) {
							return Effect.sync(() => {
								closeLayerEffectScope(
									resourceScope,
									input.onCleanupErrorFn,
								);
							});
						}
						return Effect.void;
					}),
					Effect.map((value) => {
						// Another concurrent loader or view may have populated the same key while awaiting.
						const raced = input.retainedResources.get(args.key);
						if (raced !== undefined) {
							closeLayerEffectScope(
								resourceScope,
								input.onCleanupErrorFn,
							);
							attachExistingRecord(raced);
							return raced.value as Value;
						}
						if (lifecycle.kind !== "open") {
							closeLayerEffectScope(
								resourceScope,
								input.onCleanupErrorFn,
							);
							return value;
						}
						const resource = createRetainedResource({
							owner: input.documentScope,
							dispose: () => {
								if (
									input.retainedResources.get(args.key) ===
									record
								) {
									input.retainedResources.delete(args.key);
								}
								closeLayerEffectScope(
									resourceScope,
									input.onCleanupErrorFn,
								);
							},
						});
						const record: KeyedResourceRecord = {
							value,
							retain: resource.retain,
						};
						const release = resource.retain();
						if (release !== undefined) {
							lifecycle.usedKeyedResource = true;
							input.retainedResources.set(args.key, record);
							lifecycle.ownedKeyedResources.set(record, release);
						} else {
							closeLayerEffectScope(
								resourceScope,
								input.onCleanupErrorFn,
							);
						}
						return value;
					}),
				);
			});
		});
	}

	return {
		scope,
		get used() {
			// In Effect 4, a Scope starts in `"Empty"` and transitions to `"Open"` only when a finalizer is registered.
			return lifecycle.kind === "closed"
				? lifecycle.used
				: scope.state._tag === "Open" || lifecycle.usedKeyedResource;
		},
		retainResource: retainKeyedResource,
		retain: output.retain,
	};
}

/**
 * Retains every layer in `entries` and returns a release callback that releases
 * holds in deterministic reverse hierarchical order (innermost child before
 * parent layout).
 */
export function retainLayerResources(
	entries: ReadonlyArray<RouteEntry>,
): () => void {
	const seen = new Set<LayerResources>();
	const ordered: Array<LayerResources> = [];
	for (const entry of entries) {
		if (!seen.has(entry.layerResources)) {
			seen.add(entry.layerResources);
			ordered.push(entry.layerResources);
		}
	}
	const releases: Array<() => void> = [];
	for (const resource of ordered) {
		const release = resource.retain();
		if (release !== undefined) {
			releases.push(release);
		}
	}
	let done = false;
	return () => {
		if (done) {
			return;
		}
		done = true;
		for (let index = releases.length - 1; index >= 0; index -= 1) {
			releases[index]!();
		}
	};
}
