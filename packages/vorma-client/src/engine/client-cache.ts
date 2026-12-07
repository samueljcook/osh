import * as Cause from "effect/Cause";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Option from "effect/Option";
import * as Scope from "effect/Scope";
import * as ScopedCache from "effect/ScopedCache";

type AcquireEntry<Value> = Effect.Effect<Value, never, Scope.Scope>;

/** A client publishes completed reads here. Each cached read owns its resources until eviction. */
export function createClientCache<Value>(owner: Scope.Closeable) {
	const acquireEntry = Context.Service<AcquireEntry<Value>>(
		"vorma/AcquireCacheEntry",
	);
	const cache = Effect.runSync(
		Scope.provide(
			ScopedCache.make({
				capacity: 64,
				lookup: (_key: string) => Effect.flatten(acquireEntry),
				requireServicesAt: "lookup",
			}),
			owner,
		),
	);
	return {
		get: (key: string): Value | undefined => {
			return cache.state._tag === "Closed"
				? undefined
				: Option.getOrUndefined(
						Effect.runSync(ScopedCache.getSuccess(cache, key)),
					);
		},
		put: (key: string, acquire: AcquireEntry<Value>): void => {
			if (cache.state._tag === "Closed") {
				return;
			}
			const written = Effect.runSyncExit(
				Effect.provideService(
					ScopedCache.refresh(cache, key),
					acquireEntry,
					acquire,
				),
			);
			if (Exit.isFailure(written)) {
				// An evicted page can dispose the entire client during its cleanup.
				if (
					owner.state._tag === "Closed" &&
					Cause.hasInterruptsOnly(written.cause)
				) {
					return;
				}
				Effect.runSync(written);
			}
			if (owner.state._tag !== "Closed") {
				Effect.runSync(ScopedCache.getSuccess(cache, key));
			}
		},
		remove: (key: string): void => {
			if (cache.state._tag === "Open") {
				Effect.runSync(ScopedCache.invalidate(cache, key));
			}
		},
		clear: (): void => {
			if (cache.state._tag === "Open") {
				Effect.runSync(ScopedCache.invalidateAll(cache));
			}
		},
		entries: (): Array<[string, Value]> => {
			return cache.state._tag === "Closed"
				? []
				: Effect.runSync(ScopedCache.entries(cache));
		},
	};
}

export type ClientCache<Value> = ReturnType<typeof createClientCache<Value>>;
