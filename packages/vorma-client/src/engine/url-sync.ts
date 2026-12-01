import { callWithResult } from "primitives-ts/results";
import type { RawTarget } from "../protocol/generated-types.js";
import type { UrlSync, UrlSyncOptions } from "../protocol/results.js";
import type { ClientCtx } from "./ctx.js";
import { reportFailure } from "./events.js";
import { startNav } from "./nav.js";
import { MAX_TIMER_MILLIS } from "./runtime.js";
import { resolveClientTargetHref } from "./targets.js";

export type { UrlSync, UrlSyncOptions };

function checkEquivalentHref(ctx: ClientCtx, href: string): boolean {
	const state = ctx.state.getValue();
	return state.frame?.href === href || state.nav?.href === href;
}

/**
 * Keeps the URL in step with application state on `ctx`. Any navigation from
 * another source, including Back and Forward, cancels the pending target, and a
 * page change never re-applies an older synchronized target.
 */
export function createUrlSyncOnCtx(
	ctx: ClientCtx,
	options: UrlSyncOptions = {},
): UrlSync {
	const hasPositiveDebounce =
		options.debounceMillis !== undefined && !(options.debounceMillis <= 0);
	const invalidDebounce =
		hasPositiveDebounce &&
		(!Number.isFinite(options.debounceMillis) ||
			(options.debounceMillis ?? 0) > MAX_TIMER_MILLIS);
	const scope = ctx.scope.createChild();
	const timer =
		hasPositiveDebounce && !invalidDebounce
			? ctx.runtime.createTimerHandle(scope.effectScope)
			: undefined;

	type SyncState =
		| { readonly kind: "idle" }
		| { readonly kind: "pending"; readonly href: string }
		| { readonly kind: "navigating" }
		| { readonly kind: "stopped" };
	let state: SyncState = { kind: "idle" };

	function cancelPending(): void {
		timer?.cancel();
		if (state.kind === "pending") {
			state = { kind: "idle" };
		}
	}

	function handleNavStart(): void {
		if (state.kind !== "navigating") {
			cancelPending();
		}
	}
	ctx.navStartListeners.add(handleNavStart);

	function navigateTo(href: string): void {
		cancelPending();
		if (
			scope.signal.aborted ||
			ctx.state.getValue().lifecycle !== "ready" ||
			checkEquivalentHref(ctx, href)
		) {
			return;
		}
		// While the navigation starts, its own start notification must not
		// cancel the target.
		const navigating: SyncState = { kind: "navigating" };
		state = navigating;
		const started = callWithResult(() => {
			return startNav(ctx, {
				href,
				replace: options.replace ?? true,
				historyState: undefined,
				scrollToTop: options.scrollToTop ?? false,
				scrollToHash: options.scrollToHash ?? false,
				skipWorkIndicator: options.skipWorkIndicator === true,
				source: "navigate",
				read: "shared",
			});
		});
		if (state === navigating) {
			state = { kind: "idle" };
		}
		if (started.kind === "error") {
			reportFailure(ctx, "nav", started.error);
		}
	}

	function stop(): void {
		scope.dispose();
	}
	scope.addCleanup(() => {
		state = { kind: "stopped" };
		cancelPending();
		ctx.navStartListeners.delete(handleNavStart);
	});

	return {
		setTarget: (target) => {
			if (scope.signal.aborted) {
				return;
			}
			const resolved = resolveClientTargetHref(ctx, target as RawTarget);
			if (resolved.kind === "error") {
				reportFailure(ctx, "nav", new Error(resolved.error));
				return;
			}
			const parsed = callWithResult(
				() => new URL(resolved.value, window.location.href),
			);
			if (parsed.kind === "error") {
				reportFailure(ctx, "nav", parsed.error);
				return;
			}
			const href = parsed.value.href;
			if (checkEquivalentHref(ctx, href)) {
				cancelPending();
				return;
			}
			if (state.kind === "pending" && state.href === href) {
				return;
			}
			cancelPending();
			if (!hasPositiveDebounce) {
				navigateTo(href);
				return;
			}
			if (invalidDebounce || timer === undefined) {
				reportFailure(
					ctx,
					"nav",
					new Error(
						"The URL synchronization debounce delay is outside the supported timer range.",
					),
				);
				return;
			}
			state = { kind: "pending", href };
			timer.schedule(options.debounceMillis ?? 0, () => {
				if (state.kind === "pending" && state.href === href) {
					navigateTo(href);
				}
			});
		},
		stop,
	};
}
