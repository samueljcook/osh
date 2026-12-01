import type * as Clock from "effect/Clock";
import type { CoreOptions, VormaClient } from "../protocol/results.js";
import {
	brandRendererNeutralView,
	checkRendererNeutralView,
} from "../protocol/views.js";
import { createClientCtx, createClientFromCtx } from "./client.js";
import { markFrameCommitted as commitRenderedFrame } from "./commit.js";
import type { Frame, FrameError, RouteEntry } from "./core-state.js";
import type { ClientCtx, RendererBinding } from "./ctx.js";
import { reportFailure } from "./events.js";
import { createLinkIntent, type LinkIntent } from "./link-intent.js";
import {
	computeLinkState,
	computeLinkStateWithCurrentPage,
	selectLinkStateFacts,
	type LinkStateFacts,
} from "./link-state.js";
import { toBrowserPageError } from "./page-error.js";
import { updateState } from "./state.js";
import { checkNavigableHref, resolveTargetHref } from "./targets.js";

export { createClientCore } from "./client.js";
export type { RendererBinding } from "./ctx.js";
export type { Frame, FrameError, RouteEntry };
export { toBrowserPageError };
export { createLinkIntent, type LinkIntent };
export {
	computeLinkState,
	computeLinkStateWithCurrentPage,
	selectLinkStateFacts,
	type LinkStateFacts,
};
export { checkNavigableHref, resolveTargetHref };
export { brandRendererNeutralView, checkRendererNeutralView };

/** Instance-first bridge passed by `@vorma/client` to a renderer adapter. */
export type VormaAdapterHost = {
	/** The instance-first Vorma client owned by this adapter host. */
	readonly client: VormaClient;
	readonly getFrame: () => Frame | undefined;
	readonly subscribeToFrame: (
		listener: (frame: Frame | undefined) => void,
	) => () => void;
	/**
	 * Signals that the renderer has committed `revision` to the screen and
	 * unmounted departing views. Releases outgoing client output resources and
	 * applies scroll and focus for `revision`.
	 */
	readonly markFrameCommitted: (revision: number) => void;
	readonly reportRenderFailure: (input: {
		readonly revision: number;
		readonly positionIndex: number;
		readonly pattern: string | undefined;
		readonly cause: unknown;
	}) => void;
	readonly reportLinkFailure: (cause: unknown) => void;
	readonly createLinkIntent: (input: {
		readonly getHref: () => string | undefined;
	}) => LinkIntent;
};

/** Public browser adapter contract for React, Preact, and custom renderers. */
export type RendererAdapter = {
	/** Mounts the adapter's root view into `rootElement` using `host` and returns the unmount function. */
	readonly mountRoot: (input: {
		readonly rootElement: HTMLElement;
		readonly host: VormaAdapterHost;
	}) => () => void;
	/**
	 * Optional synchronous or asynchronous frame presentation bridge.
	 * Asynchronous renderers (such as React, Preact, or Effect UI) omit
	 * `presentFrame` and call `host.markFrameCommitted(revision)` after presenting.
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

/** Creates an instance-first `VormaAdapterHost` bound directly to `ctx` and `client`. */
export function createAdapterHost(
	ctx: ClientCtx,
	client: VormaClient,
): VormaAdapterHost {
	return {
		client,
		getFrame: () => ctx.state.getValue().frame,
		subscribeToFrame: (listener) => {
			return ctx.state.subscribe(
				({ value: state, previousValue: previous }) => {
					if (state.frame !== previous.frame) {
						listener(state.frame);
					}
				},
			);
		},
		markFrameCommitted: (revision) => commitRenderedFrame(ctx, revision),
		reportRenderFailure: (input) => reportRenderFailureOnCtx(ctx, input),
		reportLinkFailure: (cause) => reportFailure(ctx, "link", cause),
		createLinkIntent: ({ getHref }) => createLinkIntent({ ctx, getHref }),
	};
}

/** Creates an instance-first Vorma client backed by a public `RendererAdapter`. */
export function createClientWithAdapter(input: {
	readonly options: CoreOptions;
	readonly adapter: RendererAdapter;
	readonly clock?: Clock.Clock;
}): VormaClient {
	let host: VormaAdapterHost | undefined;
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
		options: input.options,
		renderer,
		...(input.clock === undefined ? {} : { clock: input.clock }),
	});
	const client = createClientFromCtx(ctx);
	host = createAdapterHost(ctx, client);
	return client;
}
