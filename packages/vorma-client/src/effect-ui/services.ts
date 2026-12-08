import * as Option from "effect/Option";
import * as Atom from "effect/reactivity/Atom";
import * as Result from "effect/Result";
import * as UiAtom from "effect/ui/UiAtom";
import {
	committedFrameAtom,
	encodeLinkAtomKey,
	projectAdapterFrame,
	selectErrorComponents,
	type FrameError,
	type RouteEntry,
	type VormaAdapterHost,
} from "../adapter/index.ts";
import {
	linkStateAtomFamily,
	patternMatchAtomFamily,
} from "../engine/atoms.ts";
import {
	buildSkewAtom,
	clientStateAtom,
	InvalidTargetError,
	navStateAtom,
	pageStateAtom,
	revalidationStateAtom,
	toHref,
	workIndicatorActiveAtom,
	workStateAtom,
	type AnyPatternMatch,
	type LinkState,
	type LinkStateRules,
	type NavTarget,
} from "../engine/public-client.ts";
import type { RawTarget } from "../protocol/generated-types.ts";
import { checkPlainObject } from "../protocol/search.ts";
import { EFFECT_UI_CONTRACT } from "./contract.ts";
import type { DefaultLinkProps, EffectUiRuntimeComponent } from "./schemas.ts";

/** Internal adapter configuration shared by the Effect UI mount tree via its scoped `AtomRegistry`. */
export type EffectUiAdapterCtx = {
	readonly host: VormaAdapterHost;
	readonly defaultErrorComponent: EffectUiRuntimeComponent;
	readonly defaultLinkProps: DefaultLinkProps | undefined;
};

/** Per-registry atom holding the active Effect UI adapter context. */
export const effectUiAdapterCtxAtom: Atom.Writable<
	Option.Option<EffectUiAdapterCtx>
> = Atom.make<Option.Option<EffectUiAdapterCtx>>(Option.none()).pipe(
	Atom.keepAlive,
);

/** Internal `UiAtom.share` exposing `effectUiAdapterCtxAtom` to `Link`. */
export const VormaAdapterCtxShared = UiAtom.share(effectUiAdapterCtxAtom, {
	name: EFFECT_UI_CONTRACT.sharedKeyNames.adapterCtx,
});

/** Internal `UiAtom.share` exposing the committed frame revision to `VormaFrameOutlet`. */
const committedFrameRevisionAtom = Atom.readable(
	(get) => get(committedFrameAtom)?.revision,
);

export const VormaCommittedFrameRevision = UiAtom.share(
	committedFrameRevisionAtom,
	{
		name: EFFECT_UI_CONTRACT.sharedKeyNames.committedFrameRevision,
	},
);

/** Per-position slice read by `VormaPositionOutlet` so unchanged ancestor layouts do not re-render on child navigations. */
export type PositionSlotSnapshot = {
	/*
	Placed first so Effect UI's `sharedEqual` short-circuits on a changed slot
	without structurally hashing `entry` (which holds view component metadata).
	`equalsPositionSlot` ignores `revision`, so unchanged ancestor slots retain
	their previous snapshot reference and short-circuit on `===`.
	*/
	readonly revision: number;
	readonly entry: RouteEntry | undefined;
	readonly frameError: FrameError | undefined;
	readonly errorRevision: number | undefined;
	readonly positionErrorComponent: EffectUiRuntimeComponent | undefined;
	readonly fallbackErrorComponent: EffectUiRuntimeComponent | undefined;
};

const EMPTY_POSITION_SLOT: PositionSlotSnapshot = {
	revision: -1,
	entry: undefined,
	frameError: undefined,
	errorRevision: undefined,
	positionErrorComponent: undefined,
	fallbackErrorComponent: undefined,
};

function equalsPositionSlot(
	left: PositionSlotSnapshot,
	right: PositionSlotSnapshot,
): boolean {
	return (
		Object.is(left.entry, right.entry) &&
		Object.is(left.frameError, right.frameError) &&
		left.errorRevision === right.errorRevision &&
		Object.is(left.positionErrorComponent, right.positionErrorComponent) &&
		Object.is(left.fallbackErrorComponent, right.fallbackErrorComponent)
	);
}

const positionSlotAtomFamily = Atom.family((positionIndex: number) => {
	return Atom.withEquality(
		Atom.readable((get): PositionSlotSnapshot => {
			const frame = projectAdapterFrame(get(committedFrameAtom));
			const adapterCtx = Option.getOrUndefined(
				get(effectUiAdapterCtxAtom),
			);
			if (frame === undefined || adapterCtx === undefined) {
				return EMPTY_POSITION_SLOT;
			}
			const entry = frame.entries[positionIndex];
			const frameError =
				frame.error !== undefined &&
				frame.error.positionIndex === positionIndex
					? frame.error
					: undefined;
			const { positionErrorComponent, fallbackErrorComponent } =
				selectErrorComponents<EffectUiRuntimeComponent>({
					frame,
					defaultErrorComponent: adapterCtx.defaultErrorComponent,
					positionIndex,
				});
			return {
				revision: frame.revision,
				entry,
				frameError,
				errorRevision:
					frameError === undefined ? undefined : frame.revision,
				positionErrorComponent,
				fallbackErrorComponent,
			};
		}),
		equalsPositionSlot,
	);
});

/** Internal `UiAtom.family` exposing per-position route slots to `VormaPositionOutlet`. */
export const VormaPositionSlot = UiAtom.family(positionSlotAtomFamily, {
	name: EFFECT_UI_CONTRACT.sharedKeyNames.positionSlot,
});

/** Reactive `ClientState` (`Option<ClientState>`) shared via `AtomRegistry`. */
export const VormaClientState = UiAtom.share(clientStateAtom, {
	name: EFFECT_UI_CONTRACT.sharedKeyNames.clientState,
});

/** Reactive `PageState` (`Option<PageState>`) shared via `AtomRegistry`. */
export const VormaPageState = UiAtom.share(pageStateAtom, {
	name: EFFECT_UI_CONTRACT.sharedKeyNames.pageState,
});

/** Reactive `NavState` shared via `AtomRegistry`. */
export const VormaNavState = UiAtom.share(navStateAtom, {
	name: EFFECT_UI_CONTRACT.sharedKeyNames.navState,
});

/** Reactive `RevalidationState` shared via `AtomRegistry`. */
export const VormaRevalidationState = UiAtom.share(revalidationStateAtom, {
	name: EFFECT_UI_CONTRACT.sharedKeyNames.revalidationState,
});

/** Reactive `WorkState` shared via `AtomRegistry`. */
export const VormaWorkState = UiAtom.share(workStateAtom, {
	name: EFFECT_UI_CONTRACT.sharedKeyNames.workState,
});

/** Reactive boolean indicating whether the debounced work indicator is visible. */
export const VormaWorkIndicatorActive = UiAtom.share(workIndicatorActiveAtom, {
	name: EFFECT_UI_CONTRACT.sharedKeyNames.workIndicatorActive,
});

/** Reactive `Option<BuildSkew>` shared via `AtomRegistry`. */
export const VormaBuildSkew = UiAtom.share(buildSkewAtom, {
	name: EFFECT_UI_CONTRACT.sharedKeyNames.buildSkew,
});

/** Reactive per-pattern committed route match family (`select: () => "/pattern"`). */
export const VormaPatternMatch: UiAtom.Family<
	typeof EFFECT_UI_CONTRACT.sharedKeyNames.patternMatch,
	string,
	Option.Option<AnyPatternMatch>
> = UiAtom.family(patternMatchAtomFamily, {
	name: EFFECT_UI_CONTRACT.sharedKeyNames.patternMatch,
});

/** Target and optional matching rules selected by a component reading `VormaLinkState`. */
export type LinkStateSelection = NavTarget & {
	/** Matching rules controlling exact, search, and hash matching for this link. */
	readonly linkStateRules?: LinkStateRules;
};

/** Decoded representation of a key produced by `encodeLinkSelection`. */
export type DecodedLinkSelection =
	| {
			readonly kind: "invalid";
			readonly msg: string;
	  }
	| {
			readonly kind: "target";
			readonly target: RawTarget;
			readonly targetPattern: string | undefined;
			readonly rules: LinkStateRules | undefined;
	  };

function canonicalizeSelectionValue(
	value: unknown,
	seen: WeakSet<object>,
): Result.Result<unknown, undefined> {
	if (
		value === null ||
		value === undefined ||
		typeof value === "string" ||
		typeof value === "boolean"
	) {
		return Result.succeed(value);
	}
	if (typeof value === "number") {
		return Number.isFinite(value)
			? Result.succeed(value)
			: Result.fail(undefined);
	}
	if (typeof value !== "object" || seen.has(value)) {
		return Result.fail(undefined);
	}
	seen.add(value);
	if (Array.isArray(value)) {
		const items: Array<unknown> = [];
		for (const item of value) {
			if (item === undefined) {
				seen.delete(value);
				return Result.fail(undefined);
			}
			const normalized = canonicalizeSelectionValue(item, seen);
			if (Result.isFailure(normalized)) {
				seen.delete(value);
				return normalized;
			}
			items.push(normalized.success);
		}
		seen.delete(value);
		return Result.succeed(items);
	}
	if (!checkPlainObject(value)) {
		seen.delete(value);
		return Result.fail(undefined);
	}
	const sorted = Object.create(null) as Record<string, unknown>;
	for (const key of Object.keys(value).sort()) {
		const entry = (value as Record<string, unknown>)[key];
		if (entry !== undefined) {
			const normalized = canonicalizeSelectionValue(entry, seen);
			if (Result.isFailure(normalized)) {
				seen.delete(value);
				return normalized;
			}
			Object.defineProperty(sorted, key, {
				value: normalized.success,
				enumerable: true,
				writable: true,
				configurable: true,
			});
		}
	}
	seen.delete(value);
	return Result.succeed(sorted);
}

function encodeLinkRulesTuple(
	rules: LinkStateRules | undefined,
): [boolean, boolean, boolean] | null {
	return rules === undefined
		? null
		: [
				rules.skipMatching === true,
				rules.includeSearch === true,
				rules.includeHash === true,
			];
}

function encodeFallbackSelection(
	selection: RawTarget & { readonly linkStateRules?: LinkStateRules },
	boxedRules: [boolean, boolean, boolean] | null,
): string {
	const resolved = toHref(selection as NavTarget);
	if (Result.isFailure(resolved)) {
		return JSON.stringify([0, resolved.failure.msg]);
	}
	return JSON.stringify([
		1,
		resolved.success,
		selection.pattern ?? null,
		null,
		null,
		null,
		null,
		boxedRules,
	]);
}

/** Encodes a raw navigation target and optional matching rules into a stable string key for `Atom.family`. */
export function encodeLinkSelection(
	selection: RawTarget & { readonly linkStateRules?: LinkStateRules },
): string {
	const boxedRules = encodeLinkRulesTuple(selection.linkStateRules);
	if (selection.href !== undefined) {
		return JSON.stringify([
			1,
			selection.href,
			null,
			null,
			null,
			null,
			null,
			boxedRules,
		]);
	}
	const canonicalParams =
		selection.params === undefined
			? Result.succeed<unknown>(null)
			: canonicalizeSelectionValue(selection.params, new WeakSet());
	const canonicalInput =
		selection.input === undefined
			? Result.succeed<unknown>(null)
			: canonicalizeSelectionValue(selection.input, new WeakSet());
	if (Result.isFailure(canonicalParams) || Result.isFailure(canonicalInput)) {
		return encodeFallbackSelection(selection, boxedRules);
	}
	const encoded = Result.try(() => {
		return JSON.stringify([
			1,
			null,
			selection.pattern ?? null,
			canonicalParams.success,
			selection.splatValues ?? null,
			selection.input === undefined ? null : [canonicalInput.success],
			selection.hash ?? null,
			boxedRules,
		]);
	});
	return Result.isSuccess(encoded)
		? encoded.success
		: encodeFallbackSelection(selection, boxedRules);
}

/** Decodes a string key produced by `encodeLinkSelection`. */
export function decodeLinkSelection(encoded: string): DecodedLinkSelection {
	const parsed = JSON.parse(encoded) as
		| [0, string]
		| [
				1,
				string | null,
				string | null,
				Readonly<Record<string, string>> | null,
				ReadonlyArray<string> | null,
				[unknown] | null,
				string | null,
				[boolean, boolean, boolean] | null,
		  ];
	if (parsed[0] === 0) {
		return { kind: "invalid", msg: parsed[1] };
	}
	const [, href, pattern, params, splatValues, boxedInput, hash, boxedRules] =
		parsed;
	const target: RawTarget =
		href !== null
			? { href }
			: {
					pattern: pattern ?? "",
					...(params === null ? {} : { params }),
					...(splatValues === null ? {} : { splatValues }),
					...(boxedInput === null ? {} : { input: boxedInput[0] }),
					...(hash === null ? {} : { hash }),
				};
	const rules: LinkStateRules | undefined =
		boxedRules === null
			? undefined
			: {
					skipMatching: boxedRules[0],
					includeSearch: boxedRules[1],
					includeHash: boxedRules[2],
				};
	return {
		kind: "target",
		target,
		targetPattern: pattern ?? undefined,
		rules,
	};
}

function equalsLinkStateResult(
	left: Result.Result<LinkState, InvalidTargetError>,
	right: Result.Result<LinkState, InvalidTargetError>,
): boolean {
	if (Result.isSuccess(left)) {
		return (
			Result.isSuccess(right) &&
			left.success.active.exact === right.success.active.exact &&
			left.success.active.ancestor === right.success.active.ancestor &&
			left.success.pending.exact === right.success.pending.exact &&
			left.success.pending.ancestor === right.success.pending.ancestor
		);
	}
	return Result.isFailure(right) && left.failure.msg === right.failure.msg;
}

const effectUiLinkStateAtomFamily = Atom.family((encodedKey: string) => {
	const decoded = decodeLinkSelection(encodedKey);
	return Atom.readable(
		(get): Result.Result<LinkState, InvalidTargetError> => {
			if (decoded.kind === "invalid") {
				return Result.fail(
					new InvalidTargetError({ msg: decoded.msg }),
				);
			}
			const adapterCtx = Option.getOrUndefined(
				get(effectUiAdapterCtxAtom),
			);
			const resolved =
				adapterCtx !== undefined
					? adapterCtx.host.client.toHref(decoded.target as NavTarget)
					: toHref(decoded.target as NavTarget);
			if (Result.isFailure(resolved)) {
				return Result.fail(resolved.failure);
			}
			const state = get(
				linkStateAtomFamily(
					encodeLinkAtomKey({
						href: resolved.success,
						targetPattern: decoded.targetPattern,
						rules: decoded.rules,
					}),
				),
			);
			return Result.succeed(state);
		},
	).pipe(Atom.withEquality(equalsLinkStateResult));
});

/**
 * Reactive per-link `Result<LinkState, InvalidTargetError>` family keyed by a
 * typed `LinkStateSelection` (for example `select: () => ({ href: "/about" })`
 * or `select: (_model, props) => ({ pattern: "/items/:id", params: { id: props.id } })`).
 */
export const VormaLinkState: UiAtom.Family<
	typeof EFFECT_UI_CONTRACT.sharedKeyNames.linkState,
	LinkStateSelection,
	Result.Result<LinkState, InvalidTargetError>
> = UiAtom.family(
	(selection: LinkStateSelection) => {
		return effectUiLinkStateAtomFamily(
			encodeLinkSelection(
				selection as RawTarget & {
					readonly linkStateRules?: LinkStateRules;
				},
			),
		);
	},
	{
		name: EFFECT_UI_CONTRACT.sharedKeyNames.linkState,
	},
);
