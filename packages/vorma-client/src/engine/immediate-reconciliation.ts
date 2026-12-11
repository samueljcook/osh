import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Result from "effect/Result";
import * as Scope from "effect/Scope";
import {
	PATTERN_PROTOCOL,
	TRANSITION_MODE_PROTOCOL,
} from "../protocol/contract.ts";
import type { AnyPatternMatch } from "../protocol/generated-types.ts";
import { mergeSearchInput } from "../protocol/search.ts";
import type { NavPayload, RouteRecord } from "../protocol/wire.ts";
import type { RunningLoader } from "./client-loaders.ts";
import {
	createConfirmation,
	startClientLoader,
	toKnownMatch,
} from "./client-loaders.ts";
import { commitFrame } from "./commit.ts";
import type { CommittedFrame, FrameError, RouteEntry } from "./core-state.ts";
import type { ClientCtx } from "./ctx.ts";
import { RevalidationError } from "./errors.ts";
import { reportFailure } from "./events.ts";
import {
	failAttempt,
	getFreshnessAttempt,
	satisfyDemand,
} from "./freshness.ts";
import type { HostHistoryEntry, HostStylesheetSet } from "./host.ts";
import type {
	ImmediateLayerPlan,
	ImmediateTransitionPlan,
} from "./immediate-packs.ts";
import { createLayerResources } from "./layer-resources.ts";
import { toBrowserPageError, toServerPageError } from "./page-error.ts";
import type { PreparedPage } from "./prepare.ts";
import { prepareBootPage } from "./prepare.ts";
import { readPage } from "./read-page.ts";
import { applyFreshness } from "./revalidation.ts";
import {
	recordBuildSkewAndRetire,
	retainCommittedFrameOutputs,
	retainLayerEntry,
	takePrefetchForNav,
} from "./route-cache.ts";
import { addSyncFinalizer, checkScopeClosed, closeScope } from "./runtime.ts";
import { getCoreState } from "./state.ts";
import {
	checkNavigableOrigin,
	readDestination,
	resolveHttpRedirectUrl,
} from "./targets.ts";
import type { LayerDataState } from "./types.ts";

/*
Background reconciliation for committed immediate transitions.
Runs concurrent `clientLoader`s and optional server `readPage` reconciliation
inside a cancellable Effect `Scope`, updating the live committed frame in place
without unmounting mounted layouts or views, handling redirects by replacing
the optimistic history entry, surfacing domain errors into hierarchical error
boundaries, reloading on build skew, and offering in-place `retryFn` recovery
on transport or offline errors.
*/

/** Active background reconciliation owned by the currently committed immediate frame. */
export type ActiveImmediateReconciliation = {
	readonly scope: Scope.Closeable;
	readonly destination: string;
	readonly href: string;
	readonly generation: number;
	readonly readSequence: number;
	readonly cancel: () => void;
};

/** Interrupts any active immediate reconciliation and clears it from `ctx`. */
export function cancelActiveImmediateReconciliation(ctx: ClientCtx): void {
	const active = ctx.activeImmediateReconciliation;
	if (active === undefined) {
		return;
	}
	ctx.activeImmediateReconciliation = undefined;
	closeScope(active.scope);
}

function readCurrentKeepEntry(frame: CommittedFrame): HostHistoryEntry {
	return {
		href: frame.href,
		userState: frame.historyState,
		entryKey: frame.entryKey,
		position: frame.entryPosition,
		navigationIndex: frame.entryNavigationIndex,
	};
}

function commitInPlaceUpdate(
	ctx: ClientCtx,
	input: {
		readonly baseFrame: CommittedFrame;
		readonly entries: ReadonlyArray<RouteEntry>;
		readonly records: ReadonlyArray<RouteRecord>;
		readonly error: FrameError | undefined;
		readonly head: CommittedFrame["head"];
		readonly documentAttrs: CommittedFrame["documentAttrs"];
		readonly stylesheets: HostStylesheetSet;
		readonly documentUpdate: "apply" | "skip";
		readonly readSequence: number;
		readonly preparedAt: number;
		readonly serverFailure: CommittedFrame["serverFailure"];
	},
): CommittedFrame | undefined {
	const prepared: PreparedPage = {
		kind: "prepared",
		destination: input.baseFrame.destination,
		entries: input.entries,
		error: input.error,
		head: input.head,
		documentAttrs: input.documentAttrs,
		stylesheets: input.stylesheets,
		readSequence: input.readSequence,
		generation: input.baseFrame.generation,
		preparedAt: input.preparedAt,
		historyState: input.baseFrame.historyState,
		records: input.records,
		serverFailure: input.serverFailure,
		immediatePacks: [],
	};
	const committed = commitFrame(ctx, {
		prepared,
		href: input.baseFrame.href,
		historyState: input.baseFrame.historyState,
		reason: input.baseFrame.commitReason,
		documentUpdate: input.documentUpdate,
		historyEntry: {
			kind: "keep",
			entry: readCurrentKeepEntry(input.baseFrame),
		},
		scrollIntent: undefined,
		stateFields: {},
	});
	if (Result.isFailure(committed)) {
		reportFailure(ctx, "nav", committed.failure.cause);
		return undefined;
	}
	return committed.success;
}

/**
 * Starts concurrent `clientLoader`s and background server reconciliation for
 * an immediately committed destination frame.
 */
export function startImmediateReconciliation(
	ctx: ClientCtx,
	input: {
		readonly url: URL;
		readonly historyState: unknown;
		readonly skipWorkIndicator: boolean;
		readonly plan: ImmediateTransitionPlan;
		readonly committedFrame: CommittedFrame;
	},
): void {
	cancelActiveImmediateReconciliation(ctx);

	const { url, plan, committedFrame } = input;
	const destination = readDestination(url);
	const generation = committedFrame.generation;

	// Zero-request path: ClientOnly immediate routes without clientLoaders or
	// fully fresh per-layer cache hits complete synchronously at t = 0 ms.
	if (!plan.needsServerReconciliation && !plan.needsClientLoaders) {
		retainCommittedFrameOutputs(ctx, {
			frame: committedFrame,
			generation,
		});
		applyFreshness(
			ctx,
			satisfyDemand(ctx.freshness, {
				sequence: committedFrame.readSequence,
			}),
		);
		return;
	}

	const scope = Scope.forkUnsafe(ctx.scope, "sequential");
	const reconciliation: ActiveImmediateReconciliation = {
		scope,
		destination,
		href: url.href,
		generation,
		readSequence: committedFrame.readSequence,
		cancel: () => {
			if (ctx.activeImmediateReconciliation === reconciliation) {
				ctx.activeImmediateReconciliation = undefined;
			}
			closeScope(scope);
		},
	};
	ctx.activeImmediateReconciliation = reconciliation;

	function checkStillActive(): boolean {
		const core = getCoreState(ctx);
		return (
			!checkScopeClosed(scope) &&
			ctx.activeImmediateReconciliation === reconciliation &&
			core.lifecycle === "ready" &&
			core.frame !== undefined &&
			core.frame.destination === destination &&
			ctx.generation === generation
		);
	}

	const confirmation = createConfirmation();
	const runningLoaders = new Map<number, RunningLoader>();
	let serverSettled = !plan.needsServerReconciliation;
	let serverFailed = false;
	const pendingClientPositions = new Set<number>();
	const failedClientPositions = new Set<number>();
	let activeServerScope: Scope.Closeable | undefined;
	let usedPrefetchAdoption = false;

	function retainSettledLayer(positionIndex: number): void {
		const frame = getCoreState(ctx).frame;
		if (frame === undefined || frame.error !== undefined) {
			return;
		}
		const entry = frame.entries[positionIndex];
		const record = frame.records[positionIndex];
		if (entry === undefined) {
			return;
		}
		retainLayerEntry(ctx, {
			entry,
			record,
			destination: frame.destination,
			historyState: frame.historyState,
			preparedAt: frame.preparedAt,
			readSequence: frame.readSequence,
			generation: frame.generation,
		});
	}

	function checkAndFinalizeIfDone(): void {
		if (!checkStillActive()) {
			return;
		}
		if (
			serverSettled &&
			!serverFailed &&
			pendingClientPositions.size === 0 &&
			failedClientPositions.size === 0
		) {
			const frame = getCoreState(ctx).frame;
			if (frame !== undefined && frame.error === undefined) {
				retainCommittedFrameOutputs(ctx, {
					frame,
					generation,
				});
			}
			if (ctx.activeImmediateReconciliation === reconciliation) {
				ctx.activeImmediateReconciliation = undefined;
			}
			closeScope(scope);
		}
	}

	const knownSummaries = plan.prepared.records.map((record) =>
		toKnownMatch(record, url.searchParams),
	);

	function launchLayerClientLoader(
		layerPlan: ImmediateLayerPlan,
		isRetry: boolean,
	): void {
		if (layerPlan.view?.clientLoader === undefined || !checkStillActive()) {
			return;
		}
		const previousLoader = runningLoaders.get(layerPlan.positionIndex);
		if (previousLoader !== undefined) {
			closeScope(previousLoader.scope);
			runningLoaders.delete(layerPlan.positionIndex);
		}
		failedClientPositions.delete(layerPlan.positionIndex);
		pendingClientPositions.add(layerPlan.positionIndex);

		const reuseMountedScope = !isRetry && !layerPlan.seededFromStaleCache;
		const loader = startClientLoader({
			runtime: ctx.runtime,
			view: layerPlan.view,
			positionIndex: layerPlan.positionIndex,
			href: url.href,
			params: url.searchParams,
			historyState: input.historyState,
			match: toKnownMatch(layerPlan.record, url.searchParams),
			known: knownSummaries,
			confirmation,
			parentScope: scope,
			outputParentScope: ctx.outputResourceScope,
			retainedResources: ctx.retainedResources,
			layerResources: reuseMountedScope
				? layerPlan.entry.layerResources
				: undefined,
			onCleanupErrorFn: (cause) => {
				reportFailure(ctx, "client-output-cleanup", cause);
			},
		});
		runningLoaders.set(layerPlan.positionIndex, loader);

		ctx.runtime.forkInScope(
			scope,
			Effect.map(loader.outcome, (outcome) => {
				if (
					!checkStillActive() ||
					runningLoaders.get(layerPlan.positionIndex) !== loader
				) {
					return;
				}
				runningLoaders.delete(layerPlan.positionIndex);
				pendingClientPositions.delete(layerPlan.positionIndex);
				const liveFrame = getCoreState(ctx).frame;
				if (liveFrame === undefined || liveFrame.error !== undefined) {
					return;
				}
				const currentEntry = liveFrame.entries[layerPlan.positionIndex];
				if (
					currentEntry === undefined ||
					currentEntry.match.pattern !== layerPlan.route.pattern
				) {
					return;
				}
				if (outcome.kind === "no-result") {
					return;
				}
				if (outcome.kind === "success") {
					const readyClientState: LayerDataState<unknown> = {
						kind: "ready",
						data: outcome.value,
						revalidating: false,
					};
					const nextEntries = liveFrame.entries.map((entry, idx) => {
						if (idx !== layerPlan.positionIndex) {
							return entry;
						}
						return {
							...entry,
							match: {
								...entry.match,
								clientOutput: readyClientState,
							} as AnyPatternMatch,
							layerResources: loader.layerResources,
						};
					});
					const updated = commitInPlaceUpdate(ctx, {
						baseFrame: liveFrame,
						entries: nextEntries,
						records: liveFrame.records,
						error: undefined,
						head: liveFrame.head,
						documentAttrs: liveFrame.documentAttrs,
						stylesheets: liveFrame.stylesheets,
						documentUpdate: "skip",
						readSequence: liveFrame.readSequence,
						preparedAt: ctx.runtime.monotonicTimeMillis(),
						serverFailure: liveFrame.serverFailure,
					});
					if (updated !== undefined) {
						retainSettledLayer(layerPlan.positionIndex);
					}
					checkAndFinalizeIfDone();
					return;
				}

				// Client loader failed on an immediate route: update clientOutput in place with retryFn.
				failedClientPositions.add(layerPlan.positionIndex);
				reportFailure(ctx, "client-loader", outcome.cause);
				const errorObj = toBrowserPageError({
					kind: "client-loader-failure",
					pattern: layerPlan.route.pattern,
					cause: outcome.cause,
				});
				function retryClientFn(): void {
					if (!checkStillActive()) {
						return;
					}
					const frameNow = getCoreState(ctx).frame;
					if (frameNow === undefined) {
						return;
					}
					const resetEntries = frameNow.entries.map((entry, idx) => {
						if (idx !== layerPlan.positionIndex) {
							return entry;
						}
						return {
							...entry,
							match: {
								...entry.match,
								clientOutput: { kind: "pending" },
							} as AnyPatternMatch,
						};
					});
					commitInPlaceUpdate(ctx, {
						baseFrame: frameNow,
						entries: resetEntries,
						records: frameNow.records,
						error: undefined,
						head: frameNow.head,
						documentAttrs: frameNow.documentAttrs,
						stylesheets: frameNow.stylesheets,
						documentUpdate: "skip",
						readSequence: frameNow.readSequence,
						preparedAt: frameNow.preparedAt,
						serverFailure: frameNow.serverFailure,
					});
					launchLayerClientLoader(layerPlan, true);
				}
				const errorState: LayerDataState<unknown> = {
					kind: "error",
					error: errorObj,
					retryFn: retryClientFn,
				};
				const nextEntries = liveFrame.entries.map((entry, idx) => {
					if (idx !== layerPlan.positionIndex) {
						return entry;
					}
					return {
						...entry,
						match: {
							...entry.match,
							clientOutput: errorState,
						} as AnyPatternMatch,
					};
				});
				commitInPlaceUpdate(ctx, {
					baseFrame: liveFrame,
					entries: nextEntries,
					records: liveFrame.records,
					error: undefined,
					head: liveFrame.head,
					documentAttrs: liveFrame.documentAttrs,
					stylesheets: liveFrame.stylesheets,
					documentUpdate: "skip",
					readSequence: liveFrame.readSequence,
					preparedAt: liveFrame.preparedAt,
					serverFailure: liveFrame.serverFailure,
				});
			}),
		);
	}

	function handleServerPayload(
		payload: NavPayload,
		readSequence: number,
		attemptScope: Scope.Closeable,
	): Effect.Effect<void> {
		return Effect.gen(function* () {
			if (!checkStillActive()) {
				return;
			}
			confirmation.confirm(payload.routes);
			const isNotFoundView =
				payload.failure === undefined &&
				payload.routes.at(-1)?.pattern ===
					PATTERN_PROTOCOL.notFoundPattern;

			const preparedCss = yield* Scope.provide(
				ctx.host.prepareStylesheets(payload.cssBundles),
				attemptScope,
			);
			ctx.host.preloadModules(payload.modulePreloadUrls);
			yield* preparedCss.ready;
			if (!checkStillActive()) {
				return;
			}

			// Dedicated NotFoundView returned by server: mount NotFoundView cleanly.
			if (isNotFoundView) {
				const liveFrame = getCoreState(ctx).frame;
				if (liveFrame === undefined) {
					return;
				}
				const preparedNotFound = yield* prepareBootPage(ctx, {
					records: payload.routes,
					serverFailure: undefined,
					immediatePacks: payload.immediatePacks,
					url,
					historyState: input.historyState,
					head: payload.head,
					documentAttrs: payload.documentAttrs,
					stylesheets: preparedCss.stylesheets,
					scope: attemptScope,
				});
				if (
					!checkStillActive() ||
					preparedNotFound.kind !== "prepared"
				) {
					return;
				}
				const committed = commitFrame(ctx, {
					prepared: preparedNotFound,
					href: liveFrame.href,
					historyState: liveFrame.historyState,
					reason: liveFrame.commitReason,
					documentUpdate: "apply",
					historyEntry: {
						kind: "keep",
						entry: readCurrentKeepEntry(liveFrame),
					},
					scrollIntent: undefined,
					stateFields: {},
				});
				if (Result.isFailure(committed)) {
					reportFailure(ctx, "nav", committed.failure.cause);
				}
				reconciliation.cancel();
				return;
			}

			// Declared domain error, rejection, or undeclared server failure: transition
			// the failing layer cleanly into its hierarchical error boundary.
			if (payload.failure !== undefined) {
				const failurePos = payload.failure.positionIndex;
				for (const [pos, loader] of runningLoaders) {
					if (pos >= failurePos) {
						closeScope(loader.scope);
						runningLoaders.delete(pos);
						pendingClientPositions.delete(pos);
					}
				}
				const liveFrame = getCoreState(ctx).frame;
				if (liveFrame === undefined) {
					return;
				}
				const survivingEntries = payload.routes.map((record, index) => {
					const existing = liveFrame.entries[index];
					if (
						existing !== undefined &&
						existing.match.pattern === record.pattern
					) {
						return existing;
					}
					const rawServerValue =
						record.loaderOutput.kind === "present"
							? record.loaderOutput.value
							: undefined;
					const isImmediate =
						record.transitionMode ===
						TRANSITION_MODE_PROTOCOL.immediate;
					return {
						match: {
							pattern: record.pattern,
							params: record.params,
							splatValues: record.splatValues,
							input: mergeSearchInput({
								serverInput: record.searchInput,
								clientOnlySearchShape:
									record.clientOnlySearchShape,
								params: url.searchParams,
							}),
							serverOutput: isImmediate
								? record.hasServerLoader
									? {
											kind: "ready",
											data: rawServerValue,
											revalidating: false,
										}
									: undefined
								: rawServerValue,
							clientOutput: undefined,
						} as AnyPatternMatch,
						view: existing?.view,
						layerResources:
							existing?.layerResources ??
							createLayerResources({
								documentScope: ctx.outputResourceScope,
								retainedResources: ctx.retainedResources,
								onCleanupErrorFn: (cause) => {
									reportFailure(
										ctx,
										"client-output-cleanup",
										cause,
									);
								},
							}),
					};
				});
				const frameError: FrameError = {
					positionIndex: failurePos,
					pattern: liveFrame.entries[failurePos]?.match.pattern,
					error: toServerPageError(payload.failure),
				};
				commitInPlaceUpdate(ctx, {
					baseFrame: liveFrame,
					entries: survivingEntries,
					records: payload.routes,
					error: frameError,
					head: payload.head,
					documentAttrs: payload.documentAttrs,
					stylesheets: preparedCss.stylesheets,
					documentUpdate: "apply",
					readSequence,
					preparedAt: ctx.runtime.monotonicTimeMillis(),
					serverFailure: payload.failure,
				});
				if (getFreshnessAttempt(ctx.freshness).phase === "running") {
					applyFreshness(
						ctx,
						failAttempt(
							ctx.freshness,
							Exit.fail(
								new RevalidationError({
									reason: "page",
									cause: frameError.error,
								}),
							),
						),
					);
				}
				reconciliation.cancel();
				return;
			}

			// Ok: reconcile server outputs, head, document attributes, and stylesheets
			// in place without unmounting the mounted views.
			const liveFrame = getCoreState(ctx).frame;
			if (liveFrame === undefined) {
				return;
			}
			const nextEntries: Array<RouteEntry> = [];
			for (let index = 0; index < payload.routes.length; index += 1) {
				const record = payload.routes[index]!;
				const existing = liveFrame.entries[index];
				const isImmediate =
					record.transitionMode ===
					TRANSITION_MODE_PROTOCOL.immediate;
				const rawServerValue =
					record.loaderOutput.kind === "present"
						? record.loaderOutput.value
						: undefined;
				const nextServerOutput = isImmediate
					? record.hasServerLoader
						? ({
								kind: "ready",
								data: rawServerValue,
								revalidating: false,
							} satisfies LayerDataState<unknown>)
						: undefined
					: rawServerValue;
				const mergedInput = mergeSearchInput({
					serverInput: record.searchInput,
					clientOnlySearchShape: record.clientOnlySearchShape,
					params: url.searchParams,
				});
				if (
					existing !== undefined &&
					existing.match.pattern === record.pattern
				) {
					nextEntries.push({
						match: {
							pattern: record.pattern,
							params: record.params,
							splatValues: record.splatValues,
							input: mergedInput,
							serverOutput: nextServerOutput,
							clientOutput: existing.match.clientOutput,
						} as AnyPatternMatch,
						view: existing.view,
						layerResources: existing.layerResources,
					});
				} else {
					const fallbackView =
						ctx.immediatePacks.resolveResidentPackView(
							record.pattern,
						) ??
						ctx.host.resolveResidentView?.({
							pattern: record.pattern,
							url: record.moduleUrl,
						});
					nextEntries.push({
						match: {
							pattern: record.pattern,
							params: record.params,
							splatValues: record.splatValues,
							input: mergedInput,
							serverOutput: nextServerOutput,
							clientOutput: undefined,
						} as AnyPatternMatch,
						view: fallbackView,
						layerResources: createLayerResources({
							documentScope: ctx.outputResourceScope,
							retainedResources: ctx.retainedResources,
							onCleanupErrorFn: (cause) => {
								reportFailure(
									ctx,
									"client-output-cleanup",
									cause,
								);
							},
						}),
					});
				}
			}

			const updatedFrame = commitInPlaceUpdate(ctx, {
				baseFrame: liveFrame,
				entries: nextEntries,
				records: payload.routes,
				error: undefined,
				head: payload.head,
				documentAttrs: payload.documentAttrs,
				stylesheets: preparedCss.stylesheets,
				documentUpdate: "apply",
				readSequence,
				preparedAt: ctx.runtime.monotonicTimeMillis(),
				serverFailure: undefined,
			});
			if (updatedFrame !== undefined) {
				ctx.immediatePacks.registerServerPacks(
					ctx,
					payload.immediatePacks,
				);
				ctx.loaders.recordConfirmedChain({
					url,
					positions: payload.routes.map((record, index) => {
						return {
							record,
							view: updatedFrame.entries[index]?.view,
						};
					}),
				});
				serverSettled = true;
				serverFailed = false;
				for (const layerPlan of plan.layers) {
					retainSettledLayer(layerPlan.positionIndex);
				}
				applyFreshness(
					ctx,
					satisfyDemand(ctx.freshness, { sequence: readSequence }),
				);
				checkAndFinalizeIfDone();
			}
		});
	}

	function handleServerTransportFailure(cause: unknown): void {
		if (!checkStillActive()) {
			return;
		}
		serverFailed = true;
		serverSettled = false;
		reportFailure(ctx, "nav", cause);
		const liveFrame = getCoreState(ctx).frame;
		if (liveFrame === undefined) {
			return;
		}
		function retryServerFn(): void {
			if (!checkStillActive()) {
				return;
			}
			const frameNow = getCoreState(ctx).frame;
			if (frameNow === undefined) {
				return;
			}
			serverFailed = false;
			serverSettled = false;
			const pendingEntries = frameNow.entries.map((entry, idx) => {
				const layerPlan = plan.layers.find(
					(candidate) => candidate.positionIndex === idx,
				);
				if (
					layerPlan === undefined ||
					!layerPlan.needsServerReconciliation
				) {
					return entry;
				}
				const resetState: LayerDataState<unknown> = { kind: "pending" };
				return {
					...entry,
					match: {
						...entry.match,
						serverOutput: resetState,
					} as AnyPatternMatch,
				};
			});
			commitInPlaceUpdate(ctx, {
				baseFrame: frameNow,
				entries: pendingEntries,
				records: frameNow.records,
				error: undefined,
				head: frameNow.head,
				documentAttrs: frameNow.documentAttrs,
				stylesheets: frameNow.stylesheets,
				documentUpdate: "skip",
				readSequence: frameNow.readSequence,
				preparedAt: frameNow.preparedAt,
				serverFailure: undefined,
			});
			launchServerReconciliation();
		}
		const nextEntries = liveFrame.entries.map((entry, idx) => {
			const layerPlan = plan.layers.find(
				(candidate) => candidate.positionIndex === idx,
			);
			if (
				layerPlan === undefined ||
				!layerPlan.needsServerReconciliation
			) {
				return entry;
			}
			const transportError = toBrowserPageError({
				kind: "transport-failure",
				pattern: layerPlan.route.pattern,
				cause,
			});
			const errorState: LayerDataState<unknown> = {
				kind: "error",
				error: transportError,
				retryFn: retryServerFn,
			};
			return {
				...entry,
				match: {
					...entry.match,
					serverOutput: errorState,
				} as AnyPatternMatch,
			};
		});
		commitInPlaceUpdate(ctx, {
			baseFrame: liveFrame,
			entries: nextEntries,
			records: liveFrame.records,
			error: undefined,
			head: liveFrame.head,
			documentAttrs: liveFrame.documentAttrs,
			stylesheets: liveFrame.stylesheets,
			documentUpdate: "skip",
			readSequence: liveFrame.readSequence,
			preparedAt: liveFrame.preparedAt,
			serverFailure: undefined,
		});
	}

	function launchServerReconciliation(): void {
		if (!checkStillActive()) {
			return;
		}
		if (activeServerScope !== undefined) {
			closeScope(activeServerScope);
		}
		const attemptScope = Scope.forkUnsafe(scope, "sequential");
		activeServerScope = attemptScope;

		// On the first attempt, adopt an already-running destination prefetch if one exists.
		const adopted = !usedPrefetchAdoption
			? takePrefetchForNav(ctx, destination)
			: undefined;
		usedPrefetchAdoption = true;

		if (adopted !== undefined) {
			addSyncFinalizer(attemptScope, () => {
				closeScope(adopted.preparation.scope);
			});
			ctx.runtime.forkInScope(
				attemptScope,
				Effect.gen(function* () {
					const outcome = yield* adopted.preparation.outcome;
					if (!checkStillActive()) {
						return;
					}
					switch (outcome.kind) {
						case "prepared": {
							const payload: NavPayload = {
								routes: outcome.records,
								failure: outcome.serverFailure,
								immediatePacks: outcome.immediatePacks,
								head: outcome.head,
								documentAttrs: outcome.documentAttrs,
								modulePreloadUrls: [],
								cssBundles: outcome.stylesheets.bundles,
							};
							yield* handleServerPayload(
								payload,
								outcome.readSequence,
								attemptScope,
							);
							return;
						}
						case "redirect": {
							reconciliation.cancel();
							const target = resolveHttpRedirectUrl({
								location: outcome.location,
								baseUrl: outcome.baseUrl,
								fragmentSourceHref: url.href,
							});
							if (Result.isFailure(target)) {
								reportFailure(ctx, "nav", target.failure);
								return;
							}
							if (
								!checkNavigableOrigin(
									target.success,
									ctx.host.getCurrentHref(),
								)
							) {
								ctx.host.leaveDocument({
									load: {
										kind: "replace",
										href: target.success.href,
									},
								});
								return;
							}
							ctx.runtime.forkInScope(
								ctx.scope,
								ctx
									.startRedirectNav({
										href: target.success.href,
										skipWorkIndicator:
											input.skipWorkIndicator,
										read: "own",
									})
									.pipe(Effect.ignore),
							);
							return;
						}
						case "build-skew":
							reconciliation.cancel();
							recordBuildSkewAndRetire(ctx, outcome.skew);
							ctx.host.leaveDocument({
								load: { kind: "replace", href: url.href },
							});
							return;
						case "document":
							reconciliation.cancel();
							ctx.host.leaveDocument({
								load: { kind: "replace", href: url.href },
							});
							return;
						case "failure":
							handleServerTransportFailure(outcome.cause);
							return;
						case "invalidated-prefetch":
							launchServerReconciliation();
							return;
						case "aborted":
							return;
					}
				}),
			);
			return;
		}

		ctx.runtime.forkInScope(
			attemptScope,
			Effect.gen(function* () {
				const readSequence = ++ctx.lastSequence;
				const result = yield* readPage(ctx, {
					url,
					requestKind: "nav",
				});
				if (!checkStillActive()) {
					return;
				}
				switch (result.kind) {
					case "payload":
						yield* handleServerPayload(
							result.payload,
							readSequence,
							attemptScope,
						);
						return;
					case "redirect": {
						reconciliation.cancel();
						const target = resolveHttpRedirectUrl({
							location: result.location,
							baseUrl: result.baseUrl,
							fragmentSourceHref: url.href,
						});
						if (Result.isFailure(target)) {
							reportFailure(ctx, "nav", target.failure);
							return;
						}
						if (
							!checkNavigableOrigin(
								target.success,
								ctx.host.getCurrentHref(),
							)
						) {
							ctx.host.leaveDocument({
								load: {
									kind: "replace",
									href: target.success.href,
								},
							});
							return;
						}
						// Replace the optimistic history entry so Back does not loop.
						ctx.runtime.forkInScope(
							ctx.scope,
							ctx
								.startRedirectNav({
									href: target.success.href,
									skipWorkIndicator: input.skipWorkIndicator,
									read: "own",
								})
								.pipe(Effect.ignore),
						);
						return;
					}
					case "build-skew":
						reconciliation.cancel();
						recordBuildSkewAndRetire(ctx, result.skew);
						ctx.host.leaveDocument({
							load: { kind: "replace", href: url.href },
						});
						return;
					case "document":
						reconciliation.cancel();
						ctx.host.leaveDocument({
							load: { kind: "replace", href: url.href },
						});
						return;
					case "failure":
						handleServerTransportFailure(result.cause);
						return;
				}
			}),
		);
	}

	// Start clientLoaders at t = 0 ms inside each entering layer's Scope.
	for (const layerPlan of plan.layers) {
		if (layerPlan.needsClientLoader) {
			launchLayerClientLoader(layerPlan, false);
		}
	}

	if (plan.needsServerReconciliation) {
		launchServerReconciliation();
	} else {
		// ClientOnly immediate route: confirm local records immediately so clientLoaders
		// reading `ctx.serverOutput` or `ctx.serverConfirmedPatternMatches` never hang.
		confirmation.confirm(plan.prepared.records);
	}
}
