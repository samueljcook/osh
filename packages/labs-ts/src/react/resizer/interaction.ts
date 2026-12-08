import * as Result from "effect/Result";
import {
	useCallback,
	useRef,
	type PointerEvent as ReactPointerEvent,
} from "react";
import {
	type ResizeEdge,
	type InteractionTarget,
	type PendingHover,
	type HoverState,
	type DragOwnership,
	type ResizeGroupState,
	getResizableRegionState,
	testEdgeIsHorizontal,
	toResizeDirection,
	applyRegionSizeUpdate,
} from "./group.ts";

type RegisteredGrabArea = {
	groupState: ResizeGroupState;
	target: InteractionTarget;
};

const registeredGrabAreas = new WeakMap<Element, RegisteredGrabArea>();

function toPointerCoordinate(edge: ResizeEdge, event: ReactPointerEvent) {
	return testEdgeIsHorizontal(edge) ? event.clientX : event.clientY;
}

function testTargetsShareRegion({
	first,
	second,
}: {
	first: InteractionTarget;
	second: InteractionTarget;
}) {
	return first.regions.some((region) => second.regions.includes(region));
}

function toVisibleHoverTarget(hover: HoverState): InteractionTarget | null {
	return hover.kind === "visible" || hover.kind === "replacing"
		? hover.target
		: null;
}

function getHoveredTarget(
	groupState: ResizeGroupState,
): InteractionTarget | null {
	return toVisibleHoverTarget(groupState.hover);
}

function getPendingHover(groupState: ResizeGroupState): PendingHover | null {
	const hover = groupState.hover;
	return hover.kind === "waiting" || hover.kind === "replacing"
		? hover.pending
		: null;
}

function setHoverState(groupState: ResizeGroupState, hover: HoverState) {
	groupState.hover = hover;
	groupState.hoveredTargetValue.setValue(toVisibleHoverTarget(hover));
}

function cancelPendingHover(groupState: ResizeGroupState) {
	const hover = groupState.hover;
	switch (hover.kind) {
		case "waiting":
			globalThis.clearTimeout(hover.pending.timeoutId);
			setHoverState(groupState, { kind: "none" });
			return;
		case "replacing":
			globalThis.clearTimeout(hover.pending.timeoutId);
			setHoverState(groupState, {
				kind: "visible",
				target: hover.target,
			});
			return;
		case "none":
		case "visible":
			return;
	}
}

function commitHover(
	groupState: ResizeGroupState,
	target: InteractionTarget | null,
) {
	cancelPendingHover(groupState);
	setHoverState(
		groupState,
		target === null ? { kind: "none" } : { kind: "visible", target },
	);
}

function scheduleHover(
	groupState: ResizeGroupState,
	target: InteractionTarget,
	activateAt: number,
) {
	const remainingDelay = Math.max(0, activateAt - performance.now());
	if (remainingDelay === 0) {
		commitHover(groupState, target);
		return;
	}
	const previous = getHoveredTarget(groupState);
	const pending: PendingHover = {
		target,
		activateAt,
		timeoutId: globalThis.setTimeout(() => {
			if (getPendingHover(groupState) !== pending) {
				return;
			}
			setHoverState(groupState, { kind: "visible", target });
		}, remainingDelay),
	};
	setHoverState(
		groupState,
		previous === null
			? { kind: "waiting", pending }
			: { kind: "replacing", target: previous, pending },
	);
}

function requestHover(groupState: ResizeGroupState, target: InteractionTarget) {
	const currentTarget = getHoveredTarget(groupState);
	if (currentTarget?.identity === target.identity) {
		cancelPendingHover(groupState);
		return;
	}
	if (
		currentTarget &&
		testTargetsShareRegion({ first: currentTarget, second: target })
	) {
		commitHover(groupState, target);
		return;
	}
	const pendingHover = getPendingHover(groupState);
	if (
		pendingHover &&
		testTargetsShareRegion({ first: pendingHover.target, second: target })
	) {
		const activateAt = pendingHover.activateAt;
		cancelPendingHover(groupState);
		scheduleHover(groupState, target, activateAt);
		return;
	}
	cancelPendingHover(groupState);
	scheduleHover(
		groupState,
		target,
		performance.now() + groupState.hoverDelayMillis,
	);
}

function findRegisteredGrabArea(target: EventTarget | null) {
	let element = target instanceof Element ? target : null;

	while (element) {
		const registered = registeredGrabAreas.get(element);

		if (registered) {
			return registered;
		}

		element = element.parentElement;
	}

	return undefined;
}

function leaveGrabArea(
	groupState: ResizeGroupState,
	target: InteractionTarget,
	relatedTarget: EventTarget | null,
) {
	if (groupState.drag.kind !== "idle") {
		return;
	}
	const nextGrabArea = findRegisteredGrabArea(relatedTarget);
	const nextTarget =
		nextGrabArea?.groupState === groupState
			? nextGrabArea.target
			: undefined;
	const currentTarget = getHoveredTarget(groupState);
	const pendingHover = getPendingHover(groupState);

	if (pendingHover?.target.identity === target.identity) {
		if (
			nextTarget !== undefined &&
			nextTarget.identity !== currentTarget?.identity &&
			testTargetsShareRegion({
				first: pendingHover.target,
				second: nextTarget,
			})
		) {
			return;
		}
		if (
			currentTarget !== null &&
			nextTarget !== undefined &&
			(nextTarget.identity === currentTarget.identity ||
				testTargetsShareRegion({
					first: currentTarget,
					second: nextTarget,
				}))
		) {
			cancelPendingHover(groupState);
			return;
		}
		commitHover(groupState, null);
		return;
	}

	if (currentTarget?.identity !== target.identity) {
		return;
	}

	if (
		nextTarget !== undefined &&
		testTargetsShareRegion({
			first: currentTarget,
			second: nextTarget,
		})
	) {
		return;
	}

	commitHover(groupState, null);
}

function setDragState(groupState: ResizeGroupState, drag: DragOwnership) {
	groupState.drag = drag;
	groupState.activeTargetValue.setValue(
		drag.kind === "dragging" ? drag.drag.target : null,
	);
}

function clearTargetInteraction({
	groupState,
	target,
}: {
	groupState: ResizeGroupState;
	target: InteractionTarget;
}): void {
	const ownership = groupState.drag;
	if (
		ownership.kind === "dragging" &&
		ownership.drag.target.identity === target.identity
	) {
		const { pointerId, element } = ownership.drag;
		setDragState(groupState, { kind: "idle" });
		if (element.hasPointerCapture(pointerId)) {
			element.releasePointerCapture(pointerId);
		}
	}
	if (getPendingHover(groupState)?.target.identity === target.identity) {
		cancelPendingHover(groupState);
	}
	if (getHoveredTarget(groupState)?.identity === target.identity) {
		commitHover(groupState, null);
	}
}

export function useGrabAreaInteraction({
	groupState,
	target,
	isDisabled,
}: {
	groupState: ResizeGroupState;
	target: InteractionTarget;
	isDisabled: boolean;
}) {
	function finishDragging(pointerId: number) {
		const ownership = groupState.drag;
		if (
			ownership.kind !== "dragging" ||
			ownership.drag.pointerId !== pointerId ||
			ownership.drag.target.identity !== target.identity
		) {
			return;
		}
		setDragState(groupState, { kind: "idle" });
		const { element } = ownership.drag;
		if (element.hasPointerCapture(pointerId)) {
			element.releasePointerCapture(pointerId);
		}
	}

	const registered = useRef<HTMLDivElement | null>(null);
	const registerGrabArea = useCallback(
		(element: HTMLDivElement | null) => {
			if (registered.current !== null) {
				registeredGrabAreas.delete(registered.current);
				registered.current = null;
				clearTargetInteraction({ groupState, target });
			}
			if (element !== null && !isDisabled) {
				registeredGrabAreas.set(element, { groupState, target });
				registered.current = element;
			}
		},
		[groupState, isDisabled, target],
	);

	return {
		ref: registerGrabArea,
		onPointerEnter: () => {
			if (!isDisabled && groupState.drag.kind === "idle") {
				requestHover(groupState, target);
			}
		},
		onPointerLeave: (event: ReactPointerEvent<HTMLDivElement>) => {
			if (!isDisabled && groupState.drag.kind === "idle") {
				leaveGrabArea(groupState, target, event.relatedTarget);
			}
		},
		onPointerDown: (event: ReactPointerEvent<HTMLDivElement>) => {
			if (
				isDisabled ||
				!event.isPrimary ||
				event.button !== 0 ||
				groupState.drag.kind !== "idle"
			) {
				return;
			}
			const element = event.currentTarget;
			const pointerId = event.pointerId;
			commitHover(groupState, target);
			const captured = Result.try(() => {
				return element.setPointerCapture(pointerId);
			});
			if (Result.isFailure(captured)) {
				globalThis.reportError(captured.failure);
				return;
			}
			setDragState(groupState, {
				kind: "dragging",
				drag: {
					target,
					element,
					pointerId,
					positions: target.regions.map((region) => {
						const state = getResizableRegionState(region);
						const startSize = state.sizeValue.getValue();
						const restoreSizeOnCollapse =
							state.collapse.kind === "collapsible" &&
							state.collapse.expansion.kind === "collapsed"
								? state.collapse.expansion.restoreSize
								: startSize;
						return {
							state,
							startCoordinate: toPointerCoordinate(
								state.edge,
								event,
							),
							startSize,
							restoreSizeOnCollapse,
						};
					}),
				},
			});
		},
		onPointerMove: (event: ReactPointerEvent<HTMLDivElement>) => {
			if (isDisabled) {
				return;
			}
			const ownership = groupState.drag;
			if (
				ownership.kind !== "dragging" ||
				ownership.drag.target.identity !== target.identity ||
				ownership.drag.pointerId !== event.pointerId
			) {
				return;
			}
			for (const {
				state,
				startCoordinate,
				startSize,
				restoreSizeOnCollapse,
			} of ownership.drag.positions) {
				const delta =
					toPointerCoordinate(state.edge, event) - startCoordinate;
				const nextSize =
					startSize + delta * toResizeDirection(state.edge);
				if (!Number.isFinite(nextSize)) {
					continue;
				}
				applyRegionSizeUpdate({
					state,
					nextSize,
					allowSnapCollapse: true,
					restoreSizeOnCollapse,
				});
			}
		},
		onPointerUp: (event: ReactPointerEvent<HTMLDivElement>) =>
			finishDragging(event.pointerId),
		onPointerCancel: (event: ReactPointerEvent<HTMLDivElement>) =>
			finishDragging(event.pointerId),
		onLostPointerCapture: (event: ReactPointerEvent<HTMLDivElement>) =>
			finishDragging(event.pointerId),
	};
}
