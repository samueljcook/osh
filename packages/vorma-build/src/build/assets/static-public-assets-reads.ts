import { Result } from "effect";
import { parseSync, type ESTree } from "rolldown/utils";
import { normalizePath } from "vite";
import {
	collectPatternIdentifiers,
	findModuleExport,
	readBindingExport,
	readModuleExports,
	type AnyIdentifier,
	type LexicalBinding,
	type LexicalScope,
	type ModuleExports,
	type ResolvedImport,
} from "./module-exports.js";

type AssetValue =
	| { readonly kind: "assets" }
	| { readonly kind: "namespace"; readonly source: ResolvedImport };

type CandidateNode =
	| AnyIdentifier
	| ESTree.MemberExpression
	| ESTree.ObjectPattern
	| ESTree.ObjectAssignmentTarget
	| ESTree.ArrayPattern
	| ESTree.ArrayAssignmentTarget;

type Module = ModuleExports & {
	readonly candidates: ReadonlyArray<CandidateNode>;
	readonly parentMap: WeakMap<ESTree.Node, ESTree.Node>;
	readonly scopeMap: WeakMap<ESTree.Node, LexicalScope>;
};

/** Extracts all static import, re-export, and string-literal dynamic import specifiers using OXC. */
export function scanModuleImportSpecifiers(input: {
	readonly id: string;
	readonly code: string;
	readonly language: "js" | "jsx" | "ts" | "tsx";
}): {
	readonly specifiers: ReadonlyArray<string>;
	readonly program: ESTree.Program | undefined;
} {
	const parsed = Result.try(() => {
		return parseSync(input.id, input.code, {
			lang: input.language,
			sourceType: "module",
			preserveParens: false,
		});
	});
	if (Result.isFailure(parsed) || parsed.success.errors.length > 0) {
		return { specifiers: [], program: undefined };
	}
	const { module: mod, program } = parsed.success;
	const specifiers = new Set<string>();
	for (const imp of mod.staticImports) {
		specifiers.add(imp.moduleRequest.value);
	}
	for (const exp of mod.staticExports) {
		for (const entry of exp.entries) {
			if (!entry.isType && entry.moduleRequest !== null) {
				specifiers.add(entry.moduleRequest.value);
			}
		}
	}
	for (const dyn of mod.dynamicImports) {
		const raw = input.code.slice(
			dyn.moduleRequest.start,
			dyn.moduleRequest.end,
		);
		const unquoted = parseQuotedStringLiteral(raw);
		if (unquoted !== undefined) {
			specifiers.add(unquoted);
		}
	}
	return { specifiers: [...specifiers], program };
}

function parseQuotedStringLiteral(raw: string): string | undefined {
	const trimmed = raw.trim();
	if (trimmed.length < 2) {
		return undefined;
	}
	const quote = trimmed[0];
	if (quote === '"' && trimmed.endsWith('"')) {
		const parsed = Result.try(() => JSON.parse(trimmed) as unknown);
		return Result.isSuccess(parsed) && typeof parsed.success === "string"
			? parsed.success
			: undefined;
	}
	if (quote === "'" && trimmed.endsWith("'")) {
		const inner = trimmed.slice(1, -1);
		if (!inner.includes("\\")) {
			return inner;
		}
		const normalized = `"${inner.replaceAll('"', '\\"').replaceAll("\\'", "'")}"`;
		const parsed = Result.try(() => JSON.parse(normalized) as unknown);
		return Result.isSuccess(parsed) && typeof parsed.success === "string"
			? parsed.success
			: undefined;
	}
	if (quote === "`" && trimmed.endsWith("`") && !trimmed.includes("${")) {
		return trimmed.slice(1, -1);
	}
	return undefined;
}

function lookupBinding(
	scope: LexicalScope | undefined,
	name: string,
): LexicalBinding | undefined {
	let current = scope;
	while (current !== undefined) {
		const found = current.bindings.get(name);
		if (found !== undefined) {
			return found;
		}
		current = current.parent;
	}
	return undefined;
}

function nearestVarScope(scope: LexicalScope): LexicalScope {
	let current = scope;
	while (current.kind === "block" && current.parent !== undefined) {
		current = current.parent;
	}
	return current;
}

function createScope(
	kind: LexicalScope["kind"],
	parent: LexicalScope | undefined,
): LexicalScope {
	return { kind, parent, bindings: new Map() };
}

function readExportImportName(
	node: ESTree.IdentifierName | ESTree.StringLiteral,
): string {
	return node.type === "Identifier" ? node.name : node.value;
}

function hoistDeclarations(
	statements: ReadonlyArray<ESTree.Statement | ESTree.ModuleDeclaration>,
	scope: LexicalScope,
): void {
	const varScope = nearestVarScope(scope);
	for (const stmt of statements) {
		if (stmt.type === "ImportDeclaration") {
			if (stmt.importKind === "type") {
				continue;
			}
			const source = stmt.source.value;
			for (const spec of stmt.specifiers) {
				if (spec.type === "ImportNamespaceSpecifier") {
					scope.bindings.set(spec.local.name, {
						kind: "import-namespace",
						source,
					});
				} else if (spec.type === "ImportDefaultSpecifier") {
					scope.bindings.set(spec.local.name, {
						kind: "import-named",
						source,
						imported: "default",
					});
				} else if (
					spec.type === "ImportSpecifier" &&
					spec.importKind !== "type"
				) {
					scope.bindings.set(spec.local.name, {
						kind: "import-named",
						source,
						imported: readExportImportName(spec.imported),
					});
				}
			}
			continue;
		}
		const decl =
			stmt.type === "ExportNamedDeclaration" && stmt.exportKind !== "type"
				? stmt.declaration
				: stmt.type === "ExportDefaultDeclaration"
					? stmt.declaration
					: stmt;
		if (decl === null) {
			continue;
		}
		if (decl.type === "VariableDeclaration") {
			for (const declarator of decl.declarations) {
				const ids: Array<AnyIdentifier> = [];
				collectPatternIdentifiers(declarator.id, ids);
				if (decl.kind === "const") {
					for (const id of ids) {
						scope.bindings.set(id.name, {
							kind: "const",
							declarator,
							idNode: id,
							scope,
						});
					}
				} else {
					const targetScope = decl.kind === "var" ? varScope : scope;
					for (const id of ids) {
						targetScope.bindings.set(id.name, { kind: "other" });
					}
				}
			}
		} else if (
			(decl.type === "FunctionDeclaration" ||
				decl.type === "ClassDeclaration") &&
			decl.id !== null
		) {
			scope.bindings.set(decl.id.name, { kind: "other" });
		}
	}
}

function analyzeProgram(program: ESTree.Program): {
	readonly moduleScope: LexicalScope;
	readonly candidates: ReadonlyArray<CandidateNode>;
	readonly parentMap: WeakMap<ESTree.Node, ESTree.Node>;
	readonly scopeMap: WeakMap<ESTree.Node, LexicalScope>;
	readonly sources: Set<string>;
} {
	const moduleScope = createScope("module", undefined);
	const candidates: Array<CandidateNode> = [];
	const parentMap = new WeakMap<ESTree.Node, ESTree.Node>();
	const scopeMap = new WeakMap<ESTree.Node, LexicalScope>();
	const sources = new Set<string>();

	function recordNode(
		node: ESTree.Node,
		parent: ESTree.Node | undefined,
		scope: LexicalScope,
	): void {
		if (parent !== undefined) {
			parentMap.set(node, parent);
		}
		scopeMap.set(node, scope);
	}

	function declarePatternAsOther(
		pattern: ESTree.BindingPattern | ESTree.Node | null | undefined,
		scope: LexicalScope,
	): void {
		const ids: Array<AnyIdentifier> = [];
		collectPatternIdentifiers(pattern, ids);
		for (const id of ids) {
			scope.bindings.set(id.name, { kind: "other" });
		}
	}

	function visitPattern(
		pattern: ESTree.Node | null | undefined,
		parent: ESTree.Node,
		scope: LexicalScope,
	): void {
		if (pattern === null || pattern === undefined) {
			return;
		}
		recordNode(pattern, parent, scope);
		switch (pattern.type) {
			case "Identifier":
				return;
			case "ObjectPattern":
				candidates.push(pattern);
				for (const prop of pattern.properties) {
					recordNode(prop, pattern, scope);
					if (prop.type === "RestElement") {
						visitPattern(prop.argument, prop, scope);
					} else {
						recordNode(prop.key, prop, scope);
						if (prop.computed) {
							visitExpr(prop.key, prop, scope);
						}
						visitPattern(prop.value, prop, scope);
					}
				}
				return;
			case "ArrayPattern":
				candidates.push(pattern);
				for (const element of pattern.elements) {
					if (element !== null) {
						visitPattern(element, pattern, scope);
					}
				}
				return;
			case "AssignmentPattern":
				visitPattern(pattern.left, pattern, scope);
				visitExpr(pattern.right, pattern, scope);
				return;
			case "RestElement":
				visitPattern(pattern.argument, pattern, scope);
				return;
			default:
				visitExpr(pattern, parent, scope);
		}
	}

	function visitFunction(
		node: ESTree.Function | ESTree.ArrowFunctionExpression,
		parent: ESTree.Node,
		outerScope: LexicalScope,
	): void {
		recordNode(node, parent, outerScope);
		const fnScope = createScope("function", outerScope);
		if (node.type === "FunctionExpression" && node.id !== null) {
			fnScope.bindings.set(node.id.name, { kind: "other" });
		}
		for (const param of node.params) {
			declarePatternAsOther(param, fnScope);
			visitPattern(param, node, fnScope);
		}
		if (node.body !== null) {
			if (node.body.type === "BlockStatement") {
				visitBlockContents(node.body, node, fnScope);
			} else {
				visitExpr(node.body, node, fnScope);
			}
		}
	}

	function visitBlockContents(
		block: ESTree.BlockStatement,
		parent: ESTree.Node,
		scope: LexicalScope,
	): void {
		recordNode(block, parent, scope);
		hoistDeclarations(block.body, scope);
		for (const stmt of block.body) {
			visitStmt(stmt, block, scope);
		}
	}

	function visitStmt(
		stmt: ESTree.Statement | ESTree.ModuleDeclaration | null | undefined,
		parent: ESTree.Node,
		scope: LexicalScope,
	): void {
		if (stmt === null || stmt === undefined) {
			return;
		}
		recordNode(stmt, parent, scope);
		switch (stmt.type) {
			case "ImportDeclaration":
				if (stmt.importKind !== "type") {
					sources.add(stmt.source.value);
				}
				return;
			case "ExportAllDeclaration":
				if (stmt.exportKind !== "type") {
					sources.add(stmt.source.value);
				}
				return;
			case "ExportNamedDeclaration":
				if (stmt.exportKind === "type") {
					return;
				}
				if (stmt.source !== null) {
					sources.add(stmt.source.value);
				}
				if (stmt.declaration !== null) {
					visitStmt(stmt.declaration, stmt, scope);
				}
				return;
			case "ExportDefaultDeclaration":
				if (
					stmt.declaration.type === "FunctionDeclaration" ||
					stmt.declaration.type === "ClassDeclaration"
				) {
					visitStmt(stmt.declaration, stmt, scope);
				} else {
					visitExpr(stmt.declaration, stmt, scope);
				}
				return;
			case "VariableDeclaration":
				for (const decl of stmt.declarations) {
					recordNode(decl, stmt, scope);
					visitPattern(decl.id, decl, scope);
					if (decl.init !== null) {
						visitExpr(decl.init, decl, scope);
					}
				}
				return;
			case "FunctionDeclaration":
				visitFunction(stmt, parent, scope);
				return;
			case "ClassDeclaration":
				visitClassBody(stmt.body, stmt, scope);
				if (stmt.superClass !== null) {
					visitExpr(stmt.superClass, stmt, scope);
				}
				return;
			case "BlockStatement": {
				const blockScope = createScope("block", scope);
				visitBlockContents(stmt, parent, blockScope);
				return;
			}
			case "ExpressionStatement":
				visitExpr(stmt.expression, stmt, scope);
				return;
			case "ReturnStatement":
			case "ThrowStatement":
				if (stmt.argument !== null) {
					visitExpr(stmt.argument, stmt, scope);
				}
				return;
			case "IfStatement":
				visitExpr(stmt.test, stmt, scope);
				visitStmt(stmt.consequent, stmt, scope);
				visitStmt(stmt.alternate, stmt, scope);
				return;
			case "WhileStatement":
			case "DoWhileStatement":
				visitExpr(stmt.test, stmt, scope);
				visitStmt(stmt.body, stmt, scope);
				return;
			case "ForStatement": {
				const loopScope = createScope("block", scope);
				if (stmt.init !== null) {
					if (stmt.init.type === "VariableDeclaration") {
						hoistDeclarations([stmt.init], loopScope);
						visitStmt(stmt.init, stmt, loopScope);
					} else {
						visitExpr(stmt.init, stmt, loopScope);
					}
				}
				if (stmt.test !== null) {
					visitExpr(stmt.test, stmt, loopScope);
				}
				if (stmt.update !== null) {
					visitExpr(stmt.update, stmt, loopScope);
				}
				visitStmt(stmt.body, stmt, loopScope);
				return;
			}
			case "ForInStatement":
			case "ForOfStatement": {
				const loopScope = createScope("block", scope);
				if (stmt.left.type === "VariableDeclaration") {
					hoistDeclarations([stmt.left], loopScope);
					visitStmt(stmt.left, stmt, loopScope);
				} else {
					visitPattern(stmt.left, stmt, loopScope);
				}
				visitExpr(stmt.right, stmt, loopScope);
				visitStmt(stmt.body, stmt, loopScope);
				return;
			}
			case "SwitchStatement": {
				visitExpr(stmt.discriminant, stmt, scope);
				const switchScope = createScope("block", scope);
				for (const item of stmt.cases) {
					hoistDeclarations(item.consequent, switchScope);
				}
				for (const item of stmt.cases) {
					recordNode(item, stmt, switchScope);
					if (item.test !== null) {
						visitExpr(item.test, item, switchScope);
					}
					for (const child of item.consequent) {
						visitStmt(child, item, switchScope);
					}
				}
				return;
			}
			case "TryStatement":
				visitStmt(stmt.block, stmt, scope);
				if (stmt.handler !== null) {
					const catchScope = createScope("block", scope);
					recordNode(stmt.handler, stmt, catchScope);
					if (stmt.handler.param !== null) {
						declarePatternAsOther(stmt.handler.param, catchScope);
						visitPattern(
							stmt.handler.param,
							stmt.handler,
							catchScope,
						);
					}
					visitBlockContents(
						stmt.handler.body,
						stmt.handler,
						catchScope,
					);
				}
				if (stmt.finalizer !== null) {
					visitStmt(stmt.finalizer, stmt, scope);
				}
				return;
			case "LabeledStatement":
				visitStmt(stmt.body, stmt, scope);
				return;
			case "WithStatement":
				visitExpr(stmt.object, stmt, scope);
				visitStmt(stmt.body, stmt, scope);
				return;
			default:
				return;
		}
	}

	function visitClassBody(
		body: ESTree.ClassBody,
		parent: ESTree.Node,
		scope: LexicalScope,
	): void {
		recordNode(body, parent, scope);
		for (const element of body.body) {
			recordNode(element, body, scope);
			if (element.type === "StaticBlock") {
				const blockScope = createScope("block", scope);
				hoistDeclarations(element.body, blockScope);
				for (const stmt of element.body) {
					visitStmt(stmt, element, blockScope);
				}
			} else if (
				element.type === "MethodDefinition" ||
				element.type === "PropertyDefinition" ||
				element.type === "AccessorProperty"
			) {
				if (element.computed) {
					visitExpr(element.key, element, scope);
				}
				if (element.value !== null) {
					visitExpr(element.value, element, scope);
				}
			}
		}
	}

	function visitExpr(
		node: ESTree.Node | null | undefined,
		parent: ESTree.Node,
		scope: LexicalScope,
	): void {
		if (node === null || node === undefined) {
			return;
		}
		recordNode(node, parent, scope);
		switch (node.type) {
			case "Identifier":
				candidates.push(node);
				return;
			case "MemberExpression":
				candidates.push(node);
				visitExpr(node.object, node, scope);
				if (node.computed) {
					visitExpr(node.property, node, scope);
				}
				return;
			case "ChainExpression":
				visitExpr(node.expression, node, scope);
				return;
			case "ImportExpression":
				if (
					node.source.type === "Literal" &&
					typeof node.source.value === "string"
				) {
					sources.add(node.source.value);
				}
				visitExpr(node.source, node, scope);
				return;
			case "AwaitExpression":
			case "UnaryExpression":
			case "UpdateExpression":
			case "SpreadElement":
			case "TSAsExpression":
			case "TSSatisfiesExpression":
			case "TSNonNullExpression":
			case "TSTypeAssertion":
			case "ParenthesizedExpression":
				visitExpr(
					"argument" in node ? node.argument : node.expression,
					node,
					scope,
				);
				return;
			case "YieldExpression":
				if (node.argument !== null) {
					visitExpr(node.argument, node, scope);
				}
				return;
			case "AssignmentExpression":
				if (
					node.left.type === "ObjectPattern" ||
					node.left.type === "ArrayPattern"
				) {
					visitPattern(node.left, node, scope);
				} else {
					visitExpr(node.left, node, scope);
				}
				visitExpr(node.right, node, scope);
				return;
			case "BinaryExpression":
			case "LogicalExpression":
				visitExpr(node.left, node, scope);
				visitExpr(node.right, node, scope);
				return;
			case "ConditionalExpression":
				visitExpr(node.test, node, scope);
				visitExpr(node.consequent, node, scope);
				visitExpr(node.alternate, node, scope);
				return;
			case "CallExpression":
			case "NewExpression":
				visitExpr(node.callee, node, scope);
				for (const arg of node.arguments) {
					visitExpr(arg, node, scope);
				}
				return;
			case "SequenceExpression":
				for (const expr of node.expressions) {
					visitExpr(expr, node, scope);
				}
				return;
			case "ArrayExpression":
				for (const element of node.elements) {
					if (element !== null) {
						visitExpr(element, node, scope);
					}
				}
				return;
			case "ObjectExpression":
				for (const prop of node.properties) {
					recordNode(prop, node, scope);
					if (prop.type === "SpreadElement") {
						visitExpr(prop.argument, prop, scope);
					} else {
						if (prop.computed) {
							visitExpr(prop.key, prop, scope);
						}
						visitExpr(prop.value, prop, scope);
					}
				}
				return;
			case "TemplateLiteral":
				for (const expr of node.expressions) {
					visitExpr(expr, node, scope);
				}
				return;
			case "TaggedTemplateExpression":
				visitExpr(node.tag, node, scope);
				visitExpr(node.quasi, node, scope);
				return;
			case "FunctionExpression":
			case "ArrowFunctionExpression":
				visitFunction(node, parent, scope);
				return;
			case "ClassExpression": {
				const classScope = createScope("block", scope);
				if (node.id !== null) {
					classScope.bindings.set(node.id.name, { kind: "other" });
				}
				if (node.superClass !== null) {
					visitExpr(node.superClass, node, classScope);
				}
				visitClassBody(node.body, node, classScope);
				return;
			}
			case "JSXElement":
				visitJsxOpening(node.openingElement, node, scope);
				for (const child of node.children) {
					visitJsxChild(child, node, scope);
				}
				return;
			case "JSXFragment":
				for (const child of node.children) {
					visitJsxChild(child, node, scope);
				}
				return;
			case "JSXExpressionContainer":
				if (node.expression.type !== "JSXEmptyExpression") {
					visitExpr(node.expression, node, scope);
				}
				return;
			default:
				return;
		}
	}

	function visitJsxOpening(
		opening: ESTree.JSXOpeningElement,
		parent: ESTree.Node,
		scope: LexicalScope,
	): void {
		recordNode(opening, parent, scope);
		visitJsxName(opening.name, opening, scope);
		for (const attr of opening.attributes) {
			recordNode(attr, opening, scope);
			if (attr.type === "JSXSpreadAttribute") {
				visitExpr(attr.argument, attr, scope);
			} else if (attr.value !== null) {
				visitExpr(attr.value, attr, scope);
			}
		}
	}

	function visitJsxName(
		name: ESTree.JSXElementName,
		parent: ESTree.Node,
		scope: LexicalScope,
	): void {
		recordNode(name, parent, scope);
		if (name.type === "JSXMemberExpression") {
			visitJsxName(name.object, name, scope);
		}
	}

	function visitJsxChild(
		child: ESTree.JSXChild,
		parent: ESTree.Node,
		scope: LexicalScope,
	): void {
		recordNode(child, parent, scope);
		if (
			child.type === "JSXElement" ||
			child.type === "JSXFragment" ||
			child.type === "JSXExpressionContainer"
		) {
			visitExpr(child, parent, scope);
		} else if (child.type === "JSXSpreadChild") {
			visitExpr(child.expression, child, scope);
		}
	}

	hoistDeclarations(program.body, moduleScope);
	for (const stmt of program.body) {
		visitStmt(stmt, program, moduleScope);
	}
	return { moduleScope, candidates, parentMap, scopeMap, sources };
}

/** Tracks the exported asset binding through ESM imports and constant aliases. */
export function createStaticPublicAssetsReadGraph() {
	const modules = new Map<string, Module>();

	function resolveExport(input: {
		readonly source: ResolvedImport;
		readonly name: string;
		readonly visited: ReadonlySet<unknown>;
	}): AssetValue | undefined {
		const target = findModuleExport({
			modules,
			source: input.source,
			name: input.name,
		});
		switch (target?.kind) {
			case "assets":
			case "namespace":
				return target;
			case "binding":
				return resolveBinding({
					module: target.module,
					binding: target.identity,
					visited: input.visited,
				});
			case "expression":
				return resolveExpression({
					module: target.module,
					node: target.identity,
					scope: target.scope,
					visited: input.visited,
				});
			case "external":
			case undefined:
				return undefined;
		}
	}

	function resolveBinding(input: {
		readonly module: Module;
		readonly binding: LexicalBinding;
		readonly visited: ReadonlySet<unknown>;
	}): AssetValue | undefined {
		const { module, binding, visited } = input;
		const exported = readBindingExport(binding);
		if (exported.kind !== "local") {
			const source = module.imports.get(exported.source);
			if (source === undefined) {
				return undefined;
			}
			return exported.kind === "namespace"
				? { kind: "namespace", source }
				: resolveExport({ source, name: exported.name, visited });
		}
		if (binding.kind !== "const") {
			return undefined;
		}
		return resolveTargetValue({
			module,
			node: binding.idNode,
			visited,
		});
	}

	function resolveTargetValue(input: {
		readonly module: Module;
		readonly node: ESTree.Node;
		readonly visited: ReadonlySet<unknown>;
	}): AssetValue | undefined {
		const { module, visited } = input;
		let target: ESTree.Node = input.node;
		while (true) {
			const parent = module.parentMap.get(target);
			if (
				parent?.type === "AssignmentPattern" &&
				parent.left === target
			) {
				target = parent;
			} else {
				break;
			}
		}
		const parent = module.parentMap.get(target);
		if (
			parent?.type === "VariableDeclarator" &&
			parent.id === target &&
			parent.init !== null
		) {
			return resolveExpression({
				module,
				node: parent.init,
				scope: module.scopeMap.get(parent.init),
				visited,
			});
		}
		if (
			parent?.type === "AssignmentExpression" &&
			parent.operator === "=" &&
			parent.left === target
		) {
			return resolveExpression({
				module,
				node: parent.right,
				scope: module.scopeMap.get(parent.right),
				visited,
			});
		}
		if (parent?.type === "Property" && parent.value === target) {
			const grandParent = module.parentMap.get(parent);
			if (grandParent?.type === "ObjectPattern") {
				const container = resolveTargetValue({
					module,
					node: grandParent,
					visited,
				});
				const name = readPropertyName(parent);
				return container?.kind === "namespace" && name !== undefined
					? resolveExport({ source: container.source, name, visited })
					: undefined;
			}
		}
		return undefined;
	}

	function resolveExpression(input: {
		readonly module: Module;
		readonly node: ESTree.Node | null | undefined;
		readonly scope: LexicalScope | undefined;
		readonly visited: ReadonlySet<unknown>;
	}): AssetValue | undefined {
		const { module, node } = input;
		if (node === null || node === undefined) {
			return undefined;
		}
		if (input.visited.has(node)) {
			return undefined;
		}
		const visited = new Set(input.visited).add(node);
		const scope = input.scope ?? module.scopeMap.get(node);
		if (node.type === "Identifier") {
			const binding = lookupBinding(scope, node.name);
			return binding === undefined
				? undefined
				: resolveBinding({ module, binding, visited });
		}
		if (node.type === "ChainExpression") {
			return resolveExpression({
				module,
				node: node.expression,
				scope,
				visited,
			});
		}
		if (node.type === "MemberExpression") {
			const object = resolveExpression({
				module,
				node: node.object,
				scope,
				visited,
			});
			const name = readPropertyName(node);
			return object?.kind !== "namespace" || name === undefined
				? undefined
				: resolveExport({ source: object.source, name, visited });
		}
		if (node.type === "AwaitExpression") {
			const argument = node.argument;
			if (
				argument.type === "ImportExpression" &&
				argument.source.type === "Literal" &&
				typeof argument.source.value === "string"
			) {
				const source = module.imports.get(argument.source.value);
				return source === undefined
					? undefined
					: { kind: "namespace", source };
			}
		}
		if (
			node.type === "TSAsExpression" ||
			node.type === "TSSatisfiesExpression" ||
			node.type === "TSNonNullExpression" ||
			node.type === "TSTypeAssertion" ||
			node.type === "ParenthesizedExpression"
		) {
			return resolveExpression({
				module,
				node: node.expression,
				scope,
				visited,
			});
		}
		return undefined;
	}

	async function recordParsedProgram(input: {
		readonly id: string;
		readonly program: ESTree.Program;
		readonly resolveImportFn: (
			source: string,
		) => Promise<ResolvedImport | undefined>;
	}): Promise<void> {
		const analyzed = analyzeProgram(input.program);
		const imports = new Map<string, ResolvedImport>();
		const module: Module = {
			exports: new Map(),
			starExports: [],
			imports,
			candidates: analyzed.candidates,
			parentMap: analyzed.parentMap,
			scopeMap: analyzed.scopeMap,
		};
		readModuleExports({
			program: input.program,
			moduleScope: analyzed.moduleScope,
			module,
			sources: analyzed.sources,
		});
		await Promise.all(
			[...analyzed.sources].map(async (name) => {
				const source = await input.resolveImportFn(name);
				if (source !== undefined) {
					imports.set(name, source);
				}
			}),
		);
		modules.set(input.id, module);
	}

	return {
		testRecordedModule(id: string): boolean {
			return modules.has(id);
		},
		deleteModule(idOrFilePath: string): ReadonlySet<string> {
			const targetPath = normalizeModuleFilePath(idOrFilePath);
			const evicted = new Set<string>();
			const queue: Array<string> = [];
			for (const existingId of modules.keys()) {
				if (
					existingId === idOrFilePath ||
					normalizeModuleFilePath(existingId) === targetPath
				) {
					modules.delete(existingId);
					evicted.add(existingId);
					queue.push(existingId);
				}
			}
			for (
				let currentId = queue.pop();
				currentId !== undefined;
				currentId = queue.pop()
			) {
				const currentPath = normalizeModuleFilePath(currentId);
				for (const [candidateId, candidateModule] of modules) {
					let importsCurrent = false;
					for (const resolved of candidateModule.imports.values()) {
						if (
							resolved.id === currentId ||
							normalizeModuleFilePath(resolved.id) === currentPath
						) {
							importsCurrent = true;
							break;
						}
					}
					if (importsCurrent) {
						modules.delete(candidateId);
						evicted.add(candidateId);
						queue.push(candidateId);
					}
				}
			}
			return evicted;
		},
		recordParsedProgram,
		async recordModule(input: {
			readonly id: string;
			readonly code: string;
			readonly language: "js" | "jsx" | "ts" | "tsx";
			readonly resolveImportFn: (
				source: string,
			) => Promise<ResolvedImport | undefined>;
		}): Promise<void> {
			const parsed = Result.try(() => {
				return parseSync(input.id, input.code, {
					lang: input.language,
					sourceType: "module",
					preserveParens: false,
				});
			});
			if (Result.isFailure(parsed) || parsed.success.errors.length > 0) {
				return;
			}
			await recordParsedProgram({
				id: input.id,
				program: parsed.success.program,
				resolveImportFn: input.resolveImportFn,
			});
		},
		findRead(
			id: string,
		): { readonly kind: "read"; readonly offset: number } | undefined {
			const module = modules.get(id);
			if (module === undefined) {
				return undefined;
			}
			for (const node of module.candidates.toSorted(
				(a, b) => a.start - b.start,
			)) {
				if (
					node.type === "ObjectPattern" ||
					node.type === "ArrayPattern"
				) {
					const targetValue = resolveTargetValue({
						module,
						node,
						visited: new Set(),
					});
					if (targetValue?.kind === "assets") {
						return {
							kind: "read",
							offset: node.start,
						};
					}
					if (
						node.type === "ObjectPattern" &&
						targetValue?.kind === "namespace"
					) {
						for (const property of node.properties) {
							if (property.type !== "Property") {
								continue;
							}
							const name = readPropertyName(property);
							if (
								name === undefined ||
								resolveExport({
									source: targetValue.source,
									name,
									visited: new Set(),
								})?.kind !== "assets"
							) {
								continue;
							}
							let boundTarget: ESTree.Node = property.value;
							while (boundTarget.type === "AssignmentPattern") {
								boundTarget = boundTarget.left;
							}
							if (
								boundTarget.type === "ObjectPattern" ||
								boundTarget.type === "ArrayPattern"
							) {
								continue;
							}
							if (boundTarget.type === "Identifier") {
								const binding = lookupBinding(
									module.scopeMap.get(boundTarget),
									boundTarget.name,
								);
								if (
									binding !== undefined &&
									binding.kind === "const" &&
									binding.idNode === boundTarget
								) {
									continue;
								}
							}
							return {
								kind: "read",
								offset: property.key.start ?? property.start,
							};
						}
					}
					continue;
				}
				if (
					resolveExpression({
						module,
						node,
						scope: module.scopeMap.get(node),
						visited: new Set(),
					})?.kind !== "assets"
				) {
					continue;
				}
				let expression: ESTree.Node = node;
				while (true) {
					const parent = module.parentMap.get(expression);
					if (
						parent?.type === "TSAsExpression" ||
						parent?.type === "TSSatisfiesExpression" ||
						parent?.type === "TSNonNullExpression" ||
						parent?.type === "TSTypeAssertion" ||
						parent?.type === "ParenthesizedExpression" ||
						parent?.type === "ChainExpression"
					) {
						expression = parent;
					} else {
						break;
					}
				}
				const parent = module.parentMap.get(expression);
				if (
					parent?.type === "ExportSpecifier" ||
					parent?.type === "ExportDefaultDeclaration"
				) {
					continue;
				}
				if (
					parent?.type === "VariableDeclarator" &&
					parent.id.type === "Identifier" &&
					parent.init === expression
				) {
					const grandParent = module.parentMap.get(parent);
					if (
						grandParent?.type === "VariableDeclaration" &&
						grandParent.kind === "const"
					) {
						continue;
					}
				}
				return {
					kind: "read",
					offset:
						node.type === "MemberExpression"
							? node.property.start
							: node.start,
				};
			}
			return undefined;
		},
	};
}

function normalizeModuleFilePath(id: string): string {
	const queryIndex = id.indexOf("?");
	const filePath = queryIndex === -1 ? id : id.slice(0, queryIndex);
	return normalizePath(filePath);
}

function readPropertyName(
	node:
		| ESTree.MemberExpression
		| ESTree.BindingProperty
		| ESTree.ObjectProperty
		| ESTree.AssignmentTargetPropertyIdentifier
		| ESTree.AssignmentTargetPropertyProperty,
): string | undefined {
	const property =
		node.type === "MemberExpression" ? node.property : node.key;
	if (property.type === "Literal" && typeof property.value === "string") {
		return property.value;
	}
	if (!node.computed && property.type === "Identifier") {
		return property.name;
	}
	if (
		property.type === "TemplateLiteral" &&
		property.expressions.length === 0
	) {
		return property.quasis[0]?.value.cooked ?? undefined;
	}
	return undefined;
}
