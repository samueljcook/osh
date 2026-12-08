import * as Cause from "effect/Cause";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Option from "effect/Option";
import * as Result from "effect/Result";
import type * as Schedule from "effect/Schedule";
import * as Scope from "effect/Scope";
import { onWindowFocus } from "primitives-ts/browser/focus";
import { onDocumentVisibilityChange } from "primitives-ts/browser/visibility";
import { loadDocument, readBrowserHistoryEntry } from "../dom/history.ts";
import { checkNavIdle, getActiveCandidate } from "./candidate-slot.ts";
import { commitFrame } from "./commit.ts";
import type {
	ActiveRevalidation,
	ClientCtx,
	RevalidationExit,
	Waiter,
} from "./ctx.ts";
import { RevalidationError } from "./errors.ts";
import { reportFailure } from "./events.ts";
import type { FreshnessTransition } from "./freshness.ts";
import {
	abandonAttempt,
	checkStartableAttempt,
	deriveRevalidationSlice,
	failAttempt,
	getFreshnessAttempt,
	getFreshnessDemand,
	registerDemand,
	retireDemand,
	satisfyDemand,
	settleDemandQueries,
	startAttempt,
} from "./freshness.ts";
import { previewPage, runPageCommit } from "./page-commit.ts";
import {
	recordBuildSkewAndRetire,
	retirePreparationsAndOutputs,
} from "./prefetch.ts";
import { startPreparation } from "./prepare.ts";
import { bumpQueryRefreshEpochs } from "./queries.ts";
import { retainCommittedFrameOutputs } from "./retained-outputs.ts";
import { addSyncFinalizer, checkScopeClosed, closeScope } from "./runtime.ts";
import { getCoreState, updateState } from "./state.ts";
import {
	checkNavigableOrigin,
	readDestination,
	resolveHttpRedirectUrl,
} from "./targets.ts";

/*
Revalidation: demands for fresh data and the independent Effect fiber that
satisfies them outside `navMachine`. Manual and focus demands debounce by 8 ms
via `ctx.runtime` (`FiberHandle` + `Effect.sleep`) so demands in one turn share
one read; a mutation's demand starts immediately.
*/

const REQUEST_DEBOUNCE_MILLIS = 8;

/** Writes the public revalidation state from the freshness facts. */
function syncRevalidationState(ctx: ClientCtx): void {
	const current = getCoreState(ctx).revalidation;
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

function recordLastResult(ctx: ClientCtx, exit: RevalidationExit): void {
	updateState(ctx, (state) => {
		return {
			...state,
			revalidation: {
				...state.revalidation,
				lastResult: Option.some(exit),
			},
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

/** Loads the browser's current URL as a document after client navigation cannot complete. */
export function reloadDocument(ctx: ClientCtx, cause: unknown): void {
	applyFreshness(
		ctx,
		retireDemand(
			ctx.freshness,
			Exit.fail(new RevalidationError({ reason: "page", cause })),
		),
	);
	reportFailure(ctx, "nav", cause);
	window.location.reload();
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
	closeScope(active.scope);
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

/** Completes on the first failed/cancelled read or after every selected read succeeds. */
export function awaitFreshReads(
	reads: ReadonlyArray<Effect.Effect<RevalidationExit>>,
): Effect.Effect<RevalidationExit> {
	if (reads.length === 0) {
		return Effect.succeed(Exit.succeed({ kind: "revalidated" }));
	}
	if (reads.length === 1) {
		return reads[0]!;
	}
	return Effect.forEach(
		reads,
		(read): Effect.Effect<void, RevalidationExit> => {
			return Effect.flatMap(read, (exit) => {
				const succeeded =
					Exit.isSuccess(exit) && exit.value.kind === "revalidated";
				return succeeded ? Effect.void : Effect.fail(exit);
			});
		},
		{ concurrency: "unbounded", discard: true },
	).pipe(
		Effect.as<RevalidationExit>(Exit.succeed({ kind: "revalidated" })),
		Effect.catch((earlyExit) => Effect.succeed(earlyExit)),
	);
}

export function refreshActiveQueries(
	ctx: ClientCtx,
	endpoints?: ReadonlySet<string>,
): Array<Effect.Effect<RevalidationExit>> {
	bumpQueryRefreshEpochs(ctx, endpoints);
	const reads: Array<Effect.Effect<RevalidationExit>> = [];
	for (const query of Array.from(ctx.activeQueries)) {
		const pattern = query.getPattern();
		if (
			pattern !== undefined &&
			(endpoints === undefined || endpoints.has(pattern))
		) {
			reads.push(query.refresh());
		}
	}
	return reads;
}

/**
 * Revalidates the page and the selected active query atoms. A global demand
 * retires reusable data before it starts the new reads.
 */
export function registerRevalidationDemand(
	ctx: ClientCtx,
	input: {
		readonly immediate: boolean;
		readonly skipWorkIndicator: boolean;
		readonly waiter: Waiter | undefined;
		readonly afterSequence?: number;
		readonly endpoints?: ReadonlySet<string>;
	},
): void {
	if (
		getCoreState(ctx).lifecycle === "ready" &&
		input.endpoints === undefined
	) {
		retirePreparationsAndOutputs(ctx);
	}
	if (getCoreState(ctx).lifecycle !== "ready") {
		input.waiter?.(Exit.interrupt());
		return;
	}
	function waiter(exit: RevalidationExit): void {
		if (
			!Cause.hasInterruptsOnly(
				Exit.isFailure(exit) ? exit.cause : Cause.empty,
			) &&
			!ctx.recordedRevalidationExits.has(exit)
		) {
			ctx.recordedRevalidationExits.add(exit);
			recordLastResult(ctx, exit);
			if (Exit.isFailure(exit)) {
				const err = Cause.findError(exit.cause);
				const cause =
					err._tag === "Success"
						? err.success.cause
						: Cause.squash(exit.cause);
				reportFailure(ctx, "revalidation", cause);
			}
		}
		input.waiter?.(exit);
	}
	const queryRead = Symbol();
	const transition = registerDemand(ctx.freshness, {
		sequence: input.afterSequence ?? ++ctx.lastSequence,
		waiter,
		skipWorkIndicator: input.skipWorkIndicator,
		scoped: input.endpoints !== undefined,
		queryRead,
	});
	ctx.freshness = transition.facts;
	const reads = refreshActiveQueries(ctx, input.endpoints);
	if (reads.length === 0) {
		ctx.freshness = settleDemandQueries(
			ctx.freshness,
			queryRead,
			Exit.succeed({ kind: "revalidated" }),
		).facts;
	} else {
		ctx.runtime.forkInScope(
			ctx.scope,
			Effect.map(awaitFreshReads(reads), (exit) => {
				applyFreshness(
					ctx,
					settleDemandQueries(ctx.freshness, queryRead, exit),
				);
			}),
		);
	}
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
	const coreState = getCoreState(ctx);
	if (
		ctx.runtime.checkRevalidationDebouncePending() ||
		coreState.lifecycle !== "ready" ||
		coreState.frame === undefined ||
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
	if (Result.isFailure(position)) {
		applyFreshness(
			ctx,
			failAttempt(
				ctx.freshness,
				Exit.fail(
					new RevalidationError({
						reason: "page",
						cause: position.failure,
					}),
				),
			),
		);
		return;
	}
	cancelActiveRevalidation(ctx);
	const scope = Scope.forkUnsafe(ctx.scope, "sequential");
	const run: ActiveRevalidation = {
		scope,
		generation: ctx.generation,
		skipWorkIndicator: input.skipWorkIndicator,
		href: position.success.href,
		historyState: position.success.userState,
	};
	ctx.activeRevalidation = run;
	const singleAttempt = executeRevalidationAttempt(ctx, run);
	const schedule = ctx.options.revalidationRetrySchedule;
	const withRetries: Effect.Effect<void, RevalidationError> =
		schedule === undefined
			? singleAttempt
			: Effect.retry(singleAttempt, {
					schedule: schedule as Schedule.Schedule<
						unknown,
						RevalidationError
					>,
					while: (error) => error.reason !== "build-skew",
				});
	const handled = withRetries.pipe(
		Effect.catch((error) => {
			return Effect.sync(() => {
				if (ctx.activeRevalidation === run) {
					ctx.activeRevalidation = undefined;
				}
				closeScope(run.scope);
				const attempt = getFreshnessAttempt(ctx.freshness);
				if (
					attempt.phase === "running" &&
					attempt.executor === "revalidation"
				) {
					applyFreshness(
						ctx,
						failAttempt(ctx.freshness, Exit.fail(error)),
					);
				}
			});
		}),
		Effect.onInterrupt(() => {
			return Effect.sync(() => {
				closeScope(run.scope);
				if (ctx.activeRevalidation === run) {
					ctx.activeRevalidation = undefined;
				}
			});
		}),
	);
	ctx.runtime.runRevalidationFiber(
		handled as Effect.Effect<void, never, never>,
	);
}

function executeRevalidationAttempt(
	ctx: ClientCtx,
	run: ActiveRevalidation,
): Effect.Effect<void, RevalidationError> {
	function checkStillActive(): boolean {
		return !checkScopeClosed(run.scope) && ctx.activeRevalidation === run;
	}

	function finish(): void {
		if (ctx.activeRevalidation === run) {
			ctx.activeRevalidation = undefined;
		}
		closeScope(run.scope);
	}

	function cancelRevalidation(): void {
		finish();
		const attempt = getFreshnessAttempt(ctx.freshness);
		if (
			attempt.phase === "running" &&
			attempt.executor === "revalidation"
		) {
			applyFreshness(
				ctx,
				failAttempt(ctx.freshness, Exit.succeed({ kind: "cancelled" })),
			);
		}
	}

	const url = new URL(run.href);

	return Effect.acquireUseRelease(
		Effect.sync(() => {
			const preparation = startPreparation(ctx, {
				url,
				requestKind: "revalidation",
				historyState: run.historyState,
				mayPrestartLoaders: true,
			});
			addSyncFinalizer(run.scope, () => {
				closeScope(preparation.scope);
			});
			return preparation;
		}),
		(preparation) => {
			return Effect.gen(function* () {
				const outcome = yield* preparation.outcome;
				if (!checkStillActive()) {
					return;
				}

				switch (outcome.kind) {
					case "invalidated-prefetch":
					case "aborted":
						finish();
						if (
							getFreshnessAttempt(ctx.freshness).phase ===
								"running" &&
							ctx.activeRevalidation === undefined &&
							checkNavIdle(ctx)
						) {
							applyFreshness(ctx, abandonAttempt(ctx.freshness));
						}
						return;
					case "failure":
						return yield* Effect.fail(
							new RevalidationError({
								reason: "page",
								cause: outcome.cause,
							}),
						);
					case "document":
						return yield* Effect.fail(
							new RevalidationError({
								reason: "page",
								cause: new Error(
									"The page request answered with a response that is not Vorma's.",
								),
							}),
						);
					case "build-skew":
						recordBuildSkewAndRetire(ctx, outcome.skew);
						return yield* Effect.fail(
							new RevalidationError({
								reason: "build-skew",
								cause: new Error(
									"The server refused this build.",
								),
							}),
						);
					case "redirect": {
						const target = resolveHttpRedirectUrl({
							location: outcome.location,
							baseUrl: outcome.baseUrl,
							fragmentSourceHref: url.href,
						});
						if (Result.isFailure(target)) {
							return yield* Effect.fail(
								new RevalidationError({
									reason: "page",
									cause: target.failure,
								}),
							);
						}
						finish();
						if (!checkNavigableOrigin(target.success)) {
							const loaded = loadDocument({
								kind: "replace",
								href: target.success.href,
							});
							if (Result.isFailure(loaded)) {
								applyFreshness(
									ctx,
									failAttempt(
										ctx.freshness,
										Exit.fail(
											new RevalidationError({
												reason: "page",
												cause: loaded.failure,
											}),
										),
									),
								);
							} else {
								applyFreshness(
									ctx,
									retireDemand(
										ctx.freshness,
										Exit.succeed({ kind: "cancelled" }),
									),
								);
							}
							return;
						}
						applyFreshness(
							ctx,
							retireDemand(
								ctx.freshness,
								Exit.succeed({ kind: "cancelled" }),
							),
						);
						void ctx.startRedirectNav({
							href: target.success.href,
							skipWorkIndicator: run.skipWorkIndicator,
							read: "shared",
						});
						return;
					}
					case "prepared": {
						let committedTransition:
							| FreshnessTransition
							| undefined;
						const decision = yield* runPageCommit(ctx, {
							scope: run.scope,
							prepared: outcome,
							reason: "revalidation",
							next: previewPage({
								prepared: outcome,
								href: run.href,
								historyEntryKey:
									getCoreState(ctx).frame?.entryKey,
								historyState: run.historyState,
								reason: "revalidation",
							}),
							commitNowFn: () => {
								if (
									!checkStillActive() ||
									!checkNavIdle(ctx) ||
									getCoreState(ctx).lifecycle !== "ready" ||
									outcome.generation !== ctx.generation
								) {
									return undefined;
								}
								const position = readBrowserHistoryEntry();
								if (
									Result.isSuccess(position) &&
									readDestination(
										new URL(position.success.href),
									) !== readDestination(url)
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
												{
													sequence:
														outcome.readSequence,
												},
											);
											ctx.freshness =
												committedTransition.facts;
										} else if (
											getFreshnessAttempt(ctx.freshness)
												.phase === "running"
										) {
											committedTransition = failAttempt(
												ctx.freshness,
												Exit.fail(
													new RevalidationError({
														reason: "page",
														cause: outcome.error
															.error,
													}),
												),
											);
											ctx.freshness =
												committedTransition.facts;
										}
										return {
											revalidation:
												deriveRevalidationSlice({
													facts: ctx.freshness,
													current:
														getCoreState(ctx)
															.revalidation,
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
							retainCommittedFrameOutputs(ctx, {
								frame: committedFrame,
								prepared: outcome,
								generation: run.generation,
							});
							return;
						}
						if (checkScopeClosed(run.scope)) {
							finish();
							return;
						}
						switch (decision.kind) {
							case "cancelled":
								cancelRevalidation();
								return;
							case "superseded":
								finish();
								if (
									checkNavIdle(ctx) &&
									ctx.activeRevalidation === undefined
								) {
									applyFreshness(
										ctx,
										abandonAttempt(ctx.freshness),
									);
								}
								return;
							case "failure":
								if (decision.stage === "document") {
									reloadDocument(ctx, decision.cause);
								}
								return yield* Effect.fail(
									new RevalidationError({
										reason: "page",
										cause: decision.cause,
									}),
								);
						}
					}
				}
			});
		},
		(preparation) => {
			return Effect.sync(() => {
				closeScope(preparation.scope);
			});
		},
	);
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
export function checkRevalidationOptions(
	ctx: ClientCtx,
): Result.Result<void, Error> {
	const options = ctx.options.revalidateOnWindowFocus;
	if (options === undefined) {
		return Result.succeed(undefined);
	}
	const staleMillis = readFocusStaleMillis(options);
	if (Number.isFinite(staleMillis) && staleMillis >= 0) {
		return Result.succeed(undefined);
	}
	return Result.fail(
		new Error(
			`revalidateOnWindowFocus.focusRevalidateStaleMillis must be a finite number of milliseconds that is zero or more, not ${String(staleMillis)}.`,
		),
	);
}

/** Attaches scoped window focus and document visibility revalidation triggers. */
export function attachRevalidationTriggers(
	ctx: ClientCtx,
): Effect.Effect<void, never, Scope.Scope> {
	const options = ctx.options.revalidateOnWindowFocus;
	if (options === undefined) {
		return Effect.void;
	}
	const staleMillis = readFocusStaleMillis(options);
	function handleFocus(): void {
		const coreState = getCoreState(ctx);
		const frame = coreState.frame;
		if (
			frame === undefined ||
			coreState.lifecycle !== "ready" ||
			!checkNavIdle(ctx) ||
			getFreshnessAttempt(ctx.freshness).phase === "running" ||
			getFreshnessAttempt(ctx.freshness).phase === "awaiting-queries" ||
			coreState.apiEndpointCalls.some(
				(call) => call.kind === "mutation",
			) ||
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
	return Effect.all([
		onWindowFocus({
			window,
			onFocusFn: handleFocus,
			onErrorFn: (cause) => reportFailure(ctx, "listener", cause),
		}),
		onDocumentVisibilityChange({
			document,
			onVisibilityChangeFn: (visibilityState) => {
				if (visibilityState === "visible") {
					handleFocus();
				}
			},
			onErrorFn: (cause) => reportFailure(ctx, "listener", cause),
		}),
	]).pipe(Effect.asVoid);
}
