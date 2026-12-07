import * as Option from "effect/Option";
import * as Result from "effect/Result";
import type {
	NavTarget,
	PatternMatch,
	RawTarget,
	ViewPattern,
} from "../protocol/generated-types.ts";
import { canonicalizeRequestPath } from "../protocol/path.ts";
import { readDocumentBaseHref, resolveTargetHref } from "./targets.ts";
import type { ClientState } from "./types.ts";

/** Matching rules controlling how a link computes its active and pending states. */
export type LinkStateRules = {
	/** Reports neither active nor pending. */
	readonly skipMatching?: boolean;
	/** When true, exact matching also requires identical URL search parameters. */
	readonly includeSearch?: boolean;
	/** When true, exact matching also requires an identical URL hash fragment. */
	readonly includeHash?: boolean;
};

/** Active and pending matching status for a navigation link. */
export type LinkState = {
	/** Match status against the committed page URL and route patterns. */
	readonly active: { readonly exact: boolean; readonly ancestor: boolean };
	/** Match status against the currently pending navigation target, if any. */
	readonly pending: { readonly exact: boolean; readonly ancestor: boolean };
};

const NO_MATCH: LinkState = {
	active: { exact: false, ancestor: false },
	pending: { exact: false, ancestor: false },
};

type ParsedHref = { readonly url: URL; readonly path: string | null };

function parseHref(href: string, base: string | URL): ParsedHref {
	const url = new URL(href, base);
	const path = canonicalizeRequestPath(url.pathname);
	return { url, path: Result.isSuccess(path) ? path.success : null };
}

function checkExactMatch(input: {
	readonly target: ParsedHref;
	readonly compared: ParsedHref;
	readonly rules: LinkStateRules;
}): boolean {
	const { target, compared, rules } = input;
	return (
		target.path !== null &&
		target.path === compared.path &&
		(rules.includeSearch !== true ||
			target.url.search === compared.url.search) &&
		(rules.includeHash !== true || target.url.hash === compared.url.hash)
	);
}

function checkAncestorMatch(input: {
	readonly target: ParsedHref;
	readonly compared: ParsedHref;
	readonly targetPattern: string | undefined;
	readonly comparedPatterns: ReadonlyArray<string> | undefined;
}): boolean {
	const { target, compared, targetPattern, comparedPatterns } = input;
	if (target.path === null || compared.path === null) {
		return false;
	}
	const prefix = target.path === "/" ? "/" : `${target.path}/`;
	return (
		target.path !== compared.path &&
		(prefix === "/" || compared.path.startsWith(prefix)) &&
		(targetPattern === undefined ||
			comparedPatterns === undefined ||
			comparedPatterns.includes(targetPattern))
	);
}

/**
 * The parts of the client state that a link's state reads: the committed
 * page's href and patterns, and the pending navigation's href.
 */
export type LinkStateFacts = {
	/** Full href of the committed page. */
	readonly committedHref: string;
	/** Ordered route patterns matched by the committed page. */
	readonly committedPatterns: ReadonlyArray<string>;
	/** Full href of the in-flight navigation target, or `undefined` when idle. */
	readonly pendingHref: string | undefined;
};

const linkStateFactsByState = new WeakMap<ClientState, LinkStateFacts>();

/** Selects the link state facts of a client state; every caller receives the same object for the same state. */
export function selectLinkStateFacts(state: ClientState): LinkStateFacts {
	const known = linkStateFactsByState.get(state);
	if (known !== undefined) {
		return known;
	}
	const facts: LinkStateFacts = {
		committedHref: state.page.href,
		committedPatterns: state.page.matches.map((match) => match.pattern),
		pendingHref: state.nav?.href,
	};
	linkStateFactsByState.set(state, facts);
	return facts;
}

/** Computes both `LinkState` and `isCurrentPage` (for `aria-current="page"`) in one pass. */
export function computeLinkStateWithCurrentPage(input: {
	readonly href: string;
	readonly targetPattern: string | undefined;
	readonly facts: LinkStateFacts;
	readonly rules: LinkStateRules | undefined;
}): { readonly state: LinkState; readonly isCurrentPage: boolean } {
	const { facts, rules } = input;
	if (rules?.skipMatching === true) {
		return { state: NO_MATCH, isCurrentPage: false };
	}
	const committed = Result.try(() =>
		parseHref(facts.committedHref, readDocumentBaseHref()),
	);
	if (Result.isFailure(committed)) {
		return { state: NO_MATCH, isCurrentPage: false };
	}
	const baseUrl = committed.success.url;
	const parsed = Result.try(() => parseHref(input.href, baseUrl));
	if (
		Result.isFailure(parsed) ||
		parsed.success.url.origin !== baseUrl.origin
	) {
		return { state: NO_MATCH, isCurrentPage: false };
	}
	const appliedRules: LinkStateRules = rules ?? {};
	const targetHref = parsed.success;
	const pendingText = facts.pendingHref;
	const pending =
		pendingText === undefined
			? undefined
			: Result.try(() => parseHref(pendingText, baseUrl));
	const pendingHref =
		pending !== undefined && Result.isSuccess(pending)
			? pending.success
			: undefined;
	const state: LinkState = {
		active: {
			exact: checkExactMatch({
				target: targetHref,
				compared: committed.success,
				rules: appliedRules,
			}),
			ancestor: checkAncestorMatch({
				target: targetHref,
				compared: committed.success,
				targetPattern: input.targetPattern,
				comparedPatterns: facts.committedPatterns,
			}),
		},
		pending: {
			exact:
				pendingHref !== undefined &&
				checkExactMatch({
					target: targetHref,
					compared: pendingHref,
					rules: appliedRules,
				}),
			ancestor:
				pendingHref !== undefined &&
				checkAncestorMatch({
					target: targetHref,
					compared: pendingHref,
					targetPattern: input.targetPattern,
					comparedPatterns: undefined,
				}),
		},
	};
	const isCurrentPage = checkExactMatch({
		target: targetHref,
		compared: committed.success,
		rules: { ...appliedRules, includeSearch: true, includeHash: false },
	});
	return { state, isCurrentPage };
}

/**
 * The active and pending facts of an href under its rules. An href on another
 * origin, an href that does not parse, and rules that skip matching are
 * neither active nor pending. `targetPattern` is the target's pattern, which
 * an ancestor match requires among the committed page's patterns.
 */
export function computeLinkState(input: {
	readonly href: string;
	readonly targetPattern: string | undefined;
	readonly facts: LinkStateFacts;
	readonly rules: LinkStateRules | undefined;
}): LinkState {
	return computeLinkStateWithCurrentPage(input).state;
}

/**
 * The active and pending facts of a target under its rules. A target that
 * cannot be encoded, another origin, and a target with rules that skip matching are
 * neither active nor pending.
 */
export function getLinkState(
	state: ClientState,
	target: NavTarget,
	rules?: LinkStateRules,
): LinkState {
	const runtimeTarget = target as RawTarget;
	const resolved = resolveTargetHref(runtimeTarget);
	if (Result.isFailure(resolved)) {
		return NO_MATCH;
	}
	return computeLinkState({
		href: resolved.success,
		targetPattern: runtimeTarget.pattern,
		facts: selectLinkStateFacts(state),
		rules,
	});
}

/** The match for a pattern in the committed page, with its exact types. */
export function getPatternMatch<Pattern extends ViewPattern>(
	state: ClientState,
	pattern: Pattern,
): Option.Option<PatternMatch<Pattern>> {
	const found = state.page.matches.find(
		(match) => match.pattern === pattern,
	) as PatternMatch<Pattern> | undefined;
	return Option.fromNullishOr(found);
}
