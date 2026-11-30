import type { DefaultTreeAdapterTypes } from "parse5";
import { RolldownMagicString } from "rolldown";
import { parseSync, Visitor, type ESTree } from "rolldown/utils";

type Element = DefaultTreeAdapterTypes.Element;

const HTML_NAMESPACE = "http://www.w3.org/1999/xhtml";
const HTML_SPACE = /[\t\n\f\r ]+/;
const JS_MIME_TYPE =
	/^(?:(?:application|text)\/(?:x-)?(?:ecmascript|javascript)|text\/(?:javascript1\.[0-5]|jscript|livescript))$/i;

function readAttr(element: Element, name: string) {
	return element.attrs.find((attr) => attr.name === name)?.value;
}

function getScriptKind(element: Element) {
	const type = readAttr(element, "type");
	const language = readAttr(element, "language");
	const declared = type === undefined && language ? `text/${language}` : type;
	if (!declared) {
		return "script";
	}
	if (declared.toLowerCase() === "module") {
		return "module";
	}
	const mime =
		type === undefined
			? declared
			: type.replace(/^[\t\n\f\r ]+|[\t\n\f\r ]+$/g, "");
	return JS_MIME_TYPE.test(mime) ? "script" : undefined;
}

/** URL parsing ignores tabs and newlines and treats backslashes as slashes for HTTP URLs. */
function testRootRelative(value: string) {
	return value.startsWith("/") && !/^\/[\t\r\n]*[/\\]/.test(value);
}

/** Edits only source ranges that the HTML and JavaScript parsers identify as resource URLs. */
export function resolveDocumentUrls(input: {
	readonly html: string;
	readonly elements: ReadonlyArray<Element>;
	readonly moduleServerOrigin: string;
}) {
	const { html, moduleServerOrigin } = input;
	const edited = new RolldownMagicString(html);

	function resolveAttr(element: Element, name: string) {
		const value = readAttr(element, name);
		const span = element.sourceCodeLocation?.attrs?.[name];
		if (value === undefined || span === undefined) {
			return;
		}
		// The URL parser discards leading C0 controls and spaces.
		// oxlint-disable-next-line no-control-regex
		const path = value.replace(/^[\x00-\x20]+/, "");
		if (!testRootRelative(path)) {
			return;
		}

		const raw = html.slice(span.startOffset, span.endOffset);
		const assignment = /^[^=]+=[\t\n\f\r ]*/.exec(raw)![0].length;
		const start = span.startOffset + assignment;
		if (value === path) {
			const quoted = raw[assignment] === '"' || raw[assignment] === "'";
			edited.appendLeft(start + Number(quoted), moduleServerOrigin);
		} else {
			// Character references can encode leading spaces. Use the parsed
			// value so that those spaces cannot become part of the URL path.
			const url = new URL(path, moduleServerOrigin).href;
			edited.update(
				start,
				span.endOffset,
				`"${url.replaceAll("&", "&amp;").replaceAll('"', "&quot;")}"`,
			);
		}
	}

	function resolveImports(element: Element, kind: "module" | "script") {
		const loc = element.sourceCodeLocation;
		if (!loc?.startTag || !loc.endTag) {
			return;
		}
		const start = loc.startTag.endOffset;
		const js = html.slice(start, loc.endTag.startOffset);
		if (js === "") {
			return;
		}
		const parsed = parseSync("inline.js", js, {
			sourceType: kind,
			preserveParens: false,
		});
		if (parsed.errors.length > 0) {
			return;
		}
		function resolveLiteral(node: ESTree.Expression | null) {
			const value =
				node?.type === "Literal"
					? node.value
					: node?.type === "TemplateLiteral" &&
						  node.expressions.length === 0
						? node.quasis[0]?.value.cooked
						: undefined;
			if (node && typeof value === "string" && testRootRelative(value)) {
				edited.appendLeft(start + node.start + 1, moduleServerOrigin);
			}
		}
		new Visitor({
			ImportDeclaration: (node) => resolveLiteral(node.source),
			ExportAllDeclaration: (node) => resolveLiteral(node.source),
			ExportNamedDeclaration: (node) => resolveLiteral(node.source),
			ImportExpression: (node) => resolveLiteral(node.source),
		}).visit(parsed.program);
	}

	for (const node of input.elements) {
		if (node.namespaceURI !== HTML_NAMESPACE) {
			continue;
		}
		if (node.tagName === "script") {
			const kind = getScriptKind(node);
			if (kind === undefined) {
				continue;
			}
			if (readAttr(node, "src") === undefined) {
				resolveImports(node, kind);
			} else {
				resolveAttr(node, "src");
			}
		} else if (node.tagName === "link") {
			const rel = readAttr(node, "rel")?.toLowerCase().split(HTML_SPACE);
			if (rel?.includes("modulepreload") || rel?.includes("stylesheet")) {
				resolveAttr(node, "href");
			}
		}
	}
	return edited;
}
