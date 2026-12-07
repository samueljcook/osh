import { useAtomValue } from "@effect/atom-react/Hooks";
import * as Result from "effect/Result";
import {
	useEffect,
	useLayoutEffect,
	useMemo,
	useRef,
	type ComponentProps,
	type DragEvent,
	type FocusEvent,
	type KeyboardEvent,
	type MouseEvent,
	type PointerEvent,
	type ReactElement,
	type ReactNode,
	type TouchEvent,
} from "react";
import {
	encodeLinkAtomKey,
	linkSnapshotAtomFamily,
	type NavOptions,
} from "../adapter/index.ts";
import {
	computeLinkStateAttrsFromSnapshot,
	createLinkInteraction,
	type LinkBehavior,
	type LinkBehaviorProps,
	type LinkClickFacts,
	type LinkPointerDownFacts,
} from "../engine/adapter-shared/link.ts";
import type { NavTarget } from "../engine/public-client.ts";
import type { RawTarget } from "../protocol/generated-types.ts";
import { useAdapterCtx } from "./runtime.tsx";

type AnchorProps = LinkBehaviorProps &
	Omit<ComponentProps<"a">, "href"> & {
		/** Link content rendered inside the `<a>` element. */
		readonly children?: ReactNode;
	};

/** Props accepted by the React `Link` component. */
export type LinkProps = NavTarget & AnchorProps;

type RuntimeLinkProps = RawTarget & AnchorProps;

function pickDefinedNavOptions(input: {
	readonly replace?: boolean | undefined;
	readonly scrollToTop?: boolean | undefined;
	readonly scrollToHash?: boolean | undefined;
	readonly historyState?: unknown;
	readonly skipWorkIndicator?: boolean | undefined;
	readonly forceServerPreparation?: boolean | undefined;
}): NavOptions {
	const navOptions: Record<string, unknown> = {};
	if (input.replace !== undefined) {
		navOptions["replace"] = input.replace;
	}
	if (input.scrollToTop !== undefined) {
		navOptions["scrollToTop"] = input.scrollToTop;
	}
	if (input.scrollToHash !== undefined) {
		navOptions["scrollToHash"] = input.scrollToHash;
	}
	if (input.historyState !== undefined) {
		navOptions["historyState"] = input.historyState;
	}
	if (input.skipWorkIndicator !== undefined) {
		navOptions["skipWorkIndicator"] = input.skipWorkIndicator;
	}
	if (input.forceServerPreparation !== undefined) {
		navOptions["forceServerPreparation"] = input.forceServerPreparation;
	}
	return navOptions as NavOptions;
}

/**
 * React navigation link backed by Vorma's client router and per-link
 * `linkSnapshotAtomFamily` subscriptions. Unrelated links do not re-render when
 * other routes become active or pending.
 */
export function Link(props: LinkProps): ReactElement {
	const { host, defaultLinkProps } = useAdapterCtx();
	const {
		href: targetHref,
		pattern,
		params,
		splatValues,
		input,
		hash,
		prefetch,
		prefetchDelayMillis,
		navigateOnPointerDown,
		linkStateRules,
		replace,
		scrollToTop,
		scrollToHash,
		historyState,
		skipWorkIndicator,
		forceServerPreparation,
		children,
		onClick,
		onPointerDown,
		onKeyDown,
		onDragStart,
		onPointerEnter,
		onPointerLeave,
		onFocus,
		onBlur,
		onTouchStart,
		onPointerCancel,
		onTouchCancel,
		"aria-current": ariaCurrent,
		...restAnchorProps
	} = { ...defaultLinkProps, ...props } as RuntimeLinkProps;

	const resolved = host.client.toHref({
		href: targetHref,
		pattern,
		params,
		splatValues,
		input,
		hash,
	} as NavTarget);
	const href = Result.isSuccess(resolved) ? resolved.success : undefined;
	const invalidMsg = Result.isFailure(resolved)
		? resolved.failure.msg
		: undefined;

	const linkKey = encodeLinkAtomKey({
		href,
		targetPattern: pattern,
		rules: linkStateRules,
	});
	const snapshot = useAtomValue(linkSnapshotAtomFamily(linkKey));

	const behavior: LinkBehavior = {
		href,
		prefetch,
		prefetchDelayMillis,
		navigateOnPointerDown,
		navOptions: pickDefinedNavOptions({
			replace,
			scrollToTop,
			scrollToHash,
			historyState,
			skipWorkIndicator,
			forceServerPreparation,
		}),
	};
	const behaviorRef = useRef(behavior);
	useLayoutEffect(() => {
		behaviorRef.current = behavior;
	});

	const interaction = useMemo(() => {
		return createLinkInteraction({
			host,
			readBehaviorFn: () => behaviorRef.current,
		});
	}, [host]);

	useEffect(() => {
		return () => {
			interaction.reset();
		};
	}, [interaction]);

	const lastReportedInvalidRef = useRef<string | undefined>(undefined);
	useEffect(() => {
		if (
			invalidMsg !== undefined &&
			invalidMsg !== lastReportedInvalidRef.current
		) {
			lastReportedInvalidRef.current = invalidMsg;
			host.reportLinkFailure(new Error(invalidMsg));
		} else if (invalidMsg === undefined) {
			lastReportedInvalidRef.current = undefined;
		}
	}, [host, invalidMsg]);

	if (snapshot.bootFailed) {
		return (
			<a
				href={href}
				aria-current={ariaCurrent}
				onClick={onClick}
				onPointerDown={onPointerDown}
				onKeyDown={onKeyDown}
				onDragStart={onDragStart}
				onPointerEnter={onPointerEnter}
				onPointerLeave={onPointerLeave}
				onFocus={onFocus}
				onBlur={onBlur}
				onTouchStart={onTouchStart}
				onPointerCancel={onPointerCancel}
				onTouchCancel={onTouchCancel}
				{...restAnchorProps}
			>
				{children}
			</a>
		);
	}

	const stateAttrs = computeLinkStateAttrsFromSnapshot({
		snapshot,
		ariaCurrent,
	});

	function handleClick(event: MouseEvent<HTMLAnchorElement>): void {
		interaction.handleClick({
			event: {
				currentTarget: event.currentTarget,
				get defaultPrevented() {
					return event.defaultPrevented;
				},
				metaKey: event.metaKey,
				altKey: event.altKey,
				ctrlKey: event.ctrlKey,
				shiftKey: event.shiftKey,
				button: event.button,
				detail: event.detail,
				preventDefault: () => event.preventDefault(),
			} satisfies LinkClickFacts,
			callApplicationHandlerFn: () => {
				onClick?.(event);
			},
		});
	}

	function handlePointerDown(event: PointerEvent<HTMLAnchorElement>): void {
		interaction.handlePointerDown({
			event: {
				currentTarget: event.currentTarget,
				get defaultPrevented() {
					return event.defaultPrevented;
				},
				metaKey: event.metaKey,
				altKey: event.altKey,
				ctrlKey: event.ctrlKey,
				shiftKey: event.shiftKey,
				button: event.button,
				detail: event.detail,
				pointerType: event.pointerType,
				preventDefault: () => event.preventDefault(),
			} satisfies LinkPointerDownFacts,
			callApplicationHandlerFn: () => {
				onPointerDown?.(event);
			},
		});
	}

	function handleKeyDown(event: KeyboardEvent<HTMLAnchorElement>): void {
		interaction.endPointerActivation();
		onKeyDown?.(event);
	}

	function handleDragStart(event: DragEvent<HTMLAnchorElement>): void {
		interaction.endPointerActivation();
		onDragStart?.(event);
	}

	function handlePointerEnter(event: PointerEvent<HTMLAnchorElement>): void {
		interaction.startIntent("pointer");
		onPointerEnter?.(event);
	}

	function handlePointerLeave(event: PointerEvent<HTMLAnchorElement>): void {
		interaction.endIntent("pointer");
		onPointerLeave?.(event);
	}

	function handleFocus(event: FocusEvent<HTMLAnchorElement>): void {
		interaction.startIntent("focus");
		onFocus?.(event);
	}

	function handleBlur(event: FocusEvent<HTMLAnchorElement>): void {
		interaction.endIntent("focus");
		onBlur?.(event);
	}

	function handleTouchStart(event: TouchEvent<HTMLAnchorElement>): void {
		interaction.startIntent("touch");
		onTouchStart?.(event);
	}

	function handlePointerCancel(event: PointerEvent<HTMLAnchorElement>): void {
		interaction.cancelPointer();
		onPointerCancel?.(event);
	}

	function handleTouchCancel(event: TouchEvent<HTMLAnchorElement>): void {
		interaction.cancelPointer();
		onTouchCancel?.(event);
	}

	return (
		<a
			href={href}
			{...restAnchorProps}
			{...stateAttrs}
			onClick={handleClick}
			onPointerDown={handlePointerDown}
			onKeyDown={handleKeyDown}
			onDragStart={handleDragStart}
			onPointerEnter={handlePointerEnter}
			onPointerLeave={handlePointerLeave}
			onFocus={handleFocus}
			onBlur={handleBlur}
			onTouchStart={handleTouchStart}
			onPointerCancel={handlePointerCancel}
			onTouchCancel={handleTouchCancel}
		>
			{children}
		</a>
	);
}
