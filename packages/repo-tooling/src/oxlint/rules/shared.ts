import type { ESTree } from "@oxlint/plugins";

/**
 * Tests whether a node is inside `declare global` or inside a module declaration
 * with a string name. Those declarations augment or describe declarations that
 * another package owns, so the names inside them are not owned here.
 */
export function testInsideExternalDeclaration(node: ESTree.Node): boolean {
	let current = node.parent;
	while (current !== null) {
		if (
			current.type === "TSModuleDeclaration" &&
			(current.kind === "global" || current.id.type === "Literal")
		) {
			return true;
		}
		current = current.parent;
	}
	return false;
}
