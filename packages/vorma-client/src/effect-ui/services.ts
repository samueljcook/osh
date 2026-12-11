import * as Option from "effect/Option";
import * as Atom from "effect/reactivity/Atom";
import * as Result from "effect/Result";
import * as UiAtom from "effect/ui/UiAtom";
import {
	committedFrameAtom,
	makeLinkAtomKey,
	selectErrorComponents,
} from "../adapter/index.ts";
import type {
	FrameError,
	LinkAtomKey,
	RouteEntry,
	VormaAdapterHost,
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
} from "../engine/public-client.ts";
import type {
	AnyPatternMatch,
	LinkState,
	LinkStateRules,
	NavTarget,
} from "../engine/public-client.ts";
import type { RawTarget } from "../protocol/generated-types.ts";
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
	When `trackRevision` is false (healthy positions), `equalsPositionSlot`
	ignores `revision` so unchanged ancestor slots retain their previous
	snapshot reference and short-circuit on `===`. When `trackRevision` is true
	(a position recovering from a render failure), `revision` is compared so
	any subsequent committed frame wakes the outlet to retry rendering.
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
	trackRevision: boolean,
): boolean {
	return (
		(!trackRevision || left.revision === right.revision) &&
		Object.is(left.entry, right.entry) &&
		Object.is(left.frameError, right.frameError) &&
		left.errorRevision === right.errorRevision &&
		Object.is(left.positionErrorComponent, right.positionErrorComponent) &&
		Object.is(left.fallbackErrorComponent, right.fallbackErrorComponent)
	);
}

/** Structural selection key for `VormaPositionSlot`. */
export type PositionSlotKey = {
	readonly positionIndex: number;
	readonly trackRevision: boolean;
};

const positionSlotAtomFamily = Atom.family((key: PositionSlotKey) => {
	const { positionIndex, trackRevision } = key;
	return Atom.withEquality(
		Atom.readable((get): PositionSlotSnapshot => {
			const frame = get(committedFrameAtom);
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
		(left, right) => equalsPositionSlot(left, right, trackRevision),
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

const invalidLinkStateAtomFamily = Atom.family((msg: string) => {
	const failure: Result.Result<LinkState, InvalidTargetError> = Result.fail(
		new InvalidTargetError({ msg }),
	);
	return Atom.readable(() => failure);
});

const validLinkStateResultAtomFamily = Atom.family((key: LinkAtomKey) => {
	const stateAtom = linkStateAtomFamily(key);
	return Atom.readable(
		(get): Result.Result<LinkState, InvalidTargetError> => {
			return Result.succeed(get(stateAtom));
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
		const raw = selection as RawTarget & {
			readonly linkStateRules?: LinkStateRules;
		};
		const resolved = toHref(selection as NavTarget);
		if (Result.isFailure(resolved)) {
			return invalidLinkStateAtomFamily(resolved.failure.msg);
		}
		return validLinkStateResultAtomFamily(
			makeLinkAtomKey({
				href: resolved.success,
				targetPattern: raw.pattern,
				rules: raw.linkStateRules,
			}),
		);
	},
	{
		name: EFFECT_UI_CONTRACT.sharedKeyNames.linkState,
	},
);
