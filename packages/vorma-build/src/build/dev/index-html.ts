import { Result } from "effect";
import { parse, type DefaultTreeAdapterTypes } from "parse5";
import { resolveDocumentUrls } from "./document-urls.js";

/** Plugin output in the three places where Vorma renders it in the application document. */
export type IndexHtmlParts = {
	readonly headHtml: string;
	readonly bodyPrependHtml: string;
	readonly bodyHtml: string;
};

// A flow element in the head can implicitly open the body. The comments
// identify the original injection positions even when the HTML tree builder
// moves a plugin's nodes.
const BEFORE_HEAD = "<!--vorma-before-head-->";
const BETWEEN_ELEMENTS = "<!--vorma-between-head-and-body-->";
const BODY_SEPARATOR = "<!--vorma-body-separator-->";
const AFTER_BODY = "<!--vorma-after-body-->";
const TEMPLATE_MARKERS = new Set([
	BEFORE_HEAD,
	BETWEEN_ELEMENTS,
	BODY_SEPARATOR,
	AFTER_BODY,
]);
export const INDEX_HTML_TEMPLATE = `${BEFORE_HEAD}<head></head>${BETWEEN_ELEMENTS}<body>${BODY_SEPARATOR}</body>${AFTER_BODY}`;

export function readIndexHtmlParts(input: {
	readonly html: string;
	readonly moduleServerOrigin: string;
}): Result.Result<IndexHtmlParts, string> {
	const { html } = input;
	const document = parse(html, { sourceCodeLocationInfo: true });
	const elements: Array<DefaultTreeAdapterTypes.Element> = [];
	const markers = new Map<
		string,
		{ startOffset: number; endOffset: number }
	>();
	const pending = [...document.childNodes];
	for (let node = pending.pop(); node; node = pending.pop()) {
		if ("tagName" in node) {
			elements.push(node);
			for (const child of node.childNodes) {
				pending.push(child);
			}
		} else if ("data" in node && node.sourceCodeLocation) {
			const span = node.sourceCodeLocation;
			const marker = html.slice(span.startOffset, span.endOffset);
			if (!TEMPLATE_MARKERS.has(marker)) {
				continue;
			}
			if (markers.has(marker)) {
				return Result.fail(
					`A plugin of the Vite configuration duplicated ${marker} in transformIndexHtml. Preserve one copy of each template comment.`,
				);
			}
			markers.set(marker, span);
		}
	}
	const root = elements.find(
		(node) => node.parentNode === document && node.tagName === "html",
	);
	// A plugin can add markup outside an explicit tag. If the tree builder
	// omitted the tag's location, find the tag beside its template comment.
	function getContentRange(bounds: {
		readonly name: "head" | "body";
		readonly before: string;
		readonly after: string;
	}) {
		const location = elements.find(
			(node) => node.parentNode === root && node.tagName === bounds.name,
		)?.sourceCodeLocation;
		const opening = `<${bounds.name}>`;
		const closing = `</${bounds.name}>`;
		let start = location?.startTag?.startOffset;
		if (start === undefined) {
			const before = markers.get(bounds.before);
			if (!before) {
				return undefined;
			}
			start =
				html.length - html.slice(before.endOffset).trimStart().length;
		}
		let end = location?.endTag?.endOffset;
		if (end === undefined) {
			const after = markers.get(bounds.after);
			if (!after) {
				return undefined;
			}
			end = html.slice(0, after.startOffset).trimEnd().length;
		}
		if (!html.startsWith(opening, start) || !html.endsWith(closing, end)) {
			return undefined;
		}
		return { start: start + opening.length, end: end - closing.length };
	}
	const head = getContentRange({
		name: "head",
		before: BEFORE_HEAD,
		after: BETWEEN_ELEMENTS,
	});
	const body = getContentRange({
		name: "body",
		before: BETWEEN_ELEMENTS,
		after: AFTER_BODY,
	});
	const separator = markers.get(BODY_SEPARATOR);
	if (
		!head ||
		!body ||
		!separator ||
		head.start > head.end ||
		head.end >= body.start ||
		body.start > separator.startOffset ||
		separator.endOffset > body.end
	) {
		return Result.fail(
			`A plugin of the Vite configuration removed, changed, or misplaced a template boundary in transformIndexHtml. Preserve <head>, </head>, <body>, </body>, and the ${BODY_SEPARATOR} comment inside the body.`,
		);
	}
	const edited = resolveDocumentUrls({ ...input, elements });
	return Result.succeed({
		headHtml: edited.slice(head.start, head.end),
		bodyPrependHtml: edited.slice(body.start, separator.startOffset),
		bodyHtml: edited.slice(separator.endOffset, body.end),
	});
}
