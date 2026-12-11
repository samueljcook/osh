import * as Cause from "effect/Cause";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Option from "effect/Option";
import * as Result from "effect/Result";
import * as Scope from "effect/Scope";
import type { CompiledNestedPattern } from "primitives-ts/path-matcher";
import { PATTERN_PROTOCOL } from "../protocol/contract.ts";
import { canonicalizeRequestPath } from "../protocol/path.ts";
import type { SearchObjectShape, SearchShape } from "../protocol/search.ts";
import { mergeSearchInput, parseSearch } from "../protocol/search.ts";
import type { RouteRecord } from "../protocol/wire.ts";
import type { KeyedResourceRecord, LayerResources } from "./layer-resources.ts";
import { createLayerResources } from "./layer-resources.ts";
import type {
	createLearnedMatcher,
	LearnedMatcher,
} from "./learned-matching.ts";
import type { ClientRuntime } from "./runtime.ts";
import { addSyncFinalizer, closeScope } from "./runtime.ts";
import type { PatternMatchSummary } from "./types.ts";
import type { ClientLoaderCtx, RendererNeutralViewDef } from "./views.ts";

/*
Client loaders can start before server confirmation for a recently confirmed
dynamic path or for the static prefix of a complete match against registrations
from visited pages. The registry contains only server-issued route records for
the loaded build and lasts for this document's lifetime. Early starts require
the matching module, which loads after the first page commits.
*/

const CONFIRMED_DYNAMIC_PATH_CAPACITY = 4_096;

type LearnedMatching = {
	readonly createLearnedMatcher: typeof createLearnedMatcher;
};

/** What a record taught the registry about one pattern; one entry per pattern for the document's life. */
type PatternFacts = {
	readonly pattern: string;
	readonly positionIndex: number;
	readonly compiled: CompiledNestedPattern | undefined;
	/** Every segment is static or the index; a static match is the branch that the server's tree also takes. */
	readonly isStatic: boolean;
	readonly searchShape: SearchShape | undefined;
	readonly clientOnlySearchShape: SearchObjectShape | undefined;
	readonly staticAncestors: ReadonlyArray<PatternFacts>;
	view: RendererNeutralViewDef | undefined;
};

type ProvenMatch = {
	readonly positionIndex: number;
	readonly pattern: string;
	readonly params: Readonly<Record<string, string>>;
	readonly splatValues: ReadonlyArray<string>;
	readonly facts: PatternFacts;
};

type EligibleMatch = {
	readonly positionIndex: number;
	readonly match: PatternMatchSummary;
	readonly view: RendererNeutralViewDef | undefined;
};

function checkPatternStatic(record: RouteRecord): boolean {
	if (record.compiledPattern !== undefined) {
		return record.compiledPattern.segments.every((segment) => {
			return segment.kind === "static" || segment.kind === "index";
		});
	}
	return (
		Object.keys(record.params).length === 0 &&
		record.splatValues.length === 0 &&
		!record.pattern.split("/").some((segment) => {
			return (
				segment.startsWith(PATTERN_PROTOCOL.dynamicParamPrefix) ||
				segment === PATTERN_PROTOCOL.splatSegment
			);
		})
	);
}

export type ClientLoaderRegistry = {
	/** Records the chain that the server confirmed for a URL. */
	readonly recordConfirmedChain: (input: {
		readonly url: URL;
		readonly positions: ReadonlyArray<{
			readonly record: RouteRecord;
			readonly view: RendererNeutralViewDef | undefined;
		}>;
	}) => void;
	readonly installMatching: (matching: LearnedMatching) => void;
	/** Discards cached confirmed paths after session or client-data invalidation. */
	readonly clearConfirmedPaths: () => void;
	/** The proven chain prefix for `url`, with each position's search input parsed but not validated. */
	readonly findEligibleMatches: (url: URL) => ReadonlyArray<EligibleMatch>;
};

export function createClientLoaderRegistry(
	reportMatchingFailure: (cause: unknown) => void,
): ClientLoaderRegistry {
	const facts = new Map<string, PatternFacts>();
	const confirmedPaths = new Map<string, ReadonlyArray<ProvenMatch>>();
	type MatchingState =
		| { readonly kind: "uninstalled" }
		| { readonly kind: "dirty"; readonly implementation: LearnedMatching }
		| {
				readonly kind: "ready";
				readonly implementation: LearnedMatching;
				readonly matcher: LearnedMatcher<PatternFacts>;
		  }
		/** The learned patterns occupy one matching position twice; a new pattern makes the state dirty again. */
		| {
				readonly kind: "unmatchable";
				readonly implementation: LearnedMatching;
		  };
	let matching: MatchingState = { kind: "uninstalled" };

	function invalidateMatcher(): void {
		if (matching.kind !== "uninstalled") {
			matching = {
				kind: "dirty",
				implementation: matching.implementation,
			};
		}
	}

	function getMatcher(): LearnedMatcher<PatternFacts> | null {
		if (
			matching.kind === "uninstalled" ||
			matching.kind === "unmatchable"
		) {
			return null;
		}
		if (matching.kind === "dirty") {
			const compiledEntries = [...facts.values()].flatMap((own) => {
				return own.compiled === undefined
					? []
					: [{ pattern: own.compiled, value: own }];
			});
			const created =
				matching.implementation.createLearnedMatcher(compiledEntries);
			if (Result.isFailure(created)) {
				matching = {
					kind: "unmatchable",
					implementation: matching.implementation,
				};
				reportMatchingFailure(created.failure);
				return null;
			}
			matching = {
				kind: "ready",
				implementation: matching.implementation,
				matcher: created.success,
			};
		}
		return matching.matcher;
	}

	function matchLearned(path: string): ReadonlyArray<ProvenMatch> | null {
		const chain = getMatcher()?.matchPath(path) ?? null;
		if (chain === null) {
			return null;
		}
		return chain.map((match) => {
			return {
				positionIndex: match.value.positionIndex,
				pattern: match.value.pattern,
				params: match.params,
				splatValues: match.splatValues,
				facts: match.value,
			};
		});
	}

	function selectStaticPrefix(
		chain: ReadonlyArray<ProvenMatch>,
	): ReadonlyArray<ProvenMatch> {
		const end = chain.findIndex((match) => !match.facts.isStatic);
		const prefix = end === -1 ? chain : chain.slice(0, end);
		const deepest = prefix.at(-1);
		if (deepest === undefined) {
			return [];
		}
		const byPosition = new Map<number, ProvenMatch>();
		for (const ancestor of deepest.facts.staticAncestors) {
			byPosition.set(ancestor.positionIndex, {
				positionIndex: ancestor.positionIndex,
				pattern: ancestor.pattern,
				params: {},
				splatValues: [],
				facts: ancestor,
			});
		}
		for (const match of prefix) {
			byPosition.set(match.positionIndex, match);
		}
		return [...byPosition.values()].sort(
			(left, right) => left.positionIndex - right.positionIndex,
		);
	}

	/** The chain that the registry can prove for `path`: the confirmed chain while the learned patterns agree with it, else the static prefix of a learned match. */
	function proveChain(path: string): ReadonlyArray<ProvenMatch> {
		const learned = matchLearned(path);
		const confirmed = confirmedPaths.get(path);
		if (confirmed !== undefined) {
			const confirmedCompiled = confirmed.filter(
				(match) => match.facts.compiled !== undefined,
			);
			const agrees =
				learned === null ||
				(learned.length === confirmedCompiled.length &&
					learned.every((match, index) => {
						return (
							confirmedCompiled[index]?.pattern === match.pattern
						);
					}));
			if (agrees) {
				confirmedPaths.delete(path);
				confirmedPaths.set(path, confirmed);
				return confirmed;
			}
			confirmedPaths.delete(path);
		}
		return learned === null ? [] : selectStaticPrefix(learned);
	}

	function recordConfirmedPath(
		path: string,
		matches: ReadonlyArray<ProvenMatch>,
	): void {
		confirmedPaths.delete(path);
		const firstDynamicIndex = matches.findIndex(
			(match) => !match.facts.isStatic,
		);
		if (firstDynamicIndex === -1) {
			return;
		}
		const enablesAdditionalLoader = matches.some((match, index) => {
			return (
				index >= firstDynamicIndex &&
				match.facts.view?.clientLoader !== undefined
			);
		});
		if (!enablesAdditionalLoader) {
			return;
		}
		confirmedPaths.set(path, matches);
		if (confirmedPaths.size <= CONFIRMED_DYNAMIC_PATH_CAPACITY) {
			return;
		}
		for (const leastRecentlyUsedPath of confirmedPaths.keys()) {
			confirmedPaths.delete(leastRecentlyUsedPath);
			break;
		}
	}

	return {
		recordConfirmedChain: ({ url, positions }) => {
			const proven: Array<ProvenMatch> = [];
			const ancestorsSoFar: Array<PatternFacts> = [];
			let hasNotFoundPosition = false;
			for (const [
				positionIndex,
				{ record, view },
			] of positions.entries()) {
				if (record.pattern === PATTERN_PROTOCOL.notFoundPattern) {
					hasNotFoundPosition = true;
					continue;
				}
				const isStatic = checkPatternStatic(record);
				let own = facts.get(record.pattern);
				if (own === undefined) {
					own = {
						pattern: record.pattern,
						positionIndex,
						compiled: record.compiledPattern,
						isStatic,
						searchShape: record.searchShape,
						clientOnlySearchShape: record.clientOnlySearchShape,
						staticAncestors: isStatic ? ancestorsSoFar.slice() : [],
						view,
					};
					facts.set(record.pattern, own);
					if (record.compiledPattern !== undefined) {
						invalidateMatcher();
					}
				} else if (
					own.compiled === undefined &&
					record.compiledPattern !== undefined
				) {
					own = {
						...own,
						compiled: record.compiledPattern,
						view: own.view ?? view,
					};
					facts.set(record.pattern, own);
					invalidateMatcher();
				}
				ancestorsSoFar.push(own);
				proven.push({
					positionIndex,
					pattern: record.pattern,
					params: record.params,
					splatValues: record.splatValues,
					facts: own,
				});
			}
			if (hasNotFoundPosition) {
				return;
			}
			const path = canonicalizeRequestPath(url.pathname);
			if (Result.isSuccess(path)) {
				recordConfirmedPath(path.success, proven);
			}
		},
		installMatching: (installed) => {
			matching = { kind: "dirty", implementation: installed };
		},
		clearConfirmedPaths: () => {
			confirmedPaths.clear();
		},
		findEligibleMatches: (url) => {
			if (matching.kind === "uninstalled") {
				return [];
			}
			const path = canonicalizeRequestPath(url.pathname);
			if (Result.isFailure(path)) {
				return [];
			}
			const proved = Result.try(() => proveChain(path.success));
			if (Result.isFailure(proved)) {
				reportMatchingFailure(proved.failure);
				return [];
			}
			const eligible: Array<EligibleMatch> = [];
			for (const match of proved.success) {
				let serverInput:
					| { readonly kind: "absent" }
					| { readonly kind: "present"; readonly value: unknown } = {
					kind: "absent",
				};
				if (match.facts.searchShape !== undefined) {
					// The parser refuses input that the contract does not describe.
					const parsed = parseSearch({
						shape: match.facts.searchShape,
						params: url.searchParams,
					});
					if (Result.isFailure(parsed)) {
						break;
					}
					serverInput = { kind: "present", value: parsed.success };
				}
				const input = mergeSearchInput({
					serverInput,
					clientOnlySearchShape: match.facts.clientOnlySearchShape,
					params: url.searchParams,
				});
				eligible.push({
					positionIndex: match.positionIndex,
					match: {
						pattern: match.pattern,
						params: match.params,
						splatValues: match.splatValues,
						input,
					},
					view: match.facts.view,
				});
			}
			return eligible;
		},
	};
}

/** The one server result that every client loader of a candidate selects from. */
export type Confirmation = {
	readonly records: Deferred.Deferred<ReadonlyArray<RouteRecord>>;
	readonly confirm: (records: ReadonlyArray<RouteRecord>) => void;
};

export function createConfirmation(): Confirmation {
	const records = Deferred.makeUnsafe<ReadonlyArray<RouteRecord>>();
	return {
		records,
		confirm: (confirmed) => {
			Deferred.doneUnsafe(records, Effect.succeed(confirmed));
		},
	};
}

export function toKnownMatch(
	record: RouteRecord,
	params: URLSearchParams,
): PatternMatchSummary {
	return {
		pattern: record.pattern,
		params: record.params,
		splatValues: record.splatValues,
		input: mergeSearchInput({
			serverInput: record.searchInput,
			clientOnlySearchShape: record.clientOnlySearchShape,
			params,
		}),
	};
}

export type LoaderOutcome =
	| { readonly kind: "success"; readonly value: unknown }
	| { readonly kind: "failure"; readonly cause: unknown }
	/** The loader's work was cancelled, so it says nothing about the page. */
	| { readonly kind: "no-result" };

export type RunningLoader = {
	readonly positionIndex: number;
	readonly pattern: string;
	readonly scope: Scope.Closeable;
	readonly outcome: Effect.Effect<LoaderOutcome>;
	readonly layerResources: LayerResources;
};

/**
 * Starts one client loader, joined to its candidate's server confirmation. The
 * loader's scope is a child of `parentScope`; closing it interrupts the loader's
 * fiber and makes its outcome `no-result`.
 */
export function startClientLoader(input: {
	readonly runtime: ClientRuntime;
	readonly view: RendererNeutralViewDef;
	readonly positionIndex: number;
	readonly href: string;
	readonly params: URLSearchParams;
	readonly historyState: unknown;
	readonly match: PatternMatchSummary;
	readonly known: ReadonlyArray<PatternMatchSummary>;
	readonly confirmation: Confirmation;
	readonly parentScope: Scope.Closeable;
	readonly outputParentScope: Scope.Closeable;
	readonly retainedResources: Map<string, KeyedResourceRecord>;
	readonly layerResources?: LayerResources | undefined;
	readonly onCleanupErrorFn: (cause: unknown) => void;
	readonly onFailureFn?: () => void;
}): RunningLoader {
	const { match, positionIndex } = input;
	const recordsEffect = Deferred.await(input.confirmation.records);
	const context = {
		href: input.href,
		historyState: input.historyState,
		pattern: match.pattern,
		params: match.params,
		splatValues: match.splatValues,
		input: match.input,
		knownPatternMatches: input.known,
		serverConfirmedPatternMatches: Effect.map(recordsEffect, (records) =>
			records.map((record) => toKnownMatch(record, input.params)),
		),
		serverOutput: Effect.flatMap(recordsEffect, (records) => {
			const record = records[positionIndex];
			// A position that the server did not confirm is interrupted by reconciliation.
			if (record?.pattern !== match.pattern) {
				return Effect.never;
			}
			return Effect.succeed(
				record.loaderOutput.kind === "present"
					? record.loaderOutput.value
					: undefined,
			);
		}),
		getServerOutput: (pattern: string) => {
			return Effect.map(recordsEffect, (records) => {
				const record = records.find((candidate) => {
					return candidate.pattern === pattern;
				});
				return record?.loaderOutput.kind === "present"
					? Option.some(record.loaderOutput.value)
					: Option.none();
			});
		},
	} as Omit<ClientLoaderCtx, "retainResource">;
	return invokeClientLoader({ ...input, context });
}

/** Invokes a loader with separate preparation and layer Effect `Scope` lifetimes. */
function invokeClientLoader(input: {
	readonly runtime: ClientRuntime;
	readonly view: RendererNeutralViewDef;
	readonly positionIndex: number;
	readonly context: Omit<ClientLoaderCtx, "retainResource">;
	readonly parentScope: Scope.Closeable;
	readonly outputParentScope: Scope.Closeable;
	readonly retainedResources: Map<string, KeyedResourceRecord>;
	readonly layerResources?: LayerResources | undefined;
	readonly onCleanupErrorFn: (cause: unknown) => void;
	readonly onFailureFn?: () => void;
}): RunningLoader {
	const scope = Scope.forkUnsafe(input.parentScope, "sequential");
	const layerResources =
		input.layerResources ??
		createLayerResources({
			preparationScope: scope,
			documentScope: input.outputParentScope,
			retainedResources: input.retainedResources,
			onCleanupErrorFn: input.onCleanupErrorFn,
		});
	if (input.layerResources !== undefined) {
		const releasePreparation = layerResources.retain();
		if (releasePreparation !== undefined) {
			addSyncFinalizer(scope, releasePreparation, input.onCleanupErrorFn);
		}
	}
	const clientLoaderCtx: ClientLoaderCtx = {
		...input.context,
		retainResource: layerResources.retainResource,
	};
	const { clientLoader } = input.view;
	const settled = Deferred.makeUnsafe<LoaderOutcome>();
	let settledWithExplicitOutcome = false;
	addSyncFinalizer(scope, () => {
		if (!settledWithExplicitOutcome) {
			Deferred.doneUnsafe(settled, Effect.succeed({ kind: "no-result" }));
		}
	});
	// A cancelled loader never delays the page; finalizers registered on
	// `layerResources.scope` outlive preparation until departing views unmount.
	if (clientLoader === undefined) {
		settledWithExplicitOutcome = true;
		Deferred.doneUnsafe(settled, Effect.succeed({ kind: "no-result" }));
	} else {
		input.runtime.forkInScope(
			scope,
			Effect.suspend(() => {
				return Scope.provide(layerResources.scope)(
					clientLoader(clientLoaderCtx),
				);
			}),
			{
				onExit: (exit) => {
					if (Exit.isSuccess(exit)) {
						settledWithExplicitOutcome = true;
						Deferred.doneUnsafe(
							settled,
							Effect.succeed({
								kind: "success",
								value: exit.value,
							}),
						);
						return;
					}
					if (Cause.hasInterruptsOnly(exit.cause)) {
						settledWithExplicitOutcome = true;
						closeScope(scope, input.onCleanupErrorFn);
						Deferred.doneUnsafe(
							settled,
							Effect.succeed({ kind: "no-result" }),
						);
						return;
					}
					settledWithExplicitOutcome = true;
					closeScope(scope, input.onCleanupErrorFn);
					input.onFailureFn?.();
					Deferred.doneUnsafe(
						settled,
						Effect.succeed({
							kind: "failure",
							cause: Cause.squash(exit.cause),
						}),
					);
				},
			},
		);
	}
	return {
		positionIndex: input.positionIndex,
		pattern: input.context.pattern,
		scope,
		outcome: Deferred.await(settled),
		layerResources,
	};
}
