import { useAtomValue } from "@effect/atom-react/Hooks";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as Result from "effect/Result";
import * as Stream from "effect/Stream";
import { useEffect, useRef } from "react";
import {
	encodeLinkAtomKey,
	linkSnapshotAtomFamily,
	reportUnhandledNavError,
} from "../adapter/index.ts";
import type {
	InvalidTargetError,
	LinkState,
	LinkStateRules,
	NavError,
	NavTarget,
	PageTarget,
	SyncUrlOptions,
	ViewPattern,
	VormaClientService,
} from "../engine/public-client.ts";
import type { RawTarget } from "../protocol/generated-types.ts";
import { useAdapterCtx } from "./runtime.tsx";

const INVALID_LINK_KEY = encodeLinkAtomKey({
	href: undefined,
	targetPattern: undefined,
	rules: undefined,
});

/** Options accepted by `useUrlSync`. */
export type UseUrlSyncOptions<Pattern extends ViewPattern = ViewPattern> =
	PageTarget<Pattern> &
		Omit<SyncUrlOptions<never, never>, "targets"> & {
			/** Disables synchronization while false. Defaults to true. */
			readonly enabled?: boolean;
			/** Optional callback invoked when URL synchronization fails with a `NavError`. */
			readonly onErrorFn?: (error: NavError) => void;
		};

/** Returns the mounted `VormaClientService` for calling Effect commands or passing to `Effect.runFork`. */
export function useVormaClient(): VormaClientService {
	return useAdapterCtx().host.client;
}

/** Subscribes to a single link's active and pending state via `linkSnapshotAtomFamily`. */
export function useLinkState(
	target: NavTarget,
	rules?: LinkStateRules,
): Result.Result<LinkState, InvalidTargetError> {
	const { host } = useAdapterCtx();
	const resolved = host.client.toHref(target);
	const encodedKey = Result.isSuccess(resolved)
		? encodeLinkAtomKey({
				href: resolved.success,
				targetPattern: (target as RawTarget).pattern,
				rules,
			})
		: INVALID_LINK_KEY;
	const snapshot = useAtomValue(linkSnapshotAtomFamily(encodedKey));
	return Result.isSuccess(resolved)
		? Result.succeed(snapshot.state)
		: Result.fail(resolved.failure);
}

/**
 * Keeps the browser URL synchronized with a typed Vorma page target from React
 * state. Set `enabled: false` to pause synchronization cleanly.
 */
export function useUrlSync<const Pattern extends ViewPattern>(
	options: UseUrlSyncOptions<Pattern>,
): void {
	const { host } = useAdapterCtx();
	const {
		enabled = true,
		debounceMillis,
		replace,
		scrollToTop,
		scrollToHash,
		skipWorkIndicator,
		onErrorFn,
		...target
	} = options as RawTarget &
		Omit<SyncUrlOptions<never, never>, "targets"> & {
			readonly enabled?: boolean;
			readonly onErrorFn?: (error: NavError) => void;
		};

	const resolved = host.client.toHref(target as NavTarget);
	const targetIdentity = Result.isSuccess(resolved)
		? `href\0${resolved.success}`
		: `invalid\0${resolved.failure.msg}`;

	const latestRef = useRef({
		target: target as PageTarget,
		debounceMillis,
		replace,
		scrollToTop,
		scrollToHash,
		skipWorkIndicator,
		onErrorFn,
	});
	latestRef.current = {
		target: target as PageTarget,
		debounceMillis,
		replace,
		scrollToTop,
		scrollToHash,
		skipWorkIndicator,
		onErrorFn,
	};

	useEffect(() => {
		if (!enabled) {
			return;
		}
		const latest = latestRef.current;
		const fiber = Effect.runForkWith(host.getServices())(
			Effect.catch(
				host.client.syncUrl({
					targets: Stream.make(latest.target),
					...(latest.debounceMillis === undefined
						? {}
						: { debounceMillis: latest.debounceMillis }),
					...(latest.replace === undefined
						? {}
						: { replace: latest.replace }),
					...(latest.scrollToTop === undefined
						? {}
						: { scrollToTop: latest.scrollToTop }),
					...(latest.scrollToHash === undefined
						? {}
						: { scrollToHash: latest.scrollToHash }),
					...(latest.skipWorkIndicator === undefined
						? {}
						: { skipWorkIndicator: latest.skipWorkIndicator }),
				}),
				(error) => {
					return Effect.sync(() => {
						if (latestRef.current.onErrorFn !== undefined) {
							latestRef.current.onErrorFn(error);
						} else {
							reportUnhandledNavError(host.client, error);
						}
					});
				},
			),
		);
		return () => {
			Effect.runFork(Fiber.interrupt(fiber));
		};
	}, [host, enabled, targetIdentity]);
}
