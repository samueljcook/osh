import type * as Context from "effect/Context";
import * as Option from "effect/Option";
import * as Atom from "effect/reactivity/Atom";
import * as Result from "effect/Result";
import type {
	AnyPatternMatch,
	NavTarget,
	PatternMatch,
	RawTarget,
	ViewPattern,
} from "../protocol/generated-types.ts";
import {
	INITIAL_CORE_STATE,
	type CommittedFrame,
	type CoreState,
	type Frame,
} from "./core-state.ts";
import { InvalidTargetError } from "./errors.ts";
import {
	computeLinkStateWithCurrentPage,
	selectLinkStateFacts,
	type LinkState,
	type LinkStateRules,
} from "./link-state.ts";
import { resolveTargetHref } from "./targets.ts";
import type {
	BuildSkew,
	ClientState,
	NavState,
	PageState,
	RevalidationState,
	WorkState,
} from "./types.ts";

/*
All reactive state for a mounted Vorma client lives inside its own
`AtomRegistry` instance, keyed by module-level `Atom` definitions. No mutable
state is stored at module scope, so concurrent clients and parallel tests stay
strictly isolated.
*/

/** Authoritative internal state atom populated per client `AtomRegistry`. */
export const coreStateAtom: Atom.Writable<CoreState> = Atom.make<CoreState>(
	INITIAL_CORE_STATE,
).pipe(Atom.keepAlive);

/** Assembled Effect services for a mounted client (`VormaClient | AtomRegistry | Services`). */
export const applicationContextsAtom: Atom.Writable<
	Option.Option<Context.Context<never>>
> = Atom.make<Option.Option<Context.Context<never>>>(Option.none()).pipe(
	Atom.keepAlive,
);

/** Authoritative internal global query-refresh epoch incremented by revalidation and full invalidation. */
export const writableRefreshEpochAtom: Atom.Writable<number> = Atom.make(
	0,
).pipe(Atom.keepAlive, Atom.setLazy(false));

/** Global query-refresh epoch incremented by revalidation and full invalidation. */
export const refreshEpochAtom: Atom.Atom<number> = Atom.readable((get) =>
	get(writableRefreshEpochAtom),
);

/** Per-endpoint query-refresh epoch incremented by scoped endpoint invalidation. */
export const endpointRefreshEpochFamily = Atom.family((_pattern: string) => {
	return Atom.make(0).pipe(Atom.keepAlive, Atom.setLazy(false));
});

const pageByFrame = new WeakMap<Frame, PageState>();

function derivePage(frame: Frame, previous: PageState | undefined): PageState {
	const cached = pageByFrame.get(frame);
	if (cached !== undefined) {
		return cached;
	}
	const matches: ReadonlyArray<AnyPatternMatch> = frame.entries.map(
		(entry) => entry.match,
	);
	const reused =
		previous !== undefined &&
		previous.matches.length === matches.length &&
		previous.matches.every((match, index) => match === matches[index])
			? previous.matches
			: matches;
	const page: PageState = {
		href: frame.href,
		historyEntryKey: frame.entryKey,
		historyState: frame.historyState,
		matches: reused,
		error: frame.error?.error,
		commitReason: frame.commitReason,
	};
	pageByFrame.set(frame, page);
	return page;
}

/** Committed frame atom consumed by renderer adapters (`React` and `Effect UI`). */
export const committedFrameAtom: Atom.Atom<CommittedFrame | undefined> =
	Atom.readable((get) => get(coreStateAtom).frame);

function equalsOptionRef<A>(
	left: Option.Option<A>,
	right: Option.Option<A>,
): boolean {
	return Option.isNone(left)
		? Option.isNone(right)
		: Option.isSome(right) && Object.is(left.value, right.value);
}

/** Derived public `PageState` atom; `Option.none()` before the first page commits. */
export const pageStateAtom: Atom.Atom<Option.Option<PageState>> =
	Atom.withEquality(
		Atom.readable((get) => {
			const frame = get(coreStateAtom).frame;
			if (frame === undefined) {
				return Option.none();
			}
			return Option.some(derivePage(frame, undefined));
		}),
		equalsOptionRef,
	);

/** Derived navigation state atom (`pending` and `lastResult`). */
export const navStateAtom: Atom.Atom<NavState> = Atom.withEquality(
	Atom.readable((get) => {
		const core = get(coreStateAtom);
		return {
			pending: Option.fromNullishOr(core.nav),
			lastResult: Option.fromNullishOr(core.lastNavResult),
		};
	}),
	(left, right) => {
		return (
			equalsOptionRef(left.pending, right.pending) &&
			equalsOptionRef(left.lastResult, right.lastResult)
		);
	},
);

/** Derived revalidation state atom. */
export const revalidationStateAtom: Atom.Atom<RevalidationState> =
	Atom.readable((get) => get(coreStateAtom).revalidation);

/** Derived boolean atom indicating whether the debounced work indicator is visible. */
export const workIndicatorActiveAtom: Atom.Atom<boolean> = Atom.readable(
	(get) => get(coreStateAtom).workIndicatorVisible,
);

/** Derived active-work state atom (prefetches, endpoint calls, and work indicator visibility). */
export const workStateAtom: Atom.Atom<WorkState> = Atom.withEquality(
	Atom.readable((get) => {
		const core = get(coreStateAtom);
		return {
			prefetches: core.prefetches,
			apiEndpointCalls: core.apiEndpointCalls,
			workIndicatorVisible: core.workIndicatorVisible,
		};
	}),
	(left, right) => {
		return (
			Object.is(left.prefetches, right.prefetches) &&
			Object.is(left.apiEndpointCalls, right.apiEndpointCalls) &&
			left.workIndicatorVisible === right.workIndicatorVisible
		);
	},
);

/** Derived build-skew atom; `Option.some(skew)` once build skew has been detected. */
export const buildSkewAtom: Atom.Atom<Option.Option<BuildSkew>> =
	Atom.withEquality(
		Atom.readable((get) =>
			Option.fromNullishOr(get(coreStateAtom).buildSkew),
		),
		equalsOptionRef,
	);

/** Derived full `ClientState` snapshot atom; `Option.none()` before the first page commits. */
export const clientStateAtom: Atom.Atom<Option.Option<ClientState>> =
	Atom.withEquality(
		Atom.readable((get) => {
			const core = get(coreStateAtom);
			if (core.frame === undefined) {
				return Option.none();
			}
			const page = derivePage(core.frame, undefined);
			return Option.some<ClientState>({
				page,
				nav: core.nav,
				lastNavResult: core.lastNavResult,
				revalidation: core.revalidation,
				prefetches: core.prefetches,
				apiEndpointCalls: core.apiEndpointCalls,
				workIndicator: { visible: core.workIndicatorVisible },
				buildSkew: core.buildSkew,
			});
		}),
		(left, right) => {
			if (Option.isNone(left)) {
				return Option.isNone(right);
			}
			if (Option.isNone(right)) {
				return false;
			}
			const l = left.value;
			const r = right.value;
			return (
				Object.is(l.page, r.page) &&
				Object.is(l.nav, r.nav) &&
				Object.is(l.lastNavResult, r.lastNavResult) &&
				Object.is(l.revalidation, r.revalidation) &&
				Object.is(l.prefetches, r.prefetches) &&
				Object.is(l.apiEndpointCalls, r.apiEndpointCalls) &&
				l.workIndicator.visible === r.workIndicator.visible &&
				Object.is(l.buildSkew, r.buildSkew)
			);
		},
	);

/** Internal family yielding the matched entry for a route pattern from `pageStateAtom`. */
export const patternMatchAtomFamily: (
	pattern: string,
) => Atom.Atom<Option.Option<AnyPatternMatch>> = Atom.family(
	(pattern: string): Atom.Atom<Option.Option<AnyPatternMatch>> => {
		return Atom.withEquality(
			Atom.readable((get): Option.Option<AnyPatternMatch> => {
				const page = get(pageStateAtom);
				if (Option.isNone(page)) {
					return Option.none();
				}
				const found = page.value.matches.find(
					(match) => match.pattern === pattern,
				);
				return Option.fromNullishOr(found);
			}),
			equalsOptionRef,
		);
	},
);

/** Read-only atom for one pattern's committed match, with its exact generated types. */
export function getPatternMatchAtom<Pattern extends ViewPattern>(
	pattern: Pattern,
): Atom.Atom<Option.Option<PatternMatch<Pattern>>> {
	return patternMatchAtomFamily(pattern) as Atom.Atom<
		Option.Option<PatternMatch<Pattern>>
	>;
}

const NO_LINK_MATCH: LinkState = {
	active: { exact: false, ancestor: false },
	pending: { exact: false, ancestor: false },
};

/** Per-link snapshot consumed by React `<Link>` and Effect UI `Link` via `Atom.family`. */
export type LinkAtomSnapshot = {
	/** Active and pending match flags computed for the link target. */
	readonly state: LinkState;
	/** Whether the link matches the committed page pathname and query string for `aria-current="page"`. */
	readonly isCurrentPage: boolean;
	/** Whether the client is in the `boot-failed` state, where links degrade to plain anchors. */
	readonly bootFailed: boolean;
};

const EMPTY_LINK_SNAPSHOT: LinkAtomSnapshot = {
	state: NO_LINK_MATCH,
	isCurrentPage: false,
	bootFailed: false,
};

function equalsLinkState(left: LinkState, right: LinkState): boolean {
	return (
		left.active.exact === right.active.exact &&
		left.active.ancestor === right.active.ancestor &&
		left.pending.exact === right.pending.exact &&
		left.pending.ancestor === right.pending.ancestor
	);
}

function equalsLinkAtomSnapshot(
	left: LinkAtomSnapshot,
	right: LinkAtomSnapshot,
): boolean {
	return (
		left.bootFailed === right.bootFailed &&
		left.isCurrentPage === right.isCurrentPage &&
		equalsLinkState(left.state, right.state)
	);
}

export type LinkAtomKey = {
	readonly href: string | undefined;
	readonly targetPattern: string | undefined;
	readonly skipMatching: boolean;
	readonly includeSearch: boolean;
	readonly includeHash: boolean;
};

/** Encodes link-matching parameters into a stable string key for `Atom.family`. */
export function encodeLinkAtomKey(input: {
	readonly href: string | undefined;
	readonly targetPattern: string | undefined;
	readonly rules: LinkStateRules | undefined;
}): string {
	return JSON.stringify([
		input.href ?? null,
		input.targetPattern ?? null,
		input.rules?.skipMatching === true,
		input.rules?.includeSearch === true,
		input.rules?.includeHash === true,
	]);
}

function decodeLinkAtomKey(encoded: string): LinkAtomKey {
	const [href, targetPattern, skipMatching, includeSearch, includeHash] =
		JSON.parse(encoded) as [
			string | null,
			string | null,
			boolean,
			boolean,
			boolean,
		];
	return {
		href: href ?? undefined,
		targetPattern: targetPattern ?? undefined,
		skipMatching,
		includeSearch,
		includeHash,
	};
}

/**
 * Per-link reactive snapshot family. Because equality compares only the link's
 * own booleans, unrelated links do not notify or re-render on navigation.
 */
export const linkSnapshotAtomFamily = Atom.family((encodedKey: string) => {
	const key = decodeLinkAtomKey(encodedKey);
	const rules: LinkStateRules = {
		skipMatching: key.skipMatching,
		includeSearch: key.includeSearch,
		includeHash: key.includeHash,
	};
	return Atom.readable((get): LinkAtomSnapshot => {
		const clientState = get(clientStateAtom);
		if (Option.isNone(clientState)) {
			return EMPTY_LINK_SNAPSHOT;
		}
		const bootFailed =
			clientState.value.page.error?.kind === "boot-failure";
		if (bootFailed || key.href === undefined) {
			return {
				state: NO_LINK_MATCH,
				isCurrentPage: false,
				bootFailed,
			};
		}
		const computed = computeLinkStateWithCurrentPage({
			href: key.href,
			targetPattern: key.targetPattern,
			facts: selectLinkStateFacts(clientState.value),
			rules,
		});
		return {
			state: computed.state,
			isCurrentPage: computed.isCurrentPage,
			bootFailed: false,
		};
	}).pipe(Atom.withEquality(equalsLinkAtomSnapshot));
});

/** Per-link public `LinkState` family keyed by `encodeLinkAtomKey`. */
export const linkStateAtomFamily = Atom.family((encodedKey: string) => {
	const snapshotAtom = linkSnapshotAtomFamily(encodedKey);
	return Atom.readable((get) => get(snapshotAtom).state).pipe(
		Atom.withEquality(equalsLinkState),
	);
});

/**
 * Returns a read-only `Atom<LinkState>` for a navigation target, or an
 * `InvalidTargetError` if the target cannot be encoded.
 */
export function getLinkStateAtom(
	target: NavTarget,
	rules?: LinkStateRules,
): Result.Result<Atom.Atom<LinkState>, InvalidTargetError> {
	const runtimeTarget = target as RawTarget;
	const resolved = resolveTargetHref(runtimeTarget);
	if (Result.isFailure(resolved)) {
		return Result.fail(new InvalidTargetError({ msg: resolved.failure }));
	}
	const key = encodeLinkAtomKey({
		href: resolved.success,
		targetPattern: runtimeTarget.pattern,
		rules,
	});
	return Result.succeed(linkStateAtomFamily(key));
}
