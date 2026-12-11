import * as Effect from "effect/Effect";
import * as Result from "effect/Result";
import * as Scope from "effect/Scope";
import type {
	CompiledNestedPattern,
	NestedValueMatcher,
	PatternSegment,
} from "primitives-ts/path-matcher";
import {
	createNestedValueMatcher,
	findNestedValueMatches,
} from "primitives-ts/path-matcher";
import { compareValuesForStructuralEquality } from "primitives-ts/value-comparison";
import {
	IMMEDIATE_PACK_PROTOCOL,
	TRANSITION_MODE_PROTOCOL,
} from "../protocol/contract.ts";
import type { AnyPatternMatch } from "../protocol/generated-types.ts";
import { canonicalizeRequestPath, decodeMatch } from "../protocol/path.ts";
import { mergeSearchInput, parseSearch } from "../protocol/search.ts";
import type {
	ImmediatePack,
	ImmediatePackRoute,
	RouteRecord,
	RouteRecordField,
} from "../protocol/wire.ts";
import type { CommittedFrame, RouteEntry } from "./core-state.ts";
import type { ClientCtx } from "./ctx.ts";
import { reportFailure } from "./events.ts";
import type { HostResidentImmediatePack, HostStylesheetSet } from "./host.ts";
import { EMPTY_HOST_STYLESHEETS } from "./host.ts";
import { createLayerResources } from "./layer-resources.ts";
import { validateViewTimingOptions } from "./modules.ts";
import type { PreparedPage } from "./prepare.ts";
import { findCachedLayer } from "./route-cache.ts";
import { checkScopeClosed, closeScope } from "./runtime.ts";
import { readDestination } from "./targets.ts";
import type { LayerDataState, PatternMatchSummary } from "./types.ts";
import type { RendererNeutralViewDef } from "./views.ts";
import { checkRendererNeutralView } from "./views.ts";

/*
Host-neutral registry of authorized immediate transition packs and bundled host
view registries. Compiles a closed local matcher per pack from `routes` and
`shadowPatterns` so non-pack sibling routes and GET API endpoints never
mis-match dynamic or splat pack routes and cleanly fall through to blocking
server navigation.
*/

type MatcherPayload =
	| { readonly kind: "pack-route"; readonly route: ImmediatePackRoute }
	| { readonly kind: "shadow"; readonly pattern: string };

type DecodedPackRouteMatch = {
	readonly route: ImmediatePackRoute;
	readonly params: Readonly<Record<string, string>>;
	readonly splatValues: ReadonlyArray<string>;
};

type PackMatcher = {
	readonly matchPath: (
		canonicalPath: string,
	) => ReadonlyArray<DecodedPackRouteMatch> | null;
};

type PackEntryState =
	| {
			readonly kind: "loading";
			readonly source: "server" | "host";
			readonly pack: ImmediatePack;
			readonly scope: Scope.Closeable;
			readonly matcher: PackMatcher;
	  }
	| {
			readonly kind: "resident";
			readonly source: "server" | "host";
			readonly pack: ImmediatePack;
			readonly scope: Scope.Closeable;
			readonly matcher: PackMatcher;
			readonly views: ReadonlyMap<string, RendererNeutralViewDef>;
			readonly stylesheets: HostStylesheetSet;
	  }
	| {
			readonly kind: "failed";
			readonly source: "server" | "host";
			readonly pack: ImmediatePack;
			readonly cause: unknown;
	  };

/** Per-layer reconciliation instructions derived when an immediate transition matches. */
export type ImmediateLayerPlan = {
	readonly positionIndex: number;
	readonly route: ImmediatePackRoute;
	readonly view: RendererNeutralViewDef | undefined;
	readonly entry: RouteEntry;
	readonly record: RouteRecord;
	readonly needsServerReconciliation: boolean;
	readonly needsClientLoader: boolean;
	/** True when this layer was seeded from a stale SWR cache entry. */
	readonly seededFromStaleCache: boolean;
};

/** Complete synchronous plan for committing an immediate transition at `t = 0 ms`. */
export type ImmediateTransitionPlan = {
	readonly packId: string;
	readonly prepared: PreparedPage;
	readonly layers: ReadonlyArray<ImmediateLayerPlan>;
	readonly hasPackStylesheets: boolean;
	readonly needsServerReconciliation: boolean;
	readonly needsClientLoaders: boolean;
};

/** Client loader match discovered from a resident pack for `t = 0 ms` cold pre-start. */
export type ResidentEligibleMatch = {
	readonly positionIndex: number;
	readonly match: PatternMatchSummary;
	readonly view: RendererNeutralViewDef | undefined;
};

export type ImmediatePackRegistry = {
	/** Registers server-authorized packs emitted on a committed bootstrap or navigation payload. */
	readonly registerServerPacks: (
		ctx: ClientCtx,
		packs: ReadonlyArray<ImmediatePack>,
	) => void;
	/** Registers host-supplied resident packs (for bundled mobile/desktop/in-memory hosts). */
	readonly registerHostPacks: (
		ctx: ClientCtx,
		packs: ReadonlyArray<HostResidentImmediatePack>,
	) => void;
	/** Attempts to build a synchronous `t = 0 ms` immediate transition plan for `url`. */
	readonly matchImmediateTransition: (
		ctx: ClientCtx,
		input: {
			readonly frame: CommittedFrame;
			readonly url: URL;
			readonly historyState: unknown;
			readonly forceServerPreparation: boolean;
		},
	) => ImmediateTransitionPlan | undefined;
	/** Discovers eligible `clientLoader` matches in resident packs for pre-starting on cold first visits. */
	readonly findEligibleClientLoaderMatches: (
		frame: CommittedFrame | undefined,
		url: URL,
	) => ReadonlyArray<ResidentEligibleMatch>;
	/** Looks up a resident view already loaded inside an authorized pack, if any. */
	readonly resolveResidentPackView: (
		pattern: string,
	) => RendererNeutralViewDef | undefined;
	/** Closes and clears all server-authorized packs (called on session invalidation and build skew). */
	readonly clear: () => void;
};

function segmentSignature(segments: ReadonlyArray<PatternSegment>): string {
	return segments
		.map((segment) => {
			switch (segment.kind) {
				case "static":
					return `s:${segment.value}`;
				case "dynamic":
					return "d";
				case "splat":
					return "*";
				case "index":
					return "_index";
			}
		})
		.join("/");
}

function compilePackMatcher(
	pack: ImmediatePack,
): Result.Result<PackMatcher, unknown> {
	const routeSignatures = new Set(
		pack.routes.map((route) =>
			segmentSignature(route.compiledPattern.segments),
		),
	);
	const exactShadowPatterns: Array<{
		readonly pattern: CompiledNestedPattern;
		readonly value: string;
	}> = [];
	const combinedRegistrations: Array<{
		readonly pattern: CompiledNestedPattern;
		readonly value: MatcherPayload;
	}> = [];
	const seenShadowSignatures = new Set<string>();

	for (const route of pack.routes) {
		combinedRegistrations.push({
			pattern: route.compiledPattern,
			value: { kind: "pack-route", route },
		});
	}
	for (const shadow of pack.shadowPatterns) {
		const sig = segmentSignature(shadow.segments);
		if (seenShadowSignatures.has(sig)) {
			continue;
		}
		seenShadowSignatures.add(sig);
		if (routeSignatures.has(sig)) {
			// Shadow occupies the exact matching position of a pack route (for example,
			// a GET API endpoint or an outside index route) and always takes precedence.
			exactShadowPatterns.push({
				pattern: shadow,
				value: shadow.pattern,
			});
		} else {
			combinedRegistrations.push({
				pattern: shadow,
				value: { kind: "shadow", pattern: shadow.pattern },
			});
		}
	}

	const combined = createNestedValueMatcher(combinedRegistrations);
	if (Result.isFailure(combined)) {
		return Result.fail(combined.failure);
	}
	let exactShadowMatcher: NestedValueMatcher<string> | undefined;
	if (exactShadowPatterns.length > 0) {
		const createdShadow = createNestedValueMatcher(exactShadowPatterns);
		if (Result.isFailure(createdShadow)) {
			return Result.fail(createdShadow.failure);
		}
		exactShadowMatcher = createdShadow.success;
	}

	const combinedMatcher = combined.success;
	return Result.succeed({
		matchPath: (canonicalPath) => {
			if (
				exactShadowMatcher !== undefined &&
				findNestedValueMatches(exactShadowMatcher, canonicalPath) !==
					undefined
			) {
				return null;
			}
			const matches = findNestedValueMatches(
				combinedMatcher,
				canonicalPath,
			);
			if (matches === undefined || matches.length === 0) {
				return null;
			}
			const decoded: Array<DecodedPackRouteMatch> = [];
			for (const match of matches) {
				if (match.value.kind === "shadow") {
					return null;
				}
				const decodedMatch = decodeMatch(match);
				if (Result.isFailure(decodedMatch)) {
					return null;
				}
				decoded.push({
					route: match.value.route,
					params: decodedMatch.success.params,
					splatValues: decodedMatch.success.splatValues,
				});
			}
			return decoded;
		},
	});
}

function readPackViewsFromModule(input: {
	readonly pack: ImmediatePack;
	readonly imported: unknown;
}): Result.Result<ReadonlyMap<string, RendererNeutralViewDef>, string> {
	if (typeof input.imported !== "object" || input.imported === null) {
		return Result.fail(
			`Immediate pack ${JSON.stringify(input.pack.id)} did not export a module namespace.`,
		);
	}
	const ns = input.imported as Readonly<Record<string, unknown>>;
	const exportedViews =
		ns[IMMEDIATE_PACK_PROTOCOL.viewsExportName] ?? ns["default"];
	if (typeof exportedViews !== "object" || exportedViews === null) {
		return Result.fail(
			`Immediate pack ${JSON.stringify(input.pack.id)} did not export a ${IMMEDIATE_PACK_PROTOCOL.viewsExportName} map.`,
		);
	}
	const rawMap = exportedViews as Readonly<Record<string, unknown>>;
	const validated = new Map<string, RendererNeutralViewDef>();
	for (const [pattern, candidate] of Object.entries(rawMap)) {
		if (!checkRendererNeutralView(candidate)) {
			return Result.fail(
				`Immediate pack ${JSON.stringify(input.pack.id)} exported an invalid view for ${JSON.stringify(pattern)}.`,
			);
		}
		const timing = validateViewTimingOptions({
			view: candidate,
			pattern,
		});
		if (Result.isFailure(timing)) {
			return Result.fail(timing.failure);
		}
		validated.set(pattern, timing.success);
	}
	return Result.succeed(validated);
}

function checkAncestorsCompatible(input: {
	readonly frame: CommittedFrame;
	readonly shellIndex: number;
	readonly leafParams: Readonly<Record<string, string>>;
	readonly url: URL;
}): {
	readonly ok: boolean;
	readonly updatedPrefixEntries: ReadonlyArray<RouteEntry>;
	readonly prefixRecords: ReadonlyArray<RouteRecord>;
} {
	const updatedPrefixEntries: Array<RouteEntry> = [];
	const prefixRecords: Array<RouteRecord> = [];

	for (let index = 0; index <= input.shellIndex; index += 1) {
		const entry = input.frame.entries[index];
		const record = input.frame.records[index];
		if (entry === undefined || record === undefined) {
			return { ok: false, updatedPrefixEntries: [], prefixRecords: [] };
		}
		// Every dynamic parameter bound on an ancestor (including dynamic shell
		// parameters such as `/orgs/:org_id`) must remain identical so immediate
		// navigation never crosses an unauthorized entity scope.
		for (const [paramName, paramValue] of Object.entries(
			entry.match.params,
		)) {
			if (input.leafParams[paramName] !== paramValue) {
				return {
					ok: false,
					updatedPrefixEntries: [],
					prefixRecords: [],
				};
			}
		}
		let nextServerSearchInput: RouteRecordField = record.searchInput;
		if (record.searchShape !== undefined) {
			const parsed = parseSearch({
				shape: record.searchShape,
				params: input.url.searchParams,
			});
			if (Result.isFailure(parsed)) {
				return {
					ok: false,
					updatedPrefixEntries: [],
					prefixRecords: [],
				};
			}
			const serverSearchChanged =
				record.searchInput.kind !== "present" ||
				!compareValuesForStructuralEquality({
					left: record.searchInput.value,
					right: parsed.success,
				});
			if (serverSearchChanged) {
				// Ancestor server-owned search params changed; fall back to blocking
				// so the server re-runs the ancestor loader with the new input.
				return {
					ok: false,
					updatedPrefixEntries: [],
					prefixRecords: [],
				};
			}
			nextServerSearchInput = { kind: "present", value: parsed.success };
		}
		if (record.clientOnlySearchShape !== undefined) {
			const nextInput = mergeSearchInput({
				serverInput: nextServerSearchInput,
				clientOnlySearchShape: record.clientOnlySearchShape,
				params: input.url.searchParams,
			});
			const inputUnchanged = compareValuesForStructuralEquality({
				left: entry.match.input,
				right: nextInput,
			});
			updatedPrefixEntries.push(
				inputUnchanged
					? entry
					: {
							...entry,
							match: {
								...entry.match,
								input: nextInput,
							} as AnyPatternMatch,
						},
			);
		} else {
			updatedPrefixEntries.push(entry);
		}
		prefixRecords.push(record);
	}

	return { ok: true, updatedPrefixEntries, prefixRecords };
}

/** Creates a per-client `ImmediatePackRegistry`. */
export function createImmediatePackRegistry(): ImmediatePackRegistry {
	const serverPacks = new Map<string, PackEntryState>();
	const hostPacks = new Map<string, PackEntryState>();

	function listResidentPacks(): ReadonlyArray<
		Extract<PackEntryState, { readonly kind: "resident" }>
	> {
		const resident: Array<
			Extract<PackEntryState, { readonly kind: "resident" }>
		> = [];
		for (const state of serverPacks.values()) {
			if (state.kind === "resident") {
				resident.push(state);
			}
		}
		for (const state of hostPacks.values()) {
			if (state.kind === "resident") {
				resident.push(state);
			}
		}
		return resident;
	}

	function matchPackAgainstFrame(input: {
		readonly state: Extract<PackEntryState, { readonly kind: "resident" }>;
		readonly frame: CommittedFrame | undefined;
		readonly canonicalPath: string;
	}):
		| {
				readonly shellIndex: number;
				readonly matchedPackChain: ReadonlyArray<DecodedPackRouteMatch>;
		  }
		| undefined {
		const { state, frame, canonicalPath } = input;
		const matchedPackChain = state.matcher.matchPath(canonicalPath);
		if (matchedPackChain === null || matchedPackChain.length === 0) {
			return undefined;
		}
		const shellIndex =
			frame === undefined
				? -1
				: frame.entries.findIndex(
						(entry) =>
							entry.match.pattern === state.pack.shellPattern,
					);
		if (shellIndex === -1) {
			// Server-authorized packs require their enclosing shell to remain mounted.
			// Host-supplied bundled packs may enter directly if the pack includes the shell itself.
			if (
				state.source === "host" &&
				matchedPackChain[0]?.route.pattern === state.pack.shellPattern
			) {
				return { shellIndex: -1, matchedPackChain };
			}
			return undefined;
		}
		return { shellIndex, matchedPackChain };
	}

	return {
		registerServerPacks: (ctx, packs) => {
			if (packs.length === 0 || checkScopeClosed(ctx.scope)) {
				return;
			}
			for (const pack of packs) {
				const existing = serverPacks.get(pack.id);
				if (
					existing !== undefined &&
					(existing.kind === "loading" ||
						existing.kind === "resident") &&
					existing.pack.importUrl === pack.importUrl
				) {
					continue;
				}
				if (
					existing !== undefined &&
					(existing.kind === "loading" ||
						existing.kind === "resident")
				) {
					closeScope(existing.scope);
				}
				const matcherResult = compilePackMatcher(pack);
				if (Result.isFailure(matcherResult)) {
					serverPacks.set(pack.id, {
						kind: "failed",
						source: "server",
						pack,
						cause: matcherResult.failure,
					});
					reportFailure(
						ctx,
						"pattern-matching",
						matcherResult.failure,
					);
					continue;
				}
				const packScope = Scope.forkUnsafe(ctx.scope, "sequential");
				const loadingState: PackEntryState = {
					kind: "loading",
					source: "server",
					pack,
					scope: packScope,
					matcher: matcherResult.success,
				};
				serverPacks.set(pack.id, loadingState);

				if (pack.depUrls.length > 0) {
					ctx.host.preloadModules(pack.depUrls);
				}

				// Load the authorized pack module and prepare its CSS in the background
				// without triggering the global work indicator.
				const loadModule =
					ctx.options.loadModuleFn ?? ctx.host.loadModule;
				ctx.runtime.forkInScope(
					packScope,
					Effect.gen(function* () {
						const stylesheetsTask =
							pack.cssBundleUrls.length === 0
								? Effect.succeed({
										stylesheets: EMPTY_HOST_STYLESHEETS,
										ready: Effect.void,
									})
								: Scope.provide(
										ctx.host.prepareStylesheets(
											pack.cssBundleUrls,
										),
										packScope,
									);
						const [imported, preparedCss] = yield* Effect.all(
							[
								Effect.tryPromise({
									try: () => loadModule(pack.importUrl),
									catch: (cause) => cause,
								}),
								stylesheetsTask,
							],
							{ concurrency: "unbounded" },
						);
						yield* preparedCss.ready;
						if (
							checkScopeClosed(packScope) ||
							serverPacks.get(pack.id) !== loadingState
						) {
							return;
						}
						const views = readPackViewsFromModule({
							pack,
							imported,
						});
						if (Result.isFailure(views)) {
							serverPacks.set(pack.id, {
								kind: "failed",
								source: "server",
								pack,
								cause: new Error(views.failure),
							});
							closeScope(packScope);
							return;
						}
						serverPacks.set(pack.id, {
							kind: "resident",
							source: "server",
							pack,
							scope: packScope,
							matcher: matcherResult.success,
							views: views.success,
							stylesheets: preparedCss.stylesheets,
						});
					}).pipe(
						Effect.catch((cause) => {
							return Effect.sync(() => {
								if (serverPacks.get(pack.id) === loadingState) {
									serverPacks.set(pack.id, {
										kind: "failed",
										source: "server",
										pack,
										cause,
									});
									closeScope(packScope);
								}
							});
						}),
					),
				);
			}
		},

		registerHostPacks: (ctx, packs) => {
			if (packs.length === 0 || checkScopeClosed(ctx.scope)) {
				return;
			}
			for (const hostPack of packs) {
				const existing = hostPacks.get(hostPack.id);
				if (
					existing !== undefined &&
					(existing.kind === "loading" ||
						existing.kind === "resident")
				) {
					closeScope(existing.scope);
				}
				const pack: ImmediatePack = {
					id: hostPack.id,
					shellPattern: hostPack.shellPattern,
					importUrl: `host://immediate-pack/${hostPack.id}`,
					depUrls: [],
					cssBundleUrls: hostPack.cssBundleUrls ?? [],
					routes: hostPack.routes,
					shadowPatterns: hostPack.shadowPatterns ?? [],
				};
				const matcherResult = compilePackMatcher(pack);
				if (Result.isFailure(matcherResult)) {
					hostPacks.set(pack.id, {
						kind: "failed",
						source: "host",
						pack,
						cause: matcherResult.failure,
					});
					reportFailure(
						ctx,
						"pattern-matching",
						matcherResult.failure,
					);
					continue;
				}
				const views = new Map<string, RendererNeutralViewDef>();
				let invalidViewMsg: string | undefined;
				for (const [pattern, view] of Object.entries(hostPack.views)) {
					const timing = validateViewTimingOptions({ view, pattern });
					if (Result.isFailure(timing)) {
						invalidViewMsg = timing.failure;
						break;
					}
					views.set(pattern, timing.success);
				}
				if (invalidViewMsg !== undefined) {
					hostPacks.set(pack.id, {
						kind: "failed",
						source: "host",
						pack,
						cause: new Error(invalidViewMsg),
					});
					continue;
				}
				const packScope = Scope.forkUnsafe(ctx.scope, "sequential");
				if (pack.cssBundleUrls.length === 0) {
					hostPacks.set(pack.id, {
						kind: "resident",
						source: "host",
						pack,
						scope: packScope,
						matcher: matcherResult.success,
						views,
						stylesheets: EMPTY_HOST_STYLESHEETS,
					});
					continue;
				}
				const loadingState: PackEntryState = {
					kind: "loading",
					source: "host",
					pack,
					scope: packScope,
					matcher: matcherResult.success,
				};
				hostPacks.set(pack.id, loadingState);
				ctx.runtime.forkInScope(
					packScope,
					Scope.provide(
						ctx.host.prepareStylesheets(pack.cssBundleUrls),
						packScope,
					).pipe(
						Effect.flatMap((preparedCss) => {
							return Effect.as(preparedCss.ready, preparedCss);
						}),
						Effect.map((preparedCss) => {
							if (
								!checkScopeClosed(packScope) &&
								hostPacks.get(pack.id) === loadingState
							) {
								hostPacks.set(pack.id, {
									kind: "resident",
									source: "host",
									pack,
									scope: packScope,
									matcher: matcherResult.success,
									views,
									stylesheets: preparedCss.stylesheets,
								});
							}
						}),
					),
				);
			}
		},

		matchImmediateTransition: (ctx, input) => {
			const canonical = canonicalizeRequestPath(input.url.pathname);
			if (Result.isFailure(canonical)) {
				return undefined;
			}
			const canonicalPath = canonical.success;
			for (const state of listResidentPacks()) {
				const matched = matchPackAgainstFrame({
					state,
					frame: input.frame,
					canonicalPath,
				});
				if (matched === undefined) {
					continue;
				}
				const { shellIndex, matchedPackChain } = matched;
				const leafMatch = matchedPackChain.at(-1)!;

				let prefixEntries: ReadonlyArray<RouteEntry> = [];
				let prefixRecords: ReadonlyArray<RouteRecord> = [];
				let packChainStartIndex = 0;

				if (shellIndex >= 0) {
					const ancestorCheck = checkAncestorsCompatible({
						frame: input.frame,
						shellIndex,
						leafParams: leafMatch.params,
						url: input.url,
					});
					if (!ancestorCheck.ok) {
						continue;
					}
					prefixEntries = ancestorCheck.updatedPrefixEntries;
					prefixRecords = ancestorCheck.prefixRecords;
					if (
						matchedPackChain[0]?.route.pattern ===
						state.pack.shellPattern
					) {
						packChainStartIndex = 1;
					}
				}

				const enteringSlice =
					matchedPackChain.slice(packChainStartIndex);
				if (enteringSlice.length === 0 && shellIndex >= 0) {
					// Target matched only the already-mounted shell itself.
					continue;
				}

				// Parse every matched pack route's search input locally; fall back to
				// blocking server navigation on malformed search query parameters.
				const parsedInputs: Array<{
					readonly serverInput: RouteRecordField;
					readonly mergedInput: unknown;
				}> = [];
				let searchInvalid = false;
				for (const item of enteringSlice) {
					let serverInput: RouteRecordField = { kind: "absent" };
					if (item.route.searchShape !== undefined) {
						const parsed = parseSearch({
							shape: item.route.searchShape,
							params: input.url.searchParams,
						});
						if (Result.isFailure(parsed)) {
							searchInvalid = true;
							break;
						}
						serverInput = {
							kind: "present",
							value: parsed.success,
						};
					}
					const mergedInput = mergeSearchInput({
						serverInput,
						clientOnlySearchShape: item.route.clientOnlySearchShape,
						params: input.url.searchParams,
					});
					parsedInputs.push({ serverInput, mergedInput });
				}
				if (searchInvalid) {
					continue;
				}

				// Verify the leaf view is resident in this pack.
				const leafPattern = leafMatch.route.pattern;
				if (!state.views.has(leafPattern)) {
					continue;
				}

				const entries: Array<RouteEntry> = [...prefixEntries];
				const records: Array<RouteRecord> = [...prefixRecords];
				const layers: Array<ImmediateLayerPlan> = [];
				const reusedLayerIndices = new Set<number>();
				let needsServerReconciliation = false;
				let needsClientLoaders = false;

				for (
					let offset = 0;
					offset < enteringSlice.length;
					offset += 1
				) {
					const positionIndex = prefixEntries.length + offset;
					const item = enteringSlice[offset]!;
					const { serverInput, mergedInput } = parsedInputs[offset]!;
					const isLeaf = offset === enteringSlice.length - 1;
					const view = state.views.get(item.route.pattern);
					const hasServerLoader = item.route.hasServerLoader;
					const hasClientLoader = view?.clientLoader !== undefined;

					// Preserve an already-mounted intermediate pack layout when its
					// identity, params, and server search input are unchanged.
					const existingEntry = input.frame.entries[positionIndex];
					const existingRecord = input.frame.records[positionIndex];
					const canReuseMountedLayout =
						!isLeaf &&
						!input.forceServerPreparation &&
						input.frame.error === undefined &&
						existingEntry !== undefined &&
						existingRecord !== undefined &&
						existingEntry.match.pattern === item.route.pattern &&
						compareValuesForStructuralEquality({
							left: existingEntry.match.params,
							right: item.params,
						}) &&
						compareValuesForStructuralEquality({
							left: existingEntry.match.splatValues,
							right: item.splatValues,
						}) &&
						compareValuesForStructuralEquality({
							left: existingRecord.searchInput,
							right: serverInput,
						});

					if (canReuseMountedLayout) {
						const updatedEntry: RouteEntry =
							compareValuesForStructuralEquality({
								left: existingEntry.match.input,
								right: mergedInput,
							})
								? existingEntry
								: {
										...existingEntry,
										match: {
											...existingEntry.match,
											input: mergedInput,
										} as AnyPatternMatch,
									};
						entries.push(updatedEntry);
						records.push(existingRecord);
						layers.push({
							positionIndex,
							route: item.route,
							view: updatedEntry.view,
							entry: updatedEntry,
							record: existingRecord,
							needsServerReconciliation: false,
							needsClientLoader: false,
							seededFromStaleCache: false,
						});
						continue;
					}

					const cached = input.forceServerPreparation
						? undefined
						: findCachedLayer(ctx, {
								pattern: item.route.pattern,
								params: item.params,
								splatValues: item.splatValues,
								searchInput: mergedInput,
							});
					const historyMatchesCached =
						cached !== undefined &&
						(!hasClientLoader ||
							compareValuesForStructuralEquality({
								left: cached.data.historyState,
								right: input.historyState,
							}));

					let serverOutputState: LayerDataState<unknown> | undefined;
					let clientOutputState: LayerDataState<unknown> | undefined;
					let layerResources = createLayerResources({
						documentScope: ctx.outputResourceScope,
						retainedResources: ctx.retainedResources,
						onCleanupErrorFn: (cause) => {
							reportFailure(ctx, "client-output-cleanup", cause);
						},
					});
					let layerNeedsServer = hasServerLoader;
					let layerNeedsClient = hasClientLoader;
					let seededFromStaleCache = false;
					let loaderOutputField: RouteRecordField = {
						kind: "absent",
					};

					if (cached?.kind === "fresh" && historyMatchesCached) {
						reusedLayerIndices.add(positionIndex);
						serverOutputState = hasServerLoader
							? {
									kind: "ready",
									data: cached.data.rawServerOutput,
									revalidating: false,
								}
							: undefined;
						clientOutputState = hasClientLoader
							? {
									kind: "ready",
									data: cached.data.rawClientOutput,
									revalidating: false,
								}
							: undefined;
						layerResources = cached.data.layerResources;
						layerNeedsServer = false;
						layerNeedsClient = false;
						if (hasServerLoader) {
							loaderOutputField = {
								kind: "present",
								value: cached.data.rawServerOutput,
							};
						}
					} else if (cached !== undefined) {
						// SWR revisit: seed cached data immediately with `revalidating: true`
						// while reconciling in the background.
						seededFromStaleCache = true;
						serverOutputState = hasServerLoader
							? {
									kind: "ready",
									data: cached.data.rawServerOutput,
									revalidating: true,
								}
							: undefined;
						clientOutputState = hasClientLoader
							? historyMatchesCached
								? {
										kind: "ready",
										data: cached.data.rawClientOutput,
										revalidating: true,
									}
								: { kind: "pending" }
							: undefined;
						if (
							historyMatchesCached &&
							cached.data.hasClientLoader
						) {
							// Keep stale clientOutput's scope alive while displayed until refreshed output commits.
							layerResources = cached.data.layerResources;
						}
						if (hasServerLoader) {
							loaderOutputField = {
								kind: "present",
								value: cached.data.rawServerOutput,
							};
						}
					} else {
						// Cold first visit: commit immediately in `pending` state.
						serverOutputState = hasServerLoader
							? { kind: "pending" }
							: undefined;
						clientOutputState = hasClientLoader
							? { kind: "pending" }
							: undefined;
					}

					const record: RouteRecord = {
						pattern: item.route.pattern,
						params: item.params,
						splatValues: item.splatValues,
						compiledPattern: item.route.compiledPattern,
						searchShape: item.route.searchShape,
						searchInput: serverInput,
						clientOnlySearchShape: item.route.clientOnlySearchShape,
						moduleUrl: state.pack.importUrl,
						transitionMode: TRANSITION_MODE_PROTOCOL.immediate,
						hasServerLoader,
						loaderOutput: loaderOutputField,
					};
					const entry: RouteEntry = {
						match: {
							pattern: item.route.pattern,
							params: item.params,
							splatValues: item.splatValues,
							input: mergedInput,
							serverOutput: serverOutputState,
							clientOutput: clientOutputState,
						} as AnyPatternMatch,
						view,
						layerResources,
					};
					entries.push(entry);
					records.push(record);
					layers.push({
						positionIndex,
						route: item.route,
						view,
						entry,
						record,
						needsServerReconciliation: layerNeedsServer,
						needsClientLoader: layerNeedsClient,
						seededFromStaleCache,
					});
					if (layerNeedsServer) {
						needsServerReconciliation = true;
					}
					if (layerNeedsClient) {
						needsClientLoaders = true;
					}
				}

				const hasPackStylesheets = state.stylesheets.bundles.length > 0;
				const prepared: PreparedPage = {
					kind: "prepared",
					destination: readDestination(input.url),
					entries,
					error: undefined,
					head: input.frame.head,
					documentAttrs: input.frame.documentAttrs,
					stylesheets: hasPackStylesheets
						? state.stylesheets
						: input.frame.stylesheets,
					readSequence: ++ctx.lastSequence,
					generation: ctx.generation,
					preparedAt: ctx.runtime.monotonicTimeMillis(),
					historyState: input.historyState,
					records,
					serverFailure: undefined,
					immediatePacks: [],
					reusedLayerIndices:
						reusedLayerIndices.size > 0
							? reusedLayerIndices
							: undefined,
				};

				return {
					packId: state.pack.id,
					prepared,
					layers,
					hasPackStylesheets,
					needsServerReconciliation,
					needsClientLoaders,
				};
			}
			return undefined;
		},

		findEligibleClientLoaderMatches: (frame, url) => {
			const canonical = canonicalizeRequestPath(url.pathname);
			if (Result.isFailure(canonical)) {
				return [];
			}
			const canonicalPath = canonical.success;
			for (const state of listResidentPacks()) {
				const matched = matchPackAgainstFrame({
					state,
					frame,
					canonicalPath,
				});
				if (matched === undefined) {
					continue;
				}
				const { shellIndex, matchedPackChain } = matched;
				const leafMatch = matchedPackChain.at(-1)!;
				if (frame !== undefined && shellIndex >= 0) {
					let ancestorParamsOk = true;
					for (let index = 0; index <= shellIndex; index += 1) {
						const entry = frame.entries[index];
						if (entry === undefined) {
							ancestorParamsOk = false;
							break;
						}
						for (const [paramName, paramValue] of Object.entries(
							entry.match.params,
						)) {
							if (leafMatch.params[paramName] !== paramValue) {
								ancestorParamsOk = false;
								break;
							}
						}
						if (!ancestorParamsOk) {
							break;
						}
					}
					if (!ancestorParamsOk) {
						continue;
					}
				}
				const startOffset =
					shellIndex >= 0 &&
					matchedPackChain[0]?.route.pattern ===
						state.pack.shellPattern
						? 1
						: 0;
				const basePosition = shellIndex >= 0 ? shellIndex + 1 : 0;
				const eligible: Array<ResidentEligibleMatch> = [];
				for (
					let idx = startOffset;
					idx < matchedPackChain.length;
					idx += 1
				) {
					const item = matchedPackChain[idx]!;
					let serverInput: RouteRecordField = { kind: "absent" };
					if (item.route.searchShape !== undefined) {
						const parsed = parseSearch({
							shape: item.route.searchShape,
							params: url.searchParams,
						});
						if (Result.isFailure(parsed)) {
							break;
						}
						serverInput = {
							kind: "present",
							value: parsed.success,
						};
					}
					const input = mergeSearchInput({
						serverInput,
						clientOnlySearchShape: item.route.clientOnlySearchShape,
						params: url.searchParams,
					});
					const view = state.views.get(item.route.pattern);
					eligible.push({
						positionIndex: basePosition + (idx - startOffset),
						match: {
							pattern: item.route.pattern,
							params: item.params,
							splatValues: item.splatValues,
							input,
						},
						view,
					});
				}
				return eligible;
			}
			return [];
		},

		resolveResidentPackView: (pattern) => {
			for (const state of listResidentPacks()) {
				const found = state.views.get(pattern);
				if (found !== undefined) {
					return found;
				}
			}
			return undefined;
		},

		clear: () => {
			for (const state of serverPacks.values()) {
				if (state.kind === "loading" || state.kind === "resident") {
					closeScope(state.scope);
				}
			}
			serverPacks.clear();
		},
	};
}
