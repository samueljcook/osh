import * as Cause from "effect/Cause";
import * as Clock from "effect/Clock";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Atom from "effect/reactivity/Atom";
import * as AtomRegistry from "effect/reactivity/AtomRegistry";
import type * as Scope from "effect/Scope";
import {
	applicationContextsAtom,
	coreCommittedFrameAtom,
	linkSnapshotAtomFamily,
	makeLinkAtomKey,
} from "./atoms.ts";
import type { LinkAtomKey, LinkAtomSnapshot } from "./atoms.ts";
import { createClientCtx, createManagedClientFromCtx } from "./client.ts";
import {
	awaitFrameCommit as awaitRenderedFrameCommit,
	confirmFrameCommit as confirmRenderedFrameCommit,
} from "./commit.ts";
import { VormaClient, VormaInternalCtx } from "./coordinator.ts";
import type {
	Frame as CoreFrame,
	FrameError,
	RouteEntry as CoreRouteEntry,
} from "./core-state.ts";
import type {
	ClientCtx,
	FrameCommitAck,
	MountRootTeardown,
	RendererBinding,
} from "./ctx.ts";
import { ClientBootError } from "./errors.ts";
import { reportFailure, reportUnhandledNavError } from "./events.ts";
import type { NavigationHost } from "./host.ts";
import { createLinkIntent as createInternalLinkIntent } from "./link-intent.ts";
import type { LinkIntent } from "./link-intent.ts";
import { toBrowserPageError } from "./page-error.ts";
import { getCoreState, updateState } from "./state.ts";
import { checkNavigableHref, resolveTargetHref } from "./targets.ts";
import type {
	CoreOptions,
	VormaClientDefinition,
	VormaClientService,
} from "./types.ts";
import { brandRendererNeutralView } from "./views.ts";
import type { RendererNeutralViewDef, RetainResourceFn } from "./views.ts";

export type {
	FrameCommitAck,
	MountRootTeardown,
	RendererBinding,
} from "./ctx.ts";
export type { FrameError };
export { reportUnhandledNavError, toBrowserPageError };
export type { LinkIntent };
export {
	linkSnapshotAtomFamily,
	makeLinkAtomKey,
	type LinkAtomKey,
	type LinkAtomSnapshot,
};

/** One matched route position projected for renderer adapters. */
export type RouteEntry = {
	/** Route pattern of this matched position. */
	readonly pattern: string;
	/** Decoded dynamic path parameters for this position. */
	readonly params: Readonly<Record<string, string>>;
	/** Decoded trailing splat segments for this position, or an empty array. */
	readonly splatValues: ReadonlyArray<string>;
	/** The search input that the server parsed for this position, or undefined when the position declares none. */
	readonly input: unknown;
	/** The view's client definition, or undefined for a view without one. */
	readonly view: RendererNeutralViewDef | undefined;
	/** Output returned by this position's server loader, or `undefined` when absent. */
	readonly serverOutput: unknown;
	/** Undefined when the view has no client loader or its loader failed or did not run. */
	readonly clientOutput: unknown;
	/** Route-scoped Effect `Scope` owned by this mounted layer; closes after unmount. */
	readonly scope: Scope.Scope;
	/** Ref-counted keyed resource helper shared between `clientLoader` and this mounted layer. */
	readonly retainResource: RetainResourceFn;
};

/** Committed page snapshot projected for renderer adapters. */
export type Frame = {
	/** Advances with each frame so a late render failure can be matched to the frame that failed. */
	readonly revision: number;
	/** Full committed destination URL of this frame. */
	readonly href: string;
	/** Ordered matched route entries from outermost layout to innermost leaf. */
	readonly entries: ReadonlyArray<RouteEntry>;
	/** First position error on this frame, or `undefined` when every position succeeded. */
	readonly error: FrameError | undefined;
};

const projectedEntries = new WeakMap<CoreRouteEntry, RouteEntry>();
const projectedFrames = new WeakMap<CoreFrame, Frame>();

function projectAdapterEntry(entry: CoreRouteEntry): RouteEntry {
	const cached = projectedEntries.get(entry);
	if (cached !== undefined) {
		return cached;
	}
	const { match } = entry;
	const projected: RouteEntry = {
		pattern: match.pattern,
		params: match.params,
		splatValues: match.splatValues,
		input: match.input,
		view: entry.view,
		serverOutput: match.serverOutput,
		clientOutput: match.clientOutput,
		scope: entry.layerResources.scope,
		retainResource: entry.layerResources.retainResource,
	};
	projectedEntries.set(entry, projected);
	return projected;
}

export function projectAdapterFrame(
	frame: CoreFrame | undefined,
): Frame | undefined {
	if (frame === undefined) {
		return undefined;
	}
	const cached = projectedFrames.get(frame);
	if (cached !== undefined) {
		return cached;
	}
	const projected: Frame = {
		revision: frame.revision,
		href: frame.href,
		entries: frame.entries.map(projectAdapterEntry),
		error: frame.error,
	};
	projectedFrames.set(frame, projected);
	return projected;
}

/** Committed frame atom already projected to the public renderer-adapter `Frame` snapshot. */
export const committedFrameAtom: Atom.Atom<Frame | undefined> = Atom.readable(
	(get) => projectAdapterFrame(get(coreCommittedFrameAtom)),
);

/**
 * A position's error components: the component that renders a failure at the
 * position, and the default component that renders a failure of that
 * component, which is undefined when the position's component is the default
 * component itself.
 */
export function selectErrorComponents<ErrorComponent>(input: {
	readonly frame: Frame;
	readonly defaultErrorComponent: ErrorComponent;
	readonly positionIndex: number;
}): {
	readonly positionErrorComponent: ErrorComponent;
	readonly fallbackErrorComponent: ErrorComponent | undefined;
} {
	const parent = input.frame.entries[input.positionIndex - 1];
	const childErrorComponent = parent?.view?.childErrorComponent as
		| ErrorComponent
		| undefined;
	return childErrorComponent === undefined ||
		childErrorComponent === input.defaultErrorComponent
		? {
				positionErrorComponent: input.defaultErrorComponent,
				fallbackErrorComponent: undefined,
			}
		: {
				positionErrorComponent: childErrorComponent,
				fallbackErrorComponent: input.defaultErrorComponent,
			};
}

export { checkNavigableHref, resolveTargetHref };
export { brandRendererNeutralView };

/** Bridge passed by `@vorma/client` to a renderer adapter. */
export type VormaAdapterHost = {
	/** The Vorma client service owned by this adapter host. */
	readonly client: VormaClientService;
	/** The scoped `AtomRegistry` owned by this adapter host. */
	readonly registry: AtomRegistry.AtomRegistry;
	/** Assembled Effect services for this mounted client (`VormaClient | AtomRegistry | Services`). */
	readonly getServices: () => Context.Context<
		VormaClient | AtomRegistry.AtomRegistry
	>;
	/** Returns the active host base URL used to resolve relative link hrefs. */
	readonly getBaseHref: () => string;
	/** Returns the latest projected committed `Frame`, or `undefined` before first commit. */
	readonly getFrame: () => Frame | undefined;
	/** Subscribes to projected committed `Frame` updates and returns an unsubscribe function. */
	readonly subscribeToFrame: (
		listener: (frame: Frame | undefined) => void,
	) => () => void;
	/**
	 * Signals that the renderer has committed `revision` to the screen and
	 * unmounted departing views. Settles pending commit acknowledgments up to
	 * `revision` (releasing departing output scopes) and applies scroll and
	 * focus for `revision`.
	 */
	readonly confirmFrameCommit: (revision: number) => void;
	/**
	 * Returns an Effect that completes once `confirmFrameCommit` has been
	 * called for `revision` (or a newer revision). Asynchronous adapters return
	 * this from `RendererAdapter.awaitCommit`.
	 */
	readonly awaitFrameCommit: (revision: number) => Effect.Effect<void>;
	/** Reports an uncaught render failure at `positionIndex` for `revision` into client error state. */
	readonly reportRenderFailure: (input: {
		readonly revision: number;
		readonly positionIndex: number;
		readonly pattern: string | undefined;
		readonly cause: unknown;
	}) => void;
	/** Reports a link target resolution or interaction failure through client failure events. */
	readonly reportLinkFailure: (cause: unknown) => void;
	/** Creates a per-link prefetch intent controller bound to this client instance. */
	readonly createLinkIntent: (input: {
		readonly getHref: () => string | undefined;
	}) => LinkIntent;
};

/** Platform-neutral renderer adapter contract for React, Effect UI, native, and custom renderers. */
export type RendererAdapter<MountTarget = unknown> = {
	/**
	 * Mounts the adapter's root view onto `target` using `host` and returns a
	 * teardown function that may complete synchronously or asynchronously
	 * (`void | Promise<void> | Effect.Effect<void>`).
	 */
	readonly mountRoot: (input: {
		readonly target: MountTarget;
		readonly host: VormaAdapterHost;
	}) => MountRootTeardown;
	/**
	 * Optional commit confirmation hook called right after `committedFrameAtom`
	 * updates to `frame`. Return `void` (or omit) for synchronous confirmation,
	 * or return a `Promise<void>` / `Effect.Effect<void>` (for example,
	 * `host.awaitFrameCommit(frame.revision)`) to hold departing output scopes
	 * open until departing views finish unmounting.
	 */
	readonly awaitCommit?: (input: {
		readonly frame: Frame;
		readonly host: VormaAdapterHost;
	}) => FrameCommitAck;
};

function reportRenderFailureOnCtx(
	ctx: ClientCtx,
	input: {
		readonly revision: number;
		readonly positionIndex: number;
		readonly pattern: string | undefined;
		readonly cause: unknown;
	},
): void {
	reportFailure(ctx, "render", input.cause);
	updateState(ctx, (state) => {
		const frame = state.frame;
		if (
			frame === undefined ||
			frame.revision !== input.revision ||
			(frame.error !== undefined &&
				frame.error.positionIndex <= input.positionIndex)
		) {
			return state;
		}
		return {
			...state,
			frame: {
				...frame,
				error: {
					positionIndex: input.positionIndex,
					pattern: input.pattern,
					error: toBrowserPageError({
						kind: "render-failure",
						pattern: input.pattern,
						cause: input.cause,
					}),
				},
			},
		};
	});
}

/** Creates a `VormaAdapterHost` bound directly to `ctx` and `client`. */
export function createAdapterHost(
	ctx: ClientCtx,
	client: VormaClientService,
	getServices: () => Context.Context<VormaClient | AtomRegistry.AtomRegistry>,
): VormaAdapterHost {
	return {
		client,
		registry: ctx.registry,
		getServices,
		getBaseHref: () => ctx.host.getCurrentHref(),
		getFrame: () => ctx.registry.get(committedFrameAtom),
		subscribeToFrame: (listener) => {
			return ctx.registry.subscribe(committedFrameAtom, listener);
		},
		confirmFrameCommit: (revision) =>
			confirmRenderedFrameCommit(ctx, revision),
		awaitFrameCommit: (revision) => awaitRenderedFrameCommit(ctx, revision),
		reportRenderFailure: (input) => reportRenderFailureOnCtx(ctx, input),
		reportLinkFailure: (cause) => reportFailure(ctx, "link", cause),
		createLinkIntent: ({ getHref }) =>
			createInternalLinkIntent({ ctx, getHref }),
	};
}

/** Options passed to `createClientDefinitionWithAdapter` by a renderer adapter. */
export type AdapterDefinitionOptions<
	Services = never,
	ServicesError = never,
	MountTarget = unknown,
> = {
	/** Core client options supplied by the application (including `host`). */
	readonly options: CoreOptions<Services, ServicesError, MountTarget> & {
		readonly host: NavigationHost<MountTarget>;
	};
	/** Renderer adapter implementation bound to this client definition. */
	readonly adapter: RendererAdapter<MountTarget>;
	/** Optional task scheduler for `AtomRegistry.make` (e.g., `@effect/atom-react`'s `scheduleTask`). */
	readonly scheduleTask?: ((f: () => void) => () => void) | undefined;
};

/**
 * Creates an inert `VormaClientDefinition` (`{ layer, boot }`) bound to a
 * renderer adapter and `NavigationHost`. Acquiring `layer` or `boot` inside an
 * Effect `Scope` builds `options.services` sharing `Atom.runtime.memoMap`,
 * boots the client, mounts the renderer, forks `options.browserProgram`, and
 * tears everything down in strict reverse order (awaiting async unmount
 * teardown) when the `Scope` closes.
 */
export function createClientDefinitionWithAdapter<
	Services = never,
	ServicesError = never,
	MountTarget = unknown,
>(
	input: AdapterDefinitionOptions<Services, ServicesError, MountTarget>,
): VormaClientDefinition<Services, ServicesError> {
	const acquireContext: Effect.Effect<
		Context.Context<VormaClient | AtomRegistry.AtomRegistry | Services>,
		ClientBootError | ServicesError,
		Scope.Scope
	> = Effect.gen(function* () {
		const navigationHost = input.options.host;
		if (navigationHost === undefined) {
			return yield* Effect.fail(
				new ClientBootError({
					msg: "A NavigationHost is required to boot a Vorma client.",
					cause: new Error(
						"Missing NavigationHost in CoreOptions.host.",
					),
				}),
			);
		}
		const outerScope = yield* Effect.scope;
		const ambientContext = yield* Effect.context<never>();
		const clock =
			input.options.clock ?? Context.get(ambientContext, Clock.Clock);
		const registry = AtomRegistry.make(
			input.scheduleTask === undefined
				? {}
				: { scheduleTask: input.scheduleTask },
		);

		let ctx: ClientCtx | undefined;

		// Registered first so LIFO finalization disposes the AtomRegistry LAST,
		// after the renderer unmounts, output scopes close, and app services finish.
		// Only a rendered `boot-failed` screen retains the registry so the error
		// boundary remains mounted; interruptions, defects, and normal closes dispose it.
		yield* Effect.addFinalizer(() => {
			return Effect.sync(() => {
				if (
					ctx !== undefined &&
					getCoreState(ctx).lifecycle === "boot-failed"
				) {
					return;
				}
				registry.set(applicationContextsAtom, Option.none());
				registry.dispose();
			});
		});

		let host: VormaAdapterHost | undefined;
		let effectiveServices: Context.Context<never> = ambientContext;

		const awaitCommitFn = input.adapter.awaitCommit;
		const renderer: RendererBinding<MountTarget> = {
			mountRoot: (target) => {
				if (host === undefined) {
					throw new Error(
						"Adapter host was not initialized before mount.",
					);
				}
				return input.adapter.mountRoot({ target, host });
			},
			...(awaitCommitFn === undefined
				? {}
				: {
						awaitCommit: (coreFrame) => {
							if (host === undefined) {
								throw new Error(
									"Adapter host was not initialized before commit.",
								);
							}
							const projected = projectAdapterFrame(coreFrame)!;
							return awaitCommitFn({ frame: projected, host });
						},
					}),
		};

		ctx = createClientCtx({
			host: navigationHost,
			registry,
			getServices: () => effectiveServices,
			options: input.options,
			renderer,
			clock,
		});
		const activeCtx = ctx;
		const managed = createManagedClientFromCtx(activeCtx);

		const coreServices = Context.add(
			Context.add(
				Context.add(
					Context.add(ambientContext, VormaClient, managed.client),
					VormaInternalCtx,
					activeCtx,
				),
				AtomRegistry.AtomRegistry,
				registry,
			),
			Clock.Clock,
			clock,
		);
		effectiveServices = coreServices;

		const appServicesContext: Context.Context<Services> =
			input.options.services === undefined
				? (Context.empty() as Context.Context<Services>)
				: yield* Layer.buildWithMemoMap(
						input.options.services,
						registry.get(Atom.runtime.memoMap),
						outerScope,
					).pipe(
						Effect.provide(coreServices),
						Effect.onExit((exit) => {
							return exit._tag === "Failure"
								? managed.disposeEffect()
								: Effect.void;
						}),
					);

		effectiveServices = Context.merge(
			ambientContext,
			appServicesContext as Context.Context<never>,
		);
		effectiveServices = Context.add(
			effectiveServices,
			VormaClient,
			managed.client,
		);
		effectiveServices = Context.add(
			effectiveServices,
			VormaInternalCtx,
			activeCtx,
		);
		effectiveServices = Context.add(
			effectiveServices,
			AtomRegistry.AtomRegistry,
			registry,
		);
		effectiveServices = Context.add(effectiveServices, Clock.Clock, clock);

		host = createAdapterHost(activeCtx, managed.client, () => {
			return effectiveServices as Context.Context<
				VormaClient | AtomRegistry.AtomRegistry
			>;
		});
		registry.set(applicationContextsAtom, Option.some(effectiveServices));

		// Registered after `options.services` so LIFO finalization unmounts the
		// renderer (awaiting async unmount teardown) and closes clientLoader
		// output scopes BEFORE app services close.
		yield* Effect.addFinalizer(() => {
			return Effect.suspend(() => {
				if (getCoreState(activeCtx).lifecycle === "boot-failed") {
					// Preserve the rendered boot failure screen; `bootClient` already
					// closed client resources with `{ unmount: false }`.
					return Effect.void;
				}
				return managed.disposeEffect();
			});
		});

		yield* managed.boot();

		const assembledContext = effectiveServices as Context.Context<
			VormaClient | AtomRegistry.AtomRegistry | Services
		>;

		// Forked after the client finalizer so LIFO stops `browserProgram` FIRST.
		if (input.options.browserProgram !== undefined) {
			yield* Effect.forkIn(
				input.options.browserProgram.pipe(
					Effect.provide(assembledContext),
					Effect.catchCause((cause) => {
						return Cause.hasInterruptsOnly(cause)
							? Effect.void
							: Effect.sync(() => {
									reportFailure(
										activeCtx,
										"listener",
										Cause.squash(cause),
									);
								});
					}),
				),
				outerScope,
			);
		}

		return assembledContext;
	});

	const layer = Layer.effectContext(acquireContext);
	const boot = Effect.map(acquireContext, (services) =>
		Context.get(services, VormaClient),
	);

	return { layer, boot };
}
