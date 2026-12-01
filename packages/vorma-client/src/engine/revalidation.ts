import * as Effect from "effect/Effect";
import { subscribeToWindowFocus } from "primitives-ts/browser/focus";
import { subscribeToDocumentVisibility } from "primitives-ts/browser/visibility";
import { resolveRedirectUrl } from "primitives-ts/http/redirects";
import {
	createErrorResult,
	createSuccessResult,
	type Result,
} from "primitives-ts/results";
import { loadDocument, readBrowserHistoryEntry } from "../dom/history.js";
import type { RevalidationResult } from "../protocol/results.js";
import { reportBuildSkew } from "./build-skew.js";
import { checkNavIdle, getActiveCandidate } from "./candidate-slot.js";
import { commitFrame } from "./commit.js";
import type { ActiveRevalidation, ClientCtx, Waiter } from "./ctx.js";
import { reloadDocument } from "./document-reload.js";
import { reportFailure } from "./events.js";
import {
	abandonAttempt,
	checkStartableAttempt,
	deriveRevalidationSlice,
	expectQueries,
	failAttempt,
	getFreshnessAttempt,
	getFreshnessDemand,
	registerDemand,
	retireDemand,
	satisfyDemand,
	startAttempt,
	type FreshnessTransition,
} from "./freshness.js";
import { startNav } from "./nav.js";
import { previewPage, runPageCommit } from "./page-commit.js";
import { retirePreparationsAndOutputs } from "./prefetch.js";
import { startPreparation } from "./prepare.js";
import { retainOutputs } from "./retained-outputs.js";
import { updateState } from "./state.js";
import { checkNavigableOrigin, readDestination } from "./targets.js";

/*
Revalidation: demands for fresh data and the independent Effect fiber that
satisfies them outside `navMachine`. Manual and focus demands debounce by 8 ms
via `ctx.runtime` (`FiberHandle` + `Effect.sleep`) so demands in one turn share
one read; a mutation's demand starts immediately.
*/

const REQUEST_DEBOUNCE_MILLIS = 8;

/** Writes the public revalidation state from the freshness facts. */
function syncRevalidationState(ctx: ClientCtx): void {
	const current = ctx.state.getValue().revalidation;
	const next = deriveRevalidationSlice({ facts: ctx.freshness, current });
	if (next === current) {
		return;
	}
	updateState(ctx, (state) => {
		return {
			...state,
			revalidation: deriveRevalidationSlice({
				facts: ctx.freshness,
				current: state.revalidation,
			}),
		};
	});
}

function recordLastResult(ctx: ClientCtx, result: RevalidationResult): void {
	updateState(ctx, (state) => {
		return {
			...state,
			revalidation: { ...state.revalidation, lastResult: result },
		};
	});
}

/** Stores the new facts, runs the completions, and starts an attempt when the transition asks for one. */
export function applyFreshness(
	ctx: ClientCtx,
	transition: FreshnessTransition,
): void {
	ctx.freshness = transition.facts;
	syncRevalidationState(ctx);
	for (const completion of transition.completions) {
		completion();
	}
	if (transition.shouldStartAttempt) {
		startAttemptNow(ctx);
	}
}

export function cancelScheduledRevalidation(ctx: ClientCtx): void {
	ctx.runtime.cancelRevalidationDebounce();
}

/** Cancels any running revalidation fiber without touching `navMachine`. */
export function cancelActiveRevalidation(
	ctx: ClientCtx,
	options?: { readonly abandonRunningAttempt?: boolean },
): void {
	const active = ctx.activeRevalidation;
	if (active === undefined) {
		return;
	}
	ctx.activeRevalidation = undefined;
	ctx.runtime.cancelRevalidationFiber();
	active.cancelled = true;
	active.scope.dispose();
	if (options?.abandonRunningAttempt === true) {
		const attempt = getFreshnessAttempt(ctx.freshness);
		if (
			attempt.phase === "running" &&
			attempt.executor === "revalidation"
		) {
			applyFreshness(ctx, abandonAttempt(ctx.freshness));
		}
	}
}

/** Restarts an active revalidation (for example after a development module update). */
export function restartActiveRevalidation(ctx: ClientCtx): void {
	if (ctx.activeRevalidation === undefined) {
		return;
	}
	cancelActiveRevalidation(ctx, { abandonRunningAttempt: true });
	maybeStartAttempt(ctx);
}

/**
 * Registers a demand for fresh data. Every registration first retires the
 * reusable data. The waiter receives the result of the attempt that satisfies
 * the demand.
 */
export function registerRevalidationDemand(
	ctx: ClientCtx,
	input: {
		readonly immediate: boolean;
		readonly skipWorkIndicator: boolean;
		readonly waiter: Waiter | undefined;
		readonly afterSequence?: number;
		readonly preserveRetainedOutputs?: boolean;
	},
): void {
	if (
		ctx.state.getValue().lifecycle === "ready" &&
		input.preserveRetainedOutputs !== true
	) {
		retirePreparationsAndOutputs(ctx);
	}
	if (ctx.state.getValue().lifecycle !== "ready") {
		input.waiter?.({ kind: "client-disposed" });
		return;
	}
	function waiter(result: RevalidationResult): void {
		if (!ctx.recordedRevalidationResults.has(result)) {
			ctx.recordedRevalidationResults.add(result);
			recordLastResult(ctx, result);
			if (result.kind === "failure") {
				reportFailure(ctx, "revalidation", result.cause);
			}
		}
		input.waiter?.(result);
	}
	const transition = registerDemand(ctx.freshness, {
		sequence: input.afterSequence ?? ++ctx.lastSequence,
		waiter,
		skipWorkIndicator: input.skipWorkIndicator,
	});
	ctx.freshness = transition.facts;
	// Watched queries read again in the same step that registers the demand.
	const expected = new Set<string>();
	for (const query of ctx.watchedQueries) {
		if (query.fetchForDemand()) {
			expected.add(query.id);
		}
	}
	ctx.freshness = expectQueries(ctx.freshness, expected);
	cancelScheduledRevalidation(ctx);
	if (!transition.shouldStartAttempt) {
		syncRevalidationState(ctx);
		return;
	}
	if (input.immediate) {
		syncRevalidationState(ctx);
		startAttemptNow(ctx);
		return;
	}
	ctx.runtime.scheduleRevalidationDebounce(REQUEST_DEBOUNCE_MILLIS, () => {
		startAttemptNow(ctx);
	});
	syncRevalidationState(ctx);
}

/** Starts the attempt for the outstanding demand when nothing else blocks it. */
function startAttemptNow(ctx: ClientCtx): void {
	if (
		ctx.runtime.checkRevalidationDebouncePending() ||
		ctx.state.getValue().lifecycle !== "ready" ||
		ctx.state.getValue().frame === undefined ||
		ctx.navMachine.kind === "returning-history" ||
		ctx.navMachine.kind === "disposed" ||
		!checkStartableAttempt(ctx.freshness)
	) {
		return;
	}
	const demand = getFreshnessDemand(ctx.freshness);
	if (demand === null) {
		return;
	}
	const activeNav = getActiveCandidate(ctx);
	ctx.freshness = startAttempt(
		ctx.freshness,
		activeNav === undefined ? "revalidation" : "navigation",
	);
	syncRevalidationState(ctx);
	// A subscriber can start a navigation or dispose the client during publication.
	if (
		!checkNavIdle(ctx) ||
		getFreshnessAttempt(ctx.freshness).phase !== "running"
	) {
		return;
	}
	startIndependentRevalidation(ctx, {
		skipWorkIndicator: demand.skipWorkIndicator,
	});
}

function startIndependentRevalidation(
	ctx: ClientCtx,
	input: { readonly skipWorkIndicator: boolean },
): void {
	if (ctx.navMachine.kind === "disposed") {
		return;
	}
	const position = readBrowserHistoryEntry();
	if (position.kind === "error") {
		applyFreshness(
			ctx,
			failAttempt(ctx.freshness, {
				kind: "failure",
				reason: "page",
				cause: position.error,
			}),
		);
		return;
	}
	cancelActiveRevalidation(ctx);
	const scope = ctx.scope.createChild();
	const run: ActiveRevalidation = {
		scope,
		generation: ctx.generation,
		skipWorkIndicator: input.skipWorkIndicator,
		href: position.value.href,
		historyState: position.value.userState,
		cancelled: false,
	};
	ctx.activeRevalidation = run;
	ctx.runtime.runRevalidationFiber(
		Effect.promise(() => executeRevalidationRun(ctx, run)).pipe(
			Effect.onInterrupt(() => {
				return Effect.sync(() => {
					run.cancelled = true;
					run.scope.dispose();
					if (ctx.activeRevalidation === run) {
						ctx.activeRevalidation = undefined;
					}
				});
			}),
		),
	);
}

async function executeRevalidationRun(
	ctx: ClientCtx,
	run: ActiveRevalidation,
): Promise<void> {
	function checkStillActive(): boolean {
		return (
			!run.cancelled &&
			!run.scope.signal.aborted &&
			ctx.activeRevalidation === run
		);
	}

	const url = new URL(run.href);
	const preparation = startPreparation(ctx, {
		url,
		requestKind: "revalidation",
		historyState: run.historyState,
		mayPrestartLoaders: true,
	});
	run.scope.addCleanup(() => preparation.scope.dispose());

	const outcome = await preparation.outcome;
	if (!checkStillActive()) {
		return;
	}

	function finish(): void {
		if (ctx.activeRevalidation === run) {
			ctx.activeRevalidation = undefined;
		}
		run.scope.dispose();
	}

	function failRevalidation(
		result: Extract<
			RevalidationResult,
			{ readonly kind: "failure" | "cancelled" }
		>,
	): void {
		finish();
		const attempt = getFreshnessAttempt(ctx.freshness);
		if (
			attempt.phase === "running" &&
			attempt.executor === "revalidation"
		) {
			applyFreshness(ctx, failAttempt(ctx.freshness, result));
		}
	}

	switch (outcome.kind) {
		case "aborted":
			finish();
			if (
				getFreshnessAttempt(ctx.freshness).phase === "running" &&
				ctx.activeRevalidation === undefined &&
				checkNavIdle(ctx)
			) {
				applyFreshness(ctx, abandonAttempt(ctx.freshness));
			}
			return;
		case "failure":
			failRevalidation({
				kind: "failure",
				reason: "page",
				cause: outcome.cause,
			});
			return;
		case "document":
			failRevalidation({
				kind: "failure",
				reason: "page",
				cause: new Error(
					"The page request answered with a response that is not Vorma's.",
				),
			});
			return;
		case "build-skew":
			reportBuildSkew(ctx, outcome.skew);
			retirePreparationsAndOutputs(ctx);
			failRevalidation({
				kind: "failure",
				reason: "build-skew",
				cause: new Error("The server refused this build."),
			});
			return;
		case "redirect": {
			const requestUrl = new URL(outcome.baseUrl.href);
			const fragmentStart = url.href.indexOf("#");
			if (fragmentStart !== -1) {
				requestUrl.hash = url.href.slice(fragmentStart);
			}
			const target = resolveRedirectUrl({
				location: outcome.location,
				requestUrl,
			});
			if (target.kind === "error") {
				failRevalidation({
					kind: "failure",
					reason: "page",
					cause: target.error.cause,
				});
				return;
			}
			if (
				target.value.protocol !== "http:" &&
				target.value.protocol !== "https:"
			) {
				failRevalidation({
					kind: "failure",
					reason: "page",
					cause: new Error(
						`A redirect named a non-HTTP target: ${target.value.href}`,
					),
				});
				return;
			}
			finish();
			if (!checkNavigableOrigin(target.value)) {
				const loaded = loadDocument({
					kind: "replace",
					href: target.value.href,
				});
				if (loaded.kind === "error") {
					applyFreshness(
						ctx,
						failAttempt(ctx.freshness, {
							kind: "failure",
							reason: "page",
							cause: loaded.error,
						}),
					);
				} else {
					applyFreshness(
						ctx,
						retireDemand(ctx.freshness, { kind: "cancelled" }),
					);
				}
				return;
			}
			applyFreshness(
				ctx,
				retireDemand(ctx.freshness, { kind: "cancelled" }),
			);
			void startNav(ctx, {
				href: target.value.href,
				replace: true,
				historyState: undefined,
				scrollToTop: undefined,
				scrollToHash: undefined,
				skipWorkIndicator: run.skipWorkIndicator,
				source: "redirect",
				read: "shared",
			});
			return;
		}
		case "prepared": {
			let committedTransition: FreshnessTransition | undefined;
			const decision = await runPageCommit(ctx, {
				scope: run.scope,
				prepared: outcome,
				reason: "revalidation",
				next: previewPage({
					prepared: outcome,
					href: run.href,
					historyState: run.historyState,
					reason: "revalidation",
				}),
				commitNowFn: () => {
					if (
						!checkStillActive() ||
						!checkNavIdle(ctx) ||
						ctx.state.getValue().lifecycle !== "ready" ||
						outcome.generation !== ctx.generation
					) {
						return undefined;
					}
					const position = readBrowserHistoryEntry();
					if (
						position.kind === "ok" &&
						readDestination(new URL(position.value.href)) !==
							readDestination(url)
					) {
						return undefined;
					}
					return commitFrame(ctx, {
						prepared: outcome,
						beforePublishFn: () => {
							if (ctx.activeRevalidation === run) {
								ctx.activeRevalidation = undefined;
							}
							if (outcome.error === undefined) {
								committedTransition = satisfyDemand(
									ctx.freshness,
									{ sequence: outcome.readSequence },
								);
								ctx.freshness = committedTransition.facts;
							} else if (
								getFreshnessAttempt(ctx.freshness).phase ===
								"running"
							) {
								committedTransition = failAttempt(
									ctx.freshness,
									{
										kind: "failure",
										reason: "page",
										cause: outcome.error.error,
									},
								);
								ctx.freshness = committedTransition.facts;
							}
							return {
								revalidation: deriveRevalidationSlice({
									facts: ctx.freshness,
									current: ctx.state.getValue().revalidation,
								}),
							};
						},
						href: run.href,
						historyState: run.historyState,
						reason: "revalidation",
						documentUpdate: "apply",
						historyEntry: { kind: "adopt" },
						scrollIntent: undefined,
						stateFields: {},
					});
				},
			});
			if (decision.kind === "committed") {
				finish();
				const committedFrame = decision.frame;
				if (committedTransition !== undefined) {
					for (const completion of committedTransition.completions) {
						completion();
					}
					if (committedTransition.shouldStartAttempt) {
						startAttemptNow(ctx);
					}
				}
				if (committedFrame.error !== undefined) {
					return;
				}
				const leafStaleMillis =
					committedFrame.entries.at(-1)?.view?.staleTimeMillis;
				if (
					leafStaleMillis !== undefined &&
					ctx.state.getValue().lifecycle === "ready" &&
					ctx.state.getValue().frame === committedFrame &&
					run.generation === ctx.generation
				) {
					retainOutputs(ctx, {
						prepared: outcome,
						ttlMillis: leafStaleMillis,
					});
				}
				return;
			}
			if (run.cancelled) {
				finish();
				return;
			}
			switch (decision.kind) {
				case "cancelled":
					failRevalidation({ kind: "cancelled" });
					return;
				case "superseded":
					finish();
					if (
						checkNavIdle(ctx) &&
						ctx.activeRevalidation === undefined
					) {
						applyFreshness(ctx, abandonAttempt(ctx.freshness));
					}
					return;
				case "failure":
					if (decision.stage === "document") {
						reloadDocument(ctx, decision.cause);
					}
					failRevalidation({
						kind: "failure",
						reason: "page",
						cause: decision.cause,
					});
					return;
			}
		}
	}
}

/** Starts an attempt for an outstanding demand unless history restoration or disposal blocks it. */
export function maybeStartAttempt(ctx: ClientCtx): void {
	if (ctx.navMachine.kind === "idle" || ctx.navMachine.kind === "running") {
		startAttemptNow(ctx);
	}
}

function readFocusStaleMillis(
	options: NonNullable<ClientCtx["options"]["revalidateOnWindowFocus"]>,
): number {
	return options.focusRevalidateStaleMillis;
}

/**
 * Checks the window-focus option before boot attaches it: its stale time must
 * be a finite number of milliseconds that is zero or more.
 */
export function checkRevalidationOptions(ctx: ClientCtx): Result<void, Error> {
	const options = ctx.options.revalidateOnWindowFocus;
	if (options === undefined) {
		return createSuccessResult(undefined);
	}
	const staleMillis = readFocusStaleMillis(options);
	if (Number.isFinite(staleMillis) && staleMillis >= 0) {
		return createSuccessResult(undefined);
	}
	return createErrorResult(
		new Error(
			`revalidateOnWindowFocus.focusRevalidateStaleMillis must be a finite number of milliseconds that is zero or more, not ${String(staleMillis)}.`,
		),
	);
}

/** Attaches the window focus trigger. */
export function attachRevalidationTriggers(ctx: ClientCtx): () => void {
	const options = ctx.options.revalidateOnWindowFocus;
	if (options === undefined) {
		return () => undefined;
	}
	const staleMillis = readFocusStaleMillis(options);
	function handleFocus(): void {
		const frame = ctx.state.getValue().frame;
		if (
			frame === undefined ||
			ctx.state.getValue().lifecycle !== "ready" ||
			!checkNavIdle(ctx) ||
			getFreshnessAttempt(ctx.freshness).phase === "running" ||
			ctx.state
				.getValue()
				.apiEndpointCalls.some((call) => call.kind === "mutation") ||
			options === undefined ||
			ctx.runtime.currentTimeMillis() - frame.preparedAt < staleMillis
		) {
			return;
		}
		registerRevalidationDemand(ctx, {
			immediate: false,
			skipWorkIndicator: options.skipWorkIndicator === true,
			waiter: undefined,
		});
	}
	const focus = subscribeToWindowFocus({
		window,
		timing: { kind: "immediate" },
		listener: handleFocus,
		onListenerErrorFn: (cause) => reportFailure(ctx, "listener", cause),
	});
	const visibility = subscribeToDocumentVisibility({
		document,
		timing: { kind: "immediate" },
		listener: (visibilityState) => {
			if (visibilityState === "visible") {
				handleFocus();
			}
		},
		onListenerErrorFn: (cause) => reportFailure(ctx, "listener", cause),
	});
	if (focus.kind === "error" || visibility.kind === "error") {
		throw new Error(
			"Immediate browser subscriptions cannot have an invalid debounce delay.",
		);
	}
	return () => {
		focus.value();
		visibility.value();
	};
}
