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
	committedFrameAtom,
	encodeLinkAtomKey,
	linkSnapshotAtomFamily,
	type LinkAtomSnapshot,
} from "./atoms.ts";
import { createClientCtx, createManagedClientFromCtx } from "./client.ts";
import { markFrameCommitted as commitRenderedFrame } from "./commit.ts";
import { VormaClient, VormaInternalCtx } from "./coordinator.ts";
import type {
	Frame as CoreFrame,
	FrameError,
	RouteEntry as CoreRouteEntry,
} from "./core-state.ts";
import type { ClientCtx, RendererBinding } from "./ctx.ts";
import type { ClientBootError } from "./errors.ts";
import { reportFailure, reportUnhandledNavError } from "./events.ts";
import {
	createLinkIntent as createInternalLinkIntent,
	type LinkIntent,
} from "./link-intent.ts";
import {
	computeLinkState,
	computeLinkStateWithCurrentPage,
	selectLinkStateFacts,
	type LinkStateFacts,
} from "./link-state.ts";
import { toBrowserPageError } from "./page-error.ts";
import { getCoreState, updateState } from "./state.ts";
import { checkNavigableHref, resolveTargetHref } from "./targets.ts";
import type {
	CoreOptions,
	VormaClientDefinition,
	VormaClientService,
} from "./types.ts";
import {
	brandRendererNeutralView,
	checkRendererNeutralView,
	type RendererNeutralViewDef,
} from "./views.ts";

export type { RendererBinding } from "./ctx.ts";
export type { FrameError };
export { reportUnhandledNavError, toBrowserPageError };
export type { LinkIntent };
export {
	committedFrameAtom,
	encodeLinkAtomKey,
	linkSnapshotAtomFamily,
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
	const projected: RouteEntry = {
		pattern: entry.pattern,
		params: entry.params,
		splatValues: entry.splatValues,
		input: entry.input,
		view: entry.view,
		serverOutput: entry.serverOutput,
		clientOutput: entry.clientOutput,
	};
	projectedEntries.set(entry, projected);
	return projected;
}

/** Projects a core frame into the stable adapter-facing `Frame` snapshot, returning `undefined` before first commit. */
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

export {
	computeLinkState,
	computeLinkStateWithCurrentPage,
	selectLinkStateFacts,
	type LinkStateFacts,
};
export { checkNavigableHref, resolveTargetHref };
export { brandRendererNeutralView, checkRendererNeutralView };

/** Bridge passed by `@vorma/client` to a renderer adapter. */
export type VormaAdapterHost = {
	/** The Vorma client service owned by this adapter host. */
	readonly client: VormaClientService;
	/** The scoped `AtomRegistry` owned by this adapter host. */
	readonly registry: AtomRegistry.AtomRegistry;
	/** Assembled Effect services for this mounted client (`VormaClient | AtomRegistry | Services`). */
	readonly getServices: () => Context.Context<never>;
	/** Returns the latest projected committed `Frame`, or `undefined` before first commit. */
	readonly getFrame: () => Frame | undefined;
	/** Subscribes to projected committed `Frame` updates and returns an unsubscribe function. */
	readonly subscribeToFrame: (
		listener: (frame: Frame | undefined) => void,
	) => () => void;
	/**
	 * Signals that the renderer has committed `revision` to the screen and
	 * unmounted departing views. Releases outgoing client output resources and
	 * applies scroll and focus for `revision`.
	 */
	readonly markFrameCommitted: (revision: number) => void;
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

/** Public browser adapter contract for React, Effect UI, and custom renderers. */
export type RendererAdapter = {
	/** Mounts the adapter's root view into `rootElement` using `host` and returns the unmount function. */
	readonly mountRoot: (input: {
		readonly rootElement: HTMLElement;
		readonly host: VormaAdapterHost;
	}) => () => void;
	/**
	 * Optional synchronous or asynchronous frame presentation bridge.
	 * Asynchronous renderers (such as React or Effect UI) omit `presentFrame`
	 * and call `host.markFrameCommitted(revision)` after presenting.
	 */
	readonly presentFrame?: (apply: () => void) => void;
	/**
	 * Declares whether the renderer calls `host.markFrameCommitted(revision)`
	 * asynchronously after `presentFrame` returns so departing output resources
	 * remain held until departing views unmount.
	 */
	readonly commitNotification?: "sync" | "async";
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
	getServices: () => Context.Context<never>,
): VormaAdapterHost {
	return {
		client,
		registry: ctx.registry,
		getServices,
		getFrame: () => projectAdapterFrame(getCoreState(ctx).frame),
		subscribeToFrame: (listener) => {
			return ctx.registry.subscribe(committedFrameAtom, (frame) => {
				listener(projectAdapterFrame(frame));
			});
		},
		markFrameCommitted: (revision) => commitRenderedFrame(ctx, revision),
		reportRenderFailure: (input) => reportRenderFailureOnCtx(ctx, input),
		reportLinkFailure: (cause) => reportFailure(ctx, "link", cause),
		createLinkIntent: ({ getHref }) =>
			createInternalLinkIntent({ ctx, getHref }),
	};
}

/** Options passed to `createAdapterClientDefinition` by a renderer adapter. */
export type AdapterDefinitionOptions<
	Services = never,
	ServicesError = never,
> = {
	/** Core client options supplied by the application. */
	readonly options: CoreOptions<Services, ServicesError>;
	/** Renderer adapter implementation bound to this client definition. */
	readonly adapter: RendererAdapter;
	/** Optional task scheduler for `AtomRegistry.make` (e.g., `@effect/atom-react`'s `scheduleTask`). */
	readonly scheduleTask?: ((f: () => void) => () => void) | undefined;
	/**
	 * Optional hook that extends the assembled Effect `Context` with
	 * adapter-specific services before boot begins.
	 */
	readonly extendServices?: (input: {
		readonly client: VormaClientService;
		readonly registry: AtomRegistry.AtomRegistry;
		readonly services: Context.Context<never>;
	}) => Context.Context<never>;
};

/**
 * Creates an inert `VormaClientDefinition` (`{ layer, boot }`) bound to a
 * renderer adapter. Acquiring `layer` or `boot` inside an Effect `Scope` builds
 * `options.services` sharing `Atom.runtime.memoMap`, boots the client, mounts
 * the renderer, forks `options.browserProgram`, and tears everything down in
 * strict reverse order when the `Scope` closes.
 */
export function createClientDefinitionWithAdapter<
	Services = never,
	ServicesError = never,
>(
	input: AdapterDefinitionOptions<Services, ServicesError>,
): VormaClientDefinition<Services, ServicesError> {
	const acquireContext: Effect.Effect<
		Context.Context<VormaClient | AtomRegistry.AtomRegistry | Services>,
		ClientBootError | ServicesError,
		Scope.Scope
	> = Effect.gen(function* () {
		const outerScope = yield* Effect.scope;
		const ambientContext = yield* Effect.context<never>();
		const clock =
			input.options.clock ?? Context.get(ambientContext, Clock.Clock);
		const registry = AtomRegistry.make(
			input.scheduleTask === undefined
				? {}
				: { scheduleTask: input.scheduleTask },
		);

		let bootStatus: "booting" | "ready" | "failed" = "booting";

		// Registered first so LIFO finalization disposes the AtomRegistry LAST,
		// after the renderer unmounts, output scopes close, and app services finish.
		yield* Effect.addFinalizer(() => {
			return Effect.sync(() => {
				if (bootStatus === "failed") {
					return;
				}
				registry.set(applicationContextsAtom, Option.none());
				registry.dispose();
			});
		});

		let host: VormaAdapterHost | undefined;
		let effectiveServices: Context.Context<never> = ambientContext;

		const renderer: RendererBinding = {
			mountRoot: (rootElement) => {
				if (host === undefined) {
					throw new Error(
						"Adapter host was not initialized before mount.",
					);
				}
				return input.adapter.mountRoot({ rootElement, host });
			},
			...(input.adapter.presentFrame === undefined
				? {}
				: { presentFrame: input.adapter.presentFrame }),
			...(input.adapter.commitNotification === undefined
				? {}
				: { commitNotification: input.adapter.commitNotification }),
		};

		const ctx = createClientCtx({
			registry,
			getServices: () => effectiveServices,
			options: input.options,
			renderer,
			clock,
		});
		const managed = createManagedClientFromCtx(ctx);

		const coreServices = Context.add(
			Context.add(
				Context.add(
					Context.add(ambientContext, VormaClient, managed.client),
					VormaInternalCtx,
					ctx,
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
								? Effect.sync(() => {
										managed.dispose();
									})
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
			ctx,
		);
		effectiveServices = Context.add(
			effectiveServices,
			AtomRegistry.AtomRegistry,
			registry,
		);
		effectiveServices = Context.add(effectiveServices, Clock.Clock, clock);
		if (input.extendServices !== undefined) {
			effectiveServices = input.extendServices({
				client: managed.client,
				registry,
				services: effectiveServices,
			});
		}

		host = createAdapterHost(ctx, managed.client, () => effectiveServices);
		registry.set(applicationContextsAtom, Option.some(effectiveServices));

		// Registered after `options.services` so LIFO finalization unmounts the
		// renderer and closes clientLoader output scopes BEFORE app services close.
		yield* Effect.addFinalizer(() => {
			return Effect.sync(() => {
				if (bootStatus === "failed") {
					// Preserve the rendered boot failure screen; `bootClient` already
					// closed client resources with `{ unmount: false }`.
					return;
				}
				managed.dispose();
			});
		});

		yield* managed.boot().pipe(
			Effect.onExit((exit) => {
				return Effect.sync(() => {
					if (exit._tag === "Success") {
						bootStatus = "ready";
					} else if (bootStatus === "booting") {
						bootStatus = "failed";
					}
				});
			}),
		);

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
										ctx,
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
