import { DOCUMENT_PROTOCOL } from "../../protocol/constants.js";
import {
	checkNavigableHref,
	computeLinkStateWithCurrentPage,
	selectLinkStateFacts,
	type LinkStateFacts,
	type VormaAdapterHost,
} from "../adapter-api.js";
import type {
	ClientState,
	LinkStateRules,
	NavOptions,
} from "../public-client.js";

/*
The renderer-neutral part of every adapter's `Link`: single-pass link state
computation, click/pointer-down navigation with pre-nav intent reset, and
touchstart/pointerdown speculative prefetching.
*/

export type LinkBehaviorProps = {
	readonly prefetch?: "intent" | "none";
	readonly prefetchDelayMillis?: number;
	readonly navigateOnPointerDown?: boolean;
	readonly linkStateRules?: LinkStateRules;
	readonly replace?: NavOptions["replace"];
	readonly scrollToTop?: NavOptions["scrollToTop"];
	readonly scrollToHash?: NavOptions["scrollToHash"];
	readonly historyState?: unknown;
	readonly skipWorkIndicator?: boolean;
	readonly forceServerPreparation?: boolean;
};

export type LinkSelection = {
	readonly linkStateFacts: LinkStateFacts;
	readonly bootFailed: boolean;
};

const linkSelectionByState = new WeakMap<ClientState, LinkSelection>();

export function selectLinkSelection(state: ClientState): LinkSelection {
	const known = linkSelectionByState.get(state);
	if (known !== undefined) {
		return known;
	}
	const selection: LinkSelection = {
		linkStateFacts: selectLinkStateFacts(state),
		bootFailed: state.page.error?.kind === "boot-failure",
	};
	linkSelectionByState.set(state, selection);
	return selection;
}

/**
 * Computes active, pending, and `aria-current` attributes in one URL-parsing
 * pass per render.
 */
export function computeLinkStateAttrs<AriaCurrent>(input: {
	readonly href: string | undefined;
	readonly targetPattern: string | undefined;
	readonly selection: LinkSelection;
	readonly rules: LinkStateRules | undefined;
	readonly ariaCurrent: AriaCurrent | undefined;
}): Readonly<Record<string, AriaCurrent | "" | "page" | undefined>> {
	const names = DOCUMENT_PROTOCOL.attrs;
	const { href, targetPattern, rules } = input;
	const facts = input.selection.linkStateFacts;
	if (href === undefined) {
		return {
			[names.linkActiveExact]: undefined,
			[names.linkActiveAncestor]: undefined,
			[names.linkPendingExact]: undefined,
			[names.linkPendingAncestor]: undefined,
			"aria-current": input.ariaCurrent,
		};
	}
	const { state, isCurrentPage } = computeLinkStateWithCurrentPage({
		href,
		targetPattern,
		facts,
		rules,
	});
	return {
		[names.linkActiveExact]: state.active.exact ? "" : undefined,
		[names.linkActiveAncestor]: state.active.ancestor ? "" : undefined,
		[names.linkPendingExact]: state.pending.exact ? "" : undefined,
		[names.linkPendingAncestor]: state.pending.ancestor ? "" : undefined,
		"aria-current":
			input.ariaCurrent ?? (isCurrentPage ? "page" : undefined),
	};
}

export type LinkClickFacts = {
	readonly currentTarget: HTMLAnchorElement;
	readonly defaultPrevented: boolean;
	readonly metaKey: boolean;
	readonly altKey: boolean;
	readonly ctrlKey: boolean;
	readonly shiftKey: boolean;
	readonly button: number;
	readonly detail: number;
	readonly preventDefault: () => void;
};

export type LinkPointerDownFacts = LinkClickFacts & {
	readonly pointerType: string;
};

function toAsciiLowercase(text: string): string {
	return text.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
}

function readAnchorTarget(anchor: HTMLAnchorElement): string {
	const own = anchor.getAttribute("target");
	if (own !== null) {
		return own;
	}
	return (
		anchor.ownerDocument
			.querySelector("base[target]")
			?.getAttribute("target") ?? ""
	);
}

export function checkBrowserHandlesLinkClick(event: LinkClickFacts): boolean {
	const anchor = event.currentTarget;
	const target = toAsciiLowercase(readAnchorTarget(anchor));
	const href = anchor.getAttribute("href");
	return (
		event.defaultPrevented ||
		event.metaKey ||
		event.altKey ||
		event.ctrlKey ||
		event.shiftKey ||
		event.button !== 0 ||
		(target !== "" && target !== "_self") ||
		anchor.hasAttribute("download") ||
		href === null ||
		!checkNavigableHref(href)
	);
}

export type LinkBehavior = {
	readonly href: string | undefined;
	readonly prefetch: LinkBehaviorProps["prefetch"];
	readonly prefetchDelayMillis: number | undefined;
	readonly navigateOnPointerDown: boolean | undefined;
	readonly navOptions: NavOptions;
};

export type LinkInteraction = {
	readonly handleClick: (input: {
		readonly event: LinkClickFacts;
		readonly callApplicationHandlerFn: () => void;
	}) => void;
	readonly handlePointerDown: (input: {
		readonly event: LinkPointerDownFacts;
		readonly callApplicationHandlerFn: () => void;
	}) => void;
	readonly endPointerActivation: () => void;
	readonly startIntent: (source: "pointer" | "focus" | "touch") => void;
	readonly endIntent: (source: "pointer" | "focus" | "touch") => void;
	readonly cancelPointer: () => void;
	readonly reset: () => void;
};

export function createLinkInteraction(input: {
	readonly readBehaviorFn: () => LinkBehavior;
	readonly host: VormaAdapterHost;
}): LinkInteraction {
	const { readBehaviorFn, host } = input;
	let pointerActivation: "ready" | "awaiting-click" = "ready";
	const intent = host.createLinkIntent({
		getHref: () => readBehaviorFn().href,
	});
	function navigateToLinkHref(): void {
		const behavior = readBehaviorFn();
		if (behavior.href !== undefined) {
			void host.client.navigate({
				href: behavior.href,
				...behavior.navOptions,
			});
		}
	}
	return {
		handleClick: ({ event, callApplicationHandlerFn }) => {
			const suppress =
				pointerActivation === "awaiting-click" && event.detail > 0;
			pointerActivation = "ready";
			if (suppress) {
				event.preventDefault();
			}
			callApplicationHandlerFn();
			if (checkBrowserHandlesLinkClick(event)) {
				return;
			}
			event.preventDefault();
			// Navigate first so an active hover prefetch is taken by navigation,
			// then reset intent so any pending hover delay timer cannot fire later.
			navigateToLinkHref();
			intent.reset();
		},
		handlePointerDown: ({ event, callApplicationHandlerFn }) => {
			pointerActivation = "ready";
			callApplicationHandlerFn();
			const behavior = readBehaviorFn();
			if (
				event.pointerType === "touch" &&
				behavior.prefetch === "intent" &&
				checkNavigableHref(behavior.href)
			) {
				intent.start("touch", 0);
			}
			if (
				behavior.navigateOnPointerDown !== true ||
				(event.pointerType !== "mouse" &&
					event.pointerType !== "pen") ||
				checkBrowserHandlesLinkClick(event)
			) {
				return;
			}
			event.preventDefault();
			pointerActivation = "awaiting-click";
			navigateToLinkHref();
			intent.reset();
		},
		endPointerActivation: () => {
			pointerActivation = "ready";
		},
		startIntent: (source) => {
			const behavior = readBehaviorFn();
			if (
				behavior.prefetch === "intent" &&
				checkNavigableHref(behavior.href)
			) {
				intent.start(source, behavior.prefetchDelayMillis);
			}
		},
		endIntent: (source) => intent.end(source),
		cancelPointer: () => {
			pointerActivation = "ready";
			intent.cancelPointer();
		},
		reset: () => intent.reset(),
	};
}
