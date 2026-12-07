import * as Cause from "effect/Cause";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Scope from "effect/Scope";
import type { RouteEntry } from "./core-state.ts";
import { addSyncFinalizer, createRetainedResource } from "./runtime.ts";

/** A reference-counted long-lived Effect resource acquired through `ctx.retainResource`. */
export type KeyedResourceRecord = {
	readonly value: unknown;
	readonly retain: () => (() => void) | undefined;
};

/** The preparation, frame, and cache references to one client-loader output's Effect `Scope`. */
export type ClientOutputResources = {
	/** Effect `Scope` provided to `clientLoader`; stays open until all frames and caches release this output. */
	readonly outputScope: Scope.Closeable;
	/** True when `clientLoader` registered at least one finalizer on `outputScope` or called `retainResource`. */
	readonly used: boolean;
	readonly retainResource: <Value, E = never, R = never>(input: {
		readonly key: string;
		readonly acquire: Effect.Effect<Value, E, Scope.Scope | R>;
	}) => Effect.Effect<Value, E, R>;
	/** Adds a hold on the output; returns a release callback or undefined if already closed. */
	readonly retain: () => (() => void) | undefined;
};

function closeOutputEffectScope(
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

export function createClientOutputResources(input: {
	readonly preparationScope: Scope.Closeable;
	readonly documentScope: Scope.Closeable;
	readonly retainedResources: Map<string, KeyedResourceRecord>;
	readonly onCleanupErrorFn: (cause: unknown) => void;
}): ClientOutputResources {
	const outputScope = Scope.makeUnsafe("sequential");
	let closed = false;
	let usedKeyedResource = false;
	let hadOutputFinalizers = false;
	const ownedKeyedResources = new Map<KeyedResourceRecord, () => void>();

	function disposeAll(): void {
		if (closed) {
			return;
		}
		closed = true;
		if (outputScope.state._tag === "Open") {
			hadOutputFinalizers = true;
		}
		closeOutputEffectScope(outputScope, input.onCleanupErrorFn);
		const releases = Array.from(ownedKeyedResources.values());
		ownedKeyedResources.clear();
		for (const release of releases) {
			release();
		}
	}

	const output = createRetainedResource({
		owner: input.documentScope,
		dispose: disposeAll,
	});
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

	function retainKeyedResource<Value, E = never, R = never>(args: {
		readonly key: string;
		readonly acquire: Effect.Effect<Value, E, Scope.Scope | R>;
	}): Effect.Effect<Value, E, R> {
		return Effect.suspend(() => {
			const existing = input.retainedResources.get(args.key);
			if (existing !== undefined) {
				usedKeyedResource = true;
				if (!closed && !ownedKeyedResources.has(existing)) {
					const release = existing.retain();
					if (release !== undefined) {
						ownedKeyedResources.set(existing, release);
					}
				}
				return Effect.succeed(existing.value as Value);
			}
			const resourceScope = Scope.makeUnsafe("sequential");
			return Scope.provide(resourceScope)(args.acquire).pipe(
				Effect.onExit((exit) => {
					if (Exit.isFailure(exit)) {
						return Effect.sync(() => {
							closeOutputEffectScope(
								resourceScope,
								input.onCleanupErrorFn,
							);
						});
					}
					return Effect.void;
				}),
				Effect.map((value) => {
					// Another concurrent loader may have populated the same key while awaiting.
					const raced = input.retainedResources.get(args.key);
					if (raced !== undefined) {
						closeOutputEffectScope(
							resourceScope,
							input.onCleanupErrorFn,
						);
						usedKeyedResource = true;
						if (!closed && !ownedKeyedResources.has(raced)) {
							const release = raced.retain();
							if (release !== undefined) {
								ownedKeyedResources.set(raced, release);
							}
						}
						return raced.value as Value;
					}
					if (closed) {
						closeOutputEffectScope(
							resourceScope,
							input.onCleanupErrorFn,
						);
						return value;
					}
					const resource = createRetainedResource({
						owner: input.documentScope,
						dispose: () => {
							if (
								input.retainedResources.get(args.key) === record
							) {
								input.retainedResources.delete(args.key);
							}
							closeOutputEffectScope(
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
						usedKeyedResource = true;
						input.retainedResources.set(args.key, record);
						ownedKeyedResources.set(record, release);
					} else {
						closeOutputEffectScope(
							resourceScope,
							input.onCleanupErrorFn,
						);
					}
					return value;
				}),
			);
		});
	}

	return {
		outputScope,
		get used() {
			// In Effect 4, a Scope starts in `"Empty"` and transitions to `"Open"` only when at least one finalizer is registered.
			return (
				hadOutputFinalizers ||
				outputScope.state._tag === "Open" ||
				usedKeyedResource
			);
		},
		retainResource: retainKeyedResource,
		retain: output.retain,
	};
}

/** Keeps each output alive until this frame or cached page releases it. */
export function retainClientOutputs(
	entries: ReadonlyArray<RouteEntry>,
): () => void {
	const resources = new Set(
		entries.map((entry) => entry.clientOutputResources),
	);
	const releases: Array<() => void> = [];
	for (const resource of resources) {
		if (resource === undefined) {
			continue;
		}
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
		for (const release of releases) {
			release();
		}
	};
}
