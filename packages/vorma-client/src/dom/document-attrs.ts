import * as Result from "effect/Result";
import type { DocumentAttrs } from "../protocol/wire.ts";

/*
Vorma manages the attributes of `html`, `head`, and `body` that the server
resolves for the current page. A commit sets the destination's attributes and
removes those that the previous page set and the destination does not, so
attributes that other code sets stay untouched.
*/

type ElementAttrPlan = {
	readonly element: Element;
	readonly removals: ReadonlyArray<string>;
	readonly updates: ReadonlyArray<readonly [string, string]>;
};

/** Pre-validated document attribute diff that has not yet mutated the DOM. */
export type DocumentAttrsPlan = {
	readonly operations: ReadonlyArray<ElementAttrPlan>;
};

/**
 * Validates destination attribute names on a detached element and computes the
 * live DOM diff without mutating `html`, `head`, or `body`.
 */
export function planDocumentAttrs(input: {
	readonly previous: DocumentAttrs;
	readonly next: DocumentAttrs;
}): Result.Result<DocumentAttrsPlan, unknown> {
	return Result.try(() => {
		const elements = [
			[document.documentElement, "html"],
			[document.head, "head"],
			[document.body, "body"],
		] as const;
		const validator = document.createElement("div");
		const operations: Array<ElementAttrPlan> = [];
		for (const [element, section] of elements) {
			const previous = input.previous[section];
			const next = input.next[section];
			const removals: Array<string> = [];
			for (const name of Object.keys(previous)) {
				if (!Object.hasOwn(next, name)) {
					removals.push(name);
				}
			}
			const updates: Array<readonly [string, string]> = [];
			for (const [name, value] of Object.entries(next)) {
				if (element.getAttribute(name) !== value) {
					validator.setAttribute(name, "");
					updates.push([name, value]);
				}
			}
			operations.push({ element, removals, updates });
		}
		return { operations };
	});
}

/** Applies a previously planned document attribute update to `html`, `head`, and `body`. */
export function applyDocumentAttrsPlan(
	plan: DocumentAttrsPlan,
): Result.Result<void, unknown> {
	return Result.try(() => {
		for (const operation of plan.operations) {
			for (const name of operation.removals) {
				operation.element.removeAttribute(name);
			}
			for (const [name, value] of operation.updates) {
				operation.element.setAttribute(name, value);
			}
		}
	});
}

/** Applies the destination's attributes; `previous` holds the attributes that Vorma set for the committed page. */
export function applyDocumentAttrs(input: {
	readonly previous: DocumentAttrs;
	readonly next: DocumentAttrs;
}): Result.Result<void, unknown> {
	const planned = planDocumentAttrs(input);
	if (Result.isFailure(planned)) {
		return Result.fail(planned.failure);
	}
	return applyDocumentAttrsPlan(planned.success);
}
