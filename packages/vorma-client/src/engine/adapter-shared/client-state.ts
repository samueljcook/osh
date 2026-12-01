import type { VormaAdapterHost } from "../adapter-api.js";
import type { ClientState } from "../public-client.js";
import type { HookRuntime } from "./hooks.js";

/*
Components read the client state through `useClientState`. The snapshot keeps
the identity of every part that did not change, so a selection that returns an
unchanged part is the same value as before. A selection that builds a new value
from unchanged parts, such as the result of `getLinkState`, keeps its earlier
identity too, because the comparison below finds it equal.
*/

/** How many levels of nested plain objects and arrays a selection comparison inspects. */
export const COMPARED_DEPTH = 3;

function checkPlainObject(value: object): value is Record<string, unknown> {
	const prototype: unknown = Object.getPrototypeOf(value);
	return prototype === Object.prototype || prototype === null;
}

/** Whether two selections are the same value, or plain objects or arrays with matching contents. */
export function compareSelection(input: {
	readonly previous: unknown;
	readonly next: unknown;
	readonly remainingDepth: number;
}): boolean {
	const { previous, next, remainingDepth } = input;
	if (Object.is(previous, next)) {
		return true;
	}
	if (
		remainingDepth === 0 ||
		typeof previous !== "object" ||
		typeof next !== "object" ||
		previous === null ||
		next === null
	) {
		return false;
	}
	if (Object.getPrototypeOf(previous) !== Object.getPrototypeOf(next)) {
		return false;
	}
	if (Array.isArray(previous)) {
		if (!Array.isArray(next) || previous.length !== next.length) {
			return false;
		}
	} else if (
		Array.isArray(next) ||
		!checkPlainObject(previous) ||
		!checkPlainObject(next)
	) {
		return false;
	}
	const keys = getEnumerableKeys(previous);
	return (
		keys.length === getEnumerableKeys(next).length &&
		keys.every((key) => {
			return (
				Object.prototype.propertyIsEnumerable.call(next, key) &&
				compareSelection({
					previous: Reflect.get(previous, key),
					next: Reflect.get(next, key),
					remainingDepth: remainingDepth - 1,
				})
			);
		})
	);
}

function getEnumerableKeys(value: object): Array<PropertyKey> {
	return Reflect.ownKeys(value).filter((key) =>
		Object.prototype.propertyIsEnumerable.call(value, key),
	);
}

type Selection<Selected> = {
	readonly host: VormaAdapterHost;
	readonly state: ClientState;
	readonly selectFn: (state: ClientState) => Selected;
	readonly selected: Selected;
};

export function createClientStateHook(input: {
	readonly useCallback: HookRuntime["useCallback"];
	readonly useRef: HookRuntime["useRef"];
	readonly useSyncExternalStore: HookRuntime["useSyncExternalStore"];
	readonly useHost: () => VormaAdapterHost;
}) {
	const { useCallback, useRef, useSyncExternalStore, useHost } = input;

	/**
	 * The selected part of the client state. The component renders again only when
	 * the selected value changes.
	 *
	 * It throws in a component that renders before the first page has committed.
	 */
	function useClientState<Selected>(
		selectFn: (state: ClientState) => Selected,
	): Selected {
		const host = useHost();
		const selection = useRef<Selection<Selected> | undefined>(undefined);
		const subscribe = useCallback(
			(onChange: () => void) => host.client.subscribe(() => onChange()),
			[host],
		);
		function getSnapshot(): Selected {
			const state = host.client.getState();
			if (state === undefined) {
				throw new Error(
					"useClientState needs the first page to have committed. Use it in a component that Vorma renders, or after boot has finished.",
				);
			}
			const previous = selection.current;
			if (
				previous !== undefined &&
				previous.host === host &&
				previous.state === state &&
				previous.selectFn === selectFn
			) {
				return previous.selected;
			}
			const next = selectFn(state);
			const selected =
				previous !== undefined &&
				previous.host === host &&
				compareSelection({
					previous: previous.selected,
					next,
					remainingDepth: COMPARED_DEPTH,
				})
					? previous.selected
					: next;
			selection.current = { host, state, selectFn, selected };
			return selected;
		}
		return useSyncExternalStore(subscribe, getSnapshot);
	}

	return useClientState;
}
