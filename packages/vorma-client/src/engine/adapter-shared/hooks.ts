import type { VormaAdapterHost } from "../adapter-api.js";
import type {
	ApiEndpointCallResult,
	MutationApiEndpointCall,
	MutationResult,
	NavTarget,
	PageTarget,
	QueryApiEndpointCall,
	UrlSync,
	UrlSyncOptions,
	ViewPattern,
	VormaClient,
	WatchedQuery,
	WatchedQueryState,
	WatchQueryOptions,
} from "../public-client.js";
import { pickDefinedFields } from "./defined-fields.js";
import {
	createMutationState,
	readMutationResult,
	settleMutation,
	startMutation,
	type MutationState,
} from "./mutation-state.js";

// Queries

type QueryHolder = {
	readonly subscribe: (onChange: () => void) => () => void;
	readonly getSnapshot: () => WatchedQueryState;
	readonly setCall: (call: QueryApiEndpointCall | undefined) => void;
	readonly setOptions: (options: WatchQueryOptions | undefined) => void;
	readonly refetch: () => void;
};

export function createQueryHolder(
	client: VormaClient,
	initialCall: QueryApiEndpointCall | undefined,
	initialOptions?: WatchQueryOptions,
): QueryHolder {
	type Subscription =
		| { readonly kind: "unsubscribed" }
		| { readonly kind: "subscribed"; readonly watcher: WatchedQuery };
	let call = initialCall;
	let watchOptions = initialOptions;
	let subscription: Subscription = { kind: "unsubscribed" };
	let snapshot: WatchedQueryState = {
		result: undefined,
		isFetching: initialCall !== undefined,
	};
	function adopt(state: WatchedQueryState): void {
		if (
			state.result !== snapshot.result ||
			state.isFetching !== snapshot.isFetching
		) {
			snapshot = state;
		}
	}
	return {
		subscribe: (onChange) => {
			const watcher = client.watchQuery(call, watchOptions);
			subscription = { kind: "subscribed", watcher };
			adopt(watcher.getState());
			const stopListening = watcher.subscribe((state) => {
				adopt(state);
				onChange();
			});
			return () => {
				subscription = { kind: "unsubscribed" };
				stopListening();
				watcher.stop();
			};
		},
		getSnapshot: () => snapshot,
		setCall: (next) => {
			call = next;
			if (subscription.kind === "subscribed") {
				subscription.watcher.setCall(next);
			}
		},
		setOptions: (nextOptions) => {
			watchOptions = nextOptions;
			if (subscription.kind === "subscribed") {
				subscription.watcher.setOptions(nextOptions);
			}
		},
		refetch: () => {
			if (subscription.kind === "subscribed") {
				subscription.watcher.refetch();
			}
		},
	};
}

// Mutations

type DistributiveOmit<Value, Key extends PropertyKey> = Value extends unknown
	? Omit<Value, Key>
	: never;

export type UseMutationOptions = DistributiveOmit<
	MutationApiEndpointCall,
	| "kind"
	| "params"
	| "splatValues"
	| "input"
	| "formInput"
	| "signal"
	| "requestOptions"
>;

type MutationApiEndpointPattern = MutationApiEndpointCall["pattern"];

export type MutationCallOf<
	Options extends { method: string; pattern: string },
> = [string] extends [MutationApiEndpointPattern]
	? MutationApiEndpointCall
	: Extract<
			MutationApiEndpointCall,
			{
				readonly method: Options["method"];
				readonly pattern: Options["pattern"];
			}
		>;

type MutateArgs<Options extends { method: string; pattern: string }> =
	DistributiveOmit<
		MutationCallOf<Options>,
		| "kind"
		| "method"
		| "pattern"
		| "supersedeKey"
		| "skipWorkIndicator"
		| "skipAutoRevalidate"
	>;

export type MutateParams<Options extends { method: string; pattern: string }> =
	{} extends MutateArgs<Options>
		? [args?: MutateArgs<Options>]
		: [args: MutateArgs<Options>];

// URL synchronization

export type UseUrlSyncOptions<Pattern extends ViewPattern> =
	PageTarget<Pattern> &
		UrlSyncOptions & {
			/** False stops the synchronization; true when omitted. */
			readonly enabled?: boolean;
		};

export type RuntimeUrlSyncOptions = UrlSyncOptions & {
	readonly enabled?: boolean | undefined;
	readonly pattern?: string | undefined;
	readonly params?: Readonly<Record<string, string>> | undefined;
	readonly splatValues?: ReadonlyArray<string> | undefined;
	readonly input?: unknown;
	readonly hash?: string | undefined;
};

export type HookRuntime = {
	readonly useRef: <T>(initial: T) => { current: T };
	readonly useState: <T>(
		initial: T | (() => T),
	) => [T, (next: T | ((previous: T) => T)) => void];
	readonly useEffect: (
		effect: () => void | (() => void),
		deps?: ReadonlyArray<unknown>,
	) => void;
	readonly useLayoutEffect: (
		effect: () => void | (() => void),
		deps?: ReadonlyArray<unknown>,
	) => void;
	readonly useCallback: <T extends Function>(
		callback: T,
		deps: ReadonlyArray<unknown>,
	) => T;
	readonly useSyncExternalStore: <T>(
		subscribe: (listener: () => void) => () => void,
		getSnapshot: () => T,
	) => T;
	readonly useHost: () => VormaAdapterHost;
};

/** Binds Vorma's instance-first hook behavior to a renderer's subscription and cleanup APIs. */
export function createAdapterHooks(runtime: HookRuntime) {
	const {
		useCallback,
		useEffect,
		useLayoutEffect,
		useRef,
		useState,
		useSyncExternalStore,
		useHost,
	} = runtime;

	function useQuery<const Call extends QueryApiEndpointCall>(
		call: Call | undefined,
		options?: WatchQueryOptions,
	): {
		readonly result: ApiEndpointCallResult<Call> | undefined;
		readonly isFetching: boolean;
		readonly refetch: () => void;
	} {
		const { client } = useHost();
		const [holderEntry, setHolderEntry] = useState(() => {
			return {
				client,
				holder: createQueryHolder(client, call, options),
			};
		});
		let holder = holderEntry.holder;
		if (holderEntry.client !== client) {
			const next = {
				client,
				holder: createQueryHolder(client, call, options),
			};
			setHolderEntry(next);
			holder = next.holder;
		}
		const state = useSyncExternalStore(
			holder.subscribe,
			holder.getSnapshot,
		);
		useEffect(() => {
			holder.setOptions(options);
			holder.setCall(call);
		});
		return {
			result: state.result as ApiEndpointCallResult<Call> | undefined,
			isFetching: state.isFetching,
			refetch: holder.refetch,
		};
	}

	function useMutation<const Options extends UseMutationOptions>(
		options: Options,
	): {
		readonly mutate: (
			...args: MutateParams<Options>
		) => Promise<MutationResult<MutationCallOf<Options>>>;
		readonly result: MutationResult<MutationCallOf<Options>> | undefined;
		readonly isPending: boolean;
	} {
		const { client } = useHost();
		const [state, setState] = useState<MutationState>(createMutationState);
		const latestOptions = useRef(options);
		useLayoutEffect(() => {
			latestOptions.current = options;
		});
		const mutate = useCallback(
			async (
				args?: object,
			): Promise<MutationResult<MutationCallOf<Options>>> => {
				const call = {};
				setState((previous) => startMutation(previous, call));
				const result = (await client.callApiEndpoint({
					...latestOptions.current,
					...args,
					kind: "mutation",
				} as MutationApiEndpointCall)) as MutationResult<
					MutationCallOf<Options>
				>;
				setState((previous) =>
					settleMutation(previous, { call, result }),
				);
				return result;
			},
			[client],
		);
		return {
			mutate: mutate as (
				...args: MutateParams<Options>
			) => Promise<MutationResult<MutationCallOf<Options>>>,
			result: readMutationResult(state) as
				| MutationResult<MutationCallOf<Options>>
				| undefined,
			isPending: state.kind === "active",
		};
	}

	/**
	 * Keeps the browser URL in step with a target while the component is mounted.
	 * Retains one `UrlSync` instance across target changes (without recreating
	 * its scope and debouncer on every keystroke) while recreating it only when
	 * `enabled` transitions or sync options change alongside a new target.
	 */
	function useUrlSync<const Pattern extends ViewPattern>(
		options: UseUrlSyncOptions<Pattern>,
	): void {
		const { client } = useHost();
		const {
			enabled,
			debounceMillis,
			replace,
			scrollToTop,
			scrollToHash,
			skipWorkIndicator,
			...target
		} = options as RuntimeUrlSyncOptions;
		const resolved = client.toHref(target as NavTarget);
		const targetIdentity =
			resolved.kind === "href"
				? `href\0${resolved.href}`
				: `invalid\0${resolved.msg}`;
		const optionsKey = JSON.stringify([
			debounceMillis,
			replace,
			scrollToTop,
			scrollToHash,
			skipWorkIndicator,
		]);
		const latest = useRef({
			target,
			syncOptions: pickDefinedFields({
				debounceMillis,
				replace,
				scrollToTop,
				scrollToHash,
				skipWorkIndicator,
			}),
			optionsKey,
		});
		useLayoutEffect(() => {
			latest.current = {
				target,
				syncOptions: pickDefinedFields({
					debounceMillis,
					replace,
					scrollToTop,
					scrollToHash,
					skipWorkIndicator,
				}),
				optionsKey,
			};
		});
		const activeSync = useRef<
			{ readonly sync: UrlSync; readonly optionsKey: string } | undefined
		>(undefined);
		useEffect(() => {
			if (enabled === false) {
				activeSync.current?.sync.stop();
				activeSync.current = undefined;
				return;
			}
			const existing = activeSync.current;
			if (existing === undefined) {
				const sync = client.createUrlSync(latest.current.syncOptions);
				activeSync.current = {
					sync,
					optionsKey: latest.current.optionsKey,
				};
			}
			return () => {
				activeSync.current?.sync.stop();
				activeSync.current = undefined;
			};
		}, [client, enabled]);
		useEffect(() => {
			if (enabled === false) {
				return;
			}
			let next = activeSync.current;
			if (
				next === undefined ||
				next.optionsKey !== latest.current.optionsKey
			) {
				next?.sync.stop();
				const sync = client.createUrlSync(latest.current.syncOptions);
				next = {
					sync,
					optionsKey: latest.current.optionsKey,
				};
				activeSync.current = next;
			}
			next.sync.setTarget(latest.current.target as PageTarget);
		}, [client, enabled, targetIdentity]);
	}

	return { useQuery, useMutation, useUrlSync };
}
