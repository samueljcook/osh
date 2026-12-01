import { callWithResult } from "primitives-ts/results";
import type { ClientOutputScope } from "../protocol/views.js";
import type { RouteEntry } from "./core-state.js";
import type { ClientScope } from "./runtime.js";

/** A reference-counted long-lived resource acquired through `ctx.retainResource`. */
export type KeyedResourceRecord = {
	readonly key: string;
	readonly value: unknown;
	readonly scope: ClientScope;
	readonly publicScope: ClientOutputScope;
	holds: number;
	disposed: boolean;
};

/** The preparation, frame, and cache references to one client-loader output. */
export type ClientOutputResources = {
	readonly outputScope: ClientOutputScope;
	readonly used: boolean;
	readonly retainResource: <Value>(input: {
		readonly key: string;
		readonly acquire: (scope: ClientOutputScope) => Value;
	}) => Value;
	/** Adds a hold on the output; returns a release callback or undefined if already closed. */
	readonly retain: () => (() => void) | undefined;
};

export function createClientOutputResources(input: {
	readonly preparationScope: ClientScope;
	readonly documentScope: ClientScope;
	readonly retainedResources: Map<string, KeyedResourceRecord>;
}): ClientOutputResources {
	type OutputState =
		| { readonly kind: "dormant" }
		| {
				readonly kind: "active";
				readonly scope: ClientScope;
				readonly publicScope: ClientOutputScope;
		  }
		| { readonly kind: "closed-unused" }
		| {
				readonly kind: "closed-used";
				readonly publicScope: ClientOutputScope;
		  };

	let state: OutputState = { kind: "dormant" };
	let holds = 1;
	let closed = false;
	const ownedKeyedResources = new Set<KeyedResourceRecord>();

	function releaseKeyedResource(record: KeyedResourceRecord): void {
		if (record.disposed) {
			return;
		}
		record.holds -= 1;
		if (record.holds > 0) {
			return;
		}
		record.disposed = true;
		if (input.retainedResources.get(record.key) === record) {
			input.retainedResources.delete(record.key);
		}
		record.scope.dispose();
	}

	function disposeAll(): void {
		const previous = state;
		if (previous.kind === "dormant") {
			state = { kind: "closed-unused" };
		} else if (previous.kind === "active") {
			state = {
				kind: "closed-used",
				publicScope: previous.publicScope,
			};
			previous.scope.dispose();
		}
		const toRelease = Array.from(ownedKeyedResources);
		ownedKeyedResources.clear();
		for (const record of toRelease) {
			releaseKeyedResource(record);
		}
	}

	function releaseHold(): void {
		if (closed) {
			return;
		}
		holds -= 1;
		if (holds === 0) {
			closed = true;
			disposeAll();
		}
	}

	let creatorReleased = false;
	input.preparationScope.addCleanup(() => {
		if (creatorReleased) {
			return;
		}
		creatorReleased = true;
		releaseHold();
	});

	function retainKeyedResource<Value>(args: {
		readonly key: string;
		readonly acquire: (scope: ClientOutputScope) => Value;
	}): Value {
		const existing = input.retainedResources.get(args.key);
		if (existing !== undefined && !existing.disposed) {
			if (!closed && !ownedKeyedResources.has(existing)) {
				existing.holds += 1;
				ownedKeyedResources.add(existing);
			}
			return existing.value as Value;
		}
		const resourceScope = input.documentScope.createChild();
		const publicScope: ClientOutputScope = {
			signal: resourceScope.signal,
			addCleanup: resourceScope.addCleanup,
		};
		const acquired = callWithResult(() => args.acquire(publicScope));
		if (acquired.kind === "error") {
			resourceScope.dispose();
			throw acquired.error;
		}
		const value = acquired.value;
		const record: KeyedResourceRecord = {
			key: args.key,
			value,
			scope: resourceScope,
			publicScope,
			holds: 1,
			disposed: false,
		};
		if (closed) {
			record.disposed = true;
			resourceScope.dispose();
			return value;
		}
		input.retainedResources.set(args.key, record);
		ownedKeyedResources.add(record);
		return value;
	}

	return {
		get outputScope() {
			const previous = state;
			if (previous.kind === "active" || previous.kind === "closed-used") {
				return previous.publicScope;
			}
			const scope = input.documentScope.createChild();
			const publicScope: ClientOutputScope = {
				signal: scope.signal,
				addCleanup: scope.addCleanup,
			};
			if (previous.kind === "dormant") {
				state = { kind: "active", scope, publicScope };
			} else {
				state = { kind: "closed-used", publicScope };
				scope.dispose();
			}
			return publicScope;
		},
		get used() {
			return state.kind === "active" || state.kind === "closed-used";
		},
		retainResource: retainKeyedResource,
		retain: () => {
			if (closed) {
				return undefined;
			}
			holds += 1;
			let released = false;
			return () => {
				if (released) {
					return;
				}
				released = true;
				releaseHold();
			};
		},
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
