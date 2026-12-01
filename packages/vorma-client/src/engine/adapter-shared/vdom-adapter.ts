import type * as Clock from "effect/Clock";
import type { NavTarget, ViewPattern } from "../../protocol/generated-types.js";
import type {
	CoreOptions,
	PageError,
	VormaClient,
} from "../../protocol/results.js";
import {
	createClientWithAdapter,
	toBrowserPageError,
	type Frame,
	type FrameError,
	type RouteEntry,
	type VormaAdapterHost,
} from "../adapter-api.js";
import { createClientStateHook } from "./client-state.js";
import { pickDefinedFields } from "./defined-fields.js";
import { createAdapterHooks, type HookRuntime } from "./hooks.js";
import {
	computeLinkStateAttrs,
	createLinkInteraction,
	selectLinkSelection,
	type LinkBehavior,
	type LinkBehaviorProps,
	type LinkClickFacts,
	type LinkPointerDownFacts,
} from "./link.js";
import { selectErrorComponents } from "./outlet.js";

/*
Shared VDOM adapter factory backing both `@vorma/client/react` and
`@vorma/client/preact`. Both adapters share the exact same instance-first
context, single-boundary outlet chain (without thrown attributed-error ladders
or mandatory `flushSync`), single-pass `<Link>`, and hooks.
*/

export type VdomErrorComponent = (props: {
	readonly error: PageError;
}) => unknown;

export type VdomContext<Value> = {
	readonly Provider: unknown;
	readonly _valueType?: Value;
};

export type VdomComponentInstance<Props, State> = {
	readonly props: Props;
	state: State;
	render(): unknown;
};

export type VdomComponentConstructor = new <Props, State>(
	props: Props,
) => VdomComponentInstance<Props, State>;

export type VdomRuntime = {
	readonly adapterName: string;
	readonly createElement: (
		type: unknown,
		props: Record<string, unknown> | null,
		...children: ReadonlyArray<unknown>
	) => unknown;
	readonly Component: VdomComponentConstructor;
	readonly createContext: <Value>(defaultValue: Value) => VdomContext<Value>;
	readonly useContext: <Value>(context: VdomContext<Value>) => Value;
	readonly useState: HookRuntime["useState"];
	readonly useEffect: HookRuntime["useEffect"];
	readonly useLayoutEffect: HookRuntime["useLayoutEffect"];
	readonly useRef: HookRuntime["useRef"];
	readonly useMemo: <Value>(
		factory: () => Value,
		deps: ReadonlyArray<unknown>,
	) => Value;
	readonly useCallback: HookRuntime["useCallback"];
	readonly useSyncExternalStore: HookRuntime["useSyncExternalStore"];
};

export type VdomAdapterCtx = {
	readonly host: VormaAdapterHost;
	readonly defaultErrorComponent: VdomErrorComponent;
	readonly defaultLinkProps: Readonly<Record<string, unknown>> | undefined;
};

export type VdomClientOptions = CoreOptions & {
	readonly renderFn: (args: {
		readonly RootOutlet: () => unknown;
		readonly rootElement: HTMLElement;
	}) => () => void;
	readonly defaultErrorComponent: VdomErrorComponent;
	readonly defaultLinkProps?: Readonly<Record<string, unknown>>;
	readonly clock?: Clock.Clock;
};

type RuntimeLinkProps = LinkBehaviorProps &
	Readonly<Record<string, unknown>> & {
		readonly href?: string | undefined;
		readonly pattern?: string | undefined;
		readonly params?: Readonly<Record<string, string>> | undefined;
		readonly splatValues?: ReadonlyArray<string> | undefined;
		readonly input?: unknown;
		readonly hash?: string | undefined;
		readonly children?: unknown;
		readonly "aria-current"?: unknown;
		readonly onClick?: (event: LinkClickFacts) => void;
		readonly onPointerDown?: (event: LinkPointerDownFacts) => void;
		readonly onKeyDown?: (event: unknown) => void;
		readonly onDragStart?: (event: unknown) => void;
		readonly onPointerEnter?: (event: unknown) => void;
		readonly onPointerLeave?: (event: unknown) => void;
		readonly onFocus?: (event: unknown) => void;
		readonly onBlur?: (event: unknown) => void;
		readonly onTouchStart?: (event: unknown) => void;
		readonly onPointerCancel?: (event: unknown) => void;
		readonly onTouchCancel?: (event: unknown) => void;
	};

type BoundaryCaughtState =
	| { readonly kind: "clear" }
	| { readonly kind: "caught"; readonly cause: unknown };

type FallbackBoundaryProps = {
	readonly host: VormaAdapterHost;
	readonly positionIndex: number;
	readonly pattern: string | undefined;
	readonly revision: number;
	readonly fallbackErrorComponent: VdomErrorComponent;
	readonly children: unknown;
};

type PositionBoundaryProps = {
	readonly host: VormaAdapterHost;
	readonly positionIndex: number;
	readonly pattern: string | undefined;
	readonly revision: number;
	readonly frameFailure: FrameError | undefined;
	readonly errorComponent: VdomErrorComponent;
	readonly fallbackErrorComponent: VdomErrorComponent | undefined;
	readonly children: unknown;
};

type BoundaryState = {
	readonly revision: number;
	readonly caught: BoundaryCaughtState;
};

export function createVdomAdapter(vdom: VdomRuntime) {
	const {
		adapterName,
		createElement,
		Component,
		createContext,
		useContext,
		useState,
		useEffect,
		useLayoutEffect,
		useRef,
		useMemo,
		useCallback,
		useSyncExternalStore,
	} = vdom;

	const AdapterContext = createContext<VdomAdapterCtx | null>(null);
	const AdapterProvider = AdapterContext.Provider;

	function useAdapterCtx(): VdomAdapterCtx {
		const ctx = useContext(AdapterContext);
		if (ctx === null) {
			throw new Error(
				`A Vorma ${adapterName} component renders only inside the tree that createVormaClient mounts.`,
			);
		}
		return ctx;
	}

	function useHost(): VormaAdapterHost {
		return useAdapterCtx().host;
	}

	function useVormaClient(): VormaClient {
		return useAdapterCtx().host.client;
	}

	function useRenderFrame(host: VormaAdapterHost): Frame | undefined {
		const subscribe = useCallback(
			(onChange: () => void) => host.subscribeToFrame(() => onChange()),
			[host],
		);
		return useSyncExternalStore(subscribe, host.getFrame);
	}

	/**
	 * Catches a render error thrown by a view's custom `childErrorComponent` and
	 * falls back to `defaultErrorComponent` at the same position without
	 * double-mounting or throwing attributed wrapper errors.
	 */
	class FallbackBoundary extends Component<
		FallbackBoundaryProps,
		BoundaryState
	> {
		override state: BoundaryState = {
			revision: this.props.revision,
			caught: { kind: "clear" },
		};

		private cachedError:
			| {
					readonly cause: unknown;
					readonly pattern: string | undefined;
					readonly error: PageError;
			  }
			| undefined;

		static getDerivedStateFromProps(
			props: FallbackBoundaryProps,
			state: BoundaryState,
		): BoundaryState | null {
			return props.revision === state.revision
				? null
				: { revision: props.revision, caught: { kind: "clear" } };
		}

		static getDerivedStateFromError(
			cause: unknown,
		): Pick<BoundaryState, "caught"> {
			return { caught: { kind: "caught", cause } };
		}

		componentDidCatch(cause: unknown): void {
			this.props.host.reportRenderFailure({
				revision: this.props.revision,
				positionIndex: this.props.positionIndex,
				pattern: this.props.pattern,
				cause,
			});
		}

		private readRenderError(cause: unknown): PageError {
			if (
				this.cachedError !== undefined &&
				Object.is(this.cachedError.cause, cause) &&
				this.cachedError.pattern === this.props.pattern
			) {
				return this.cachedError.error;
			}
			const error = toBrowserPageError({
				kind: "render-failure",
				pattern: this.props.pattern,
				cause,
			});
			this.cachedError = {
				cause,
				pattern: this.props.pattern,
				error,
			};
			return error;
		}

		override render(): unknown {
			if (this.state.caught.kind === "caught") {
				return createElement(this.props.fallbackErrorComponent, {
					error: this.readRenderError(this.state.caught.cause),
				});
			}
			return this.props.children;
		}
	}

	/**
	 * Single per-position error boundary. Keeps the rendered error component
	 * mounted across `reportRenderFailure`'s frame update for the same revision.
	 */
	class PositionBoundary extends Component<
		PositionBoundaryProps,
		BoundaryState
	> {
		override state: BoundaryState = {
			revision: this.props.revision,
			caught: { kind: "clear" },
		};

		private cachedError:
			| {
					readonly cause: unknown;
					readonly pattern: string | undefined;
					readonly error: PageError;
			  }
			| undefined;

		static getDerivedStateFromProps(
			props: PositionBoundaryProps,
			state: BoundaryState,
		): BoundaryState | null {
			return props.revision === state.revision
				? null
				: { revision: props.revision, caught: { kind: "clear" } };
		}

		static getDerivedStateFromError(
			cause: unknown,
		): Pick<BoundaryState, "caught"> {
			return { caught: { kind: "caught", cause } };
		}

		componentDidCatch(cause: unknown): void {
			this.props.host.reportRenderFailure({
				revision: this.props.revision,
				positionIndex: this.props.positionIndex,
				pattern: this.props.pattern,
				cause,
			});
		}

		private readRenderError(cause: unknown): PageError {
			if (
				this.cachedError !== undefined &&
				Object.is(this.cachedError.cause, cause) &&
				this.cachedError.pattern === this.props.pattern
			) {
				return this.cachedError.error;
			}
			const error = toBrowserPageError({
				kind: "render-failure",
				pattern: this.props.pattern,
				cause,
			});
			this.cachedError = {
				cause,
				pattern: this.props.pattern,
				error,
			};
			return error;
		}

		override render(): unknown {
			const activeError =
				this.state.caught.kind === "caught"
					? this.readRenderError(this.state.caught.cause)
					: this.props.frameFailure?.error;
			if (activeError !== undefined) {
				const errorNode = createElement(this.props.errorComponent, {
					error: activeError,
				});
				if (this.props.fallbackErrorComponent !== undefined) {
					return createElement(
						FallbackBoundary,
						{
							host: this.props.host,
							positionIndex: this.props.positionIndex,
							pattern: this.props.pattern,
							revision: this.props.revision,
							fallbackErrorComponent:
								this.props.fallbackErrorComponent,
						},
						errorNode,
					);
				}
				return errorNode;
			}
			return this.props.children;
		}
	}

	function PassThroughComponent(props: {
		readonly Outlet: () => unknown;
	}): unknown {
		return createElement(props.Outlet, null);
	}

	function MatchedView(props: {
		readonly entry: RouteEntry;
		readonly view: NonNullable<RouteEntry["view"]>;
		readonly Outlet: () => unknown;
	}): unknown {
		const { entry, Outlet } = props;
		const ViewComponent = props.view.component ?? PassThroughComponent;
		return useMemo(() => {
			return createElement(ViewComponent, {
				pattern: entry.pattern,
				params: entry.params,
				splatValues: entry.splatValues,
				input: entry.input,
				serverOutput: entry.serverOutput,
				clientOutput: entry.clientOutput,
				Outlet,
			});
		}, [ViewComponent, entry, Outlet]);
	}

	function EntryAtPosition(props: {
		readonly positionIndex: number;
	}): unknown {
		const { host } = useAdapterCtx();
		const frame = useRenderFrame(host);
		const positionIndex = props.positionIndex;
		const entry = frame?.entries[positionIndex];
		const Outlet = useMemo(() => {
			return function Outlet(): unknown {
				return createElement(ViewOutlet, {
					positionIndex: positionIndex + 1,
				});
			};
		}, [positionIndex]);
		if (frame === undefined || entry === undefined) {
			return null;
		}
		if (entry.view === undefined) {
			return createElement(ViewOutlet, {
				positionIndex: positionIndex + 1,
			});
		}
		return createElement(MatchedView, {
			key: entry.pattern,
			entry,
			view: entry.view,
			Outlet,
		});
	}

	function ViewOutlet(props: { readonly positionIndex: number }): unknown {
		const { host, defaultErrorComponent } = useAdapterCtx();
		const frame = useRenderFrame(host);
		const revision = frame?.revision;
		useLayoutEffect(() => {
			if (props.positionIndex === 0 && revision !== undefined) {
				host.markFrameCommitted(revision);
			}
		}, [host, props.positionIndex, revision]);
		if (frame === undefined) {
			return null;
		}
		const { positionErrorComponent, fallbackErrorComponent } =
			selectErrorComponents({
				frame,
				defaultErrorComponent,
				positionIndex: props.positionIndex,
			});
		const failure =
			frame.error !== undefined &&
			frame.error.positionIndex === props.positionIndex
				? frame.error
				: undefined;
		return createElement(
			PositionBoundary,
			{
				host,
				positionIndex: props.positionIndex,
				pattern: frame.entries[props.positionIndex]?.pattern,
				revision: frame.revision,
				frameFailure: failure,
				errorComponent: positionErrorComponent,
				fallbackErrorComponent,
			},
			createElement(EntryAtPosition, {
				positionIndex: props.positionIndex,
			}),
		);
	}

	const useClientState = createClientStateHook({
		useCallback,
		useRef,
		useSyncExternalStore,
		useHost,
	});

	const adapterHooks = createAdapterHooks({
		useRef,
		useState,
		useEffect,
		useLayoutEffect,
		useCallback,
		useSyncExternalStore,
		useHost,
	});

	function Link(props: Readonly<Record<string, unknown>>): unknown {
		const { host, defaultLinkProps } = useAdapterCtx();
		const {
			href: targetHref,
			pattern,
			params,
			splatValues,
			input,
			hash,
			prefetch,
			prefetchDelayMillis,
			navigateOnPointerDown,
			linkStateRules,
			replace,
			scrollToTop,
			scrollToHash,
			historyState,
			skipWorkIndicator,
			forceServerPreparation,
			children,
			...anchorProps
		} = { ...defaultLinkProps, ...props } as RuntimeLinkProps;
		const resolved = host.client.toHref({
			href: targetHref,
			pattern,
			params,
			splatValues,
			input,
			hash,
		} as NavTarget);
		const href = resolved.kind === "href" ? resolved.href : undefined;
		const invalidMsg =
			resolved.kind === "invalid-target" ? resolved.msg : undefined;
		useEffect(() => {
			if (invalidMsg !== undefined) {
				host.reportLinkFailure(new Error(invalidMsg));
			}
		}, [host, invalidMsg]);
		const selection = useClientState(selectLinkSelection);
		const behavior: LinkBehavior = {
			href,
			prefetch,
			prefetchDelayMillis,
			navigateOnPointerDown,
			navOptions: pickDefinedFields({
				replace,
				scrollToTop,
				scrollToHash,
				historyState,
				skipWorkIndicator,
				forceServerPreparation,
			}),
		};
		const latestBehavior = useRef(behavior);
		useLayoutEffect(() => {
			latestBehavior.current = behavior;
		});
		const [interaction] = useState(() => {
			return createLinkInteraction({
				host,
				readBehaviorFn: () => latestBehavior.current,
			});
		});
		useEffect(() => () => interaction.reset(), [interaction]);
		const linkAttrs: Record<string, unknown> = {
			...anchorProps,
			...pickDefinedFields({ href }),
		};
		if (selection.bootFailed) {
			return createElement("a", linkAttrs, children);
		}
		const stateAttrs = computeLinkStateAttrs({
			href,
			targetPattern: pattern,
			selection,
			rules: linkStateRules,
			ariaCurrent: anchorProps["aria-current"],
		});
		return createElement(
			"a",
			{
				...linkAttrs,
				...stateAttrs,
				onClick: (event: LinkClickFacts) => {
					interaction.handleClick({
						event,
						callApplicationHandlerFn: () =>
							anchorProps.onClick?.(event),
					});
				},
				onPointerDown: (event: LinkPointerDownFacts) => {
					interaction.handlePointerDown({
						event,
						callApplicationHandlerFn: () =>
							anchorProps.onPointerDown?.(event),
					});
				},
				onKeyDown: (event: unknown) => {
					interaction.endPointerActivation();
					anchorProps.onKeyDown?.(event);
				},
				onDragStart: (event: unknown) => {
					interaction.endPointerActivation();
					anchorProps.onDragStart?.(event);
				},
				onPointerEnter: (event: unknown) => {
					interaction.startIntent("pointer");
					anchorProps.onPointerEnter?.(event);
				},
				onPointerLeave: (event: unknown) => {
					interaction.endIntent("pointer");
					anchorProps.onPointerLeave?.(event);
				},
				onFocus: (event: unknown) => {
					interaction.startIntent("focus");
					anchorProps.onFocus?.(event);
				},
				onBlur: (event: unknown) => {
					interaction.endIntent("focus");
					anchorProps.onBlur?.(event);
				},
				onTouchStart: (event: unknown) => {
					interaction.startIntent("touch");
					anchorProps.onTouchStart?.(event);
				},
				onPointerCancel: (event: unknown) => {
					interaction.cancelPointer();
					anchorProps.onPointerCancel?.(event);
				},
				onTouchCancel: (event: unknown) => {
					interaction.cancelPointer();
					anchorProps.onTouchCancel?.(event);
				},
			},
			children,
		);
	}

	function createVormaClient(options: VdomClientOptions): VormaClient {
		const {
			renderFn,
			defaultErrorComponent,
			defaultLinkProps,
			clock,
			...coreOptions
		} = options;
		return createClientWithAdapter({
			options: coreOptions,
			...(clock === undefined ? {} : { clock }),
			adapter: {
				mountRoot: ({ rootElement, host }) => {
					const ctx: VdomAdapterCtx = {
						host,
						defaultErrorComponent,
						defaultLinkProps,
					};
					function RootOutlet(): unknown {
						return createElement(
							AdapterProvider,
							{ value: ctx },
							createElement(ViewOutlet, { positionIndex: 0 }),
						);
					}
					return renderFn({ RootOutlet, rootElement });
				},
				commitNotification: "async",
			},
		});
	}

	return {
		AdapterProvider,
		ViewOutlet,
		Link,
		createVormaClient,
		useClientState,
		useVormaClient,
		useQuery: adapterHooks.useQuery,
		useMutation: adapterHooks.useMutation,
		useUrlSync: adapterHooks.useUrlSync,
	};
}

export type { ViewPattern };
